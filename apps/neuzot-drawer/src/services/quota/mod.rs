//! One observer survives dashboard close. Google only receives the projection below.
mod agy;
mod codex;
mod google;
mod observer;
mod wake;

use std::{path::PathBuf, sync::OnceLock};
const GROUPS: [&str; 3] = ["Codex", "Gemini", "Claude/GPT"];
const PERIODS: [&str; 2] = ["5시간", "주간"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Refresh,
    Alerts(bool),
    Connect,
    Disconnect,
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Row {
    pub remaining: Option<f64>,
    pub reset_at: Option<u64>,
    pub cost_usd: Option<f64>,
    pub pending: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub rows: [Row; 6],
    pub alerts: bool,
    pub google: String,
    pub agy_model: Option<String>,
}
impl Default for Snapshot {
    fn default() -> Self {
        Self {
            rows: [Row::default(); 6],
            alerts: true,
            google: String::new(),
            agy_model: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Event {
    pub group: &'static str,
    pub period: &'static str,
    pub remaining: Option<f64>,
    pub reset_at: u64,
    pub cost_usd: Option<f64>,
}

impl Snapshot {
    fn events(&self, now: u64) -> Vec<Event> {
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| {
                Some(Event {
                    group: GROUPS[i / 2],
                    period: PERIODS[i % 2],
                    remaining: row.remaining,
                    reset_at: row.reset_at.filter(|&t| t > now && !row.pending)?,
                    cost_usd: row.cost_usd,
                })
            })
            .collect()
    }
}

#[derive(Default)]
struct Book {
    view: Snapshot,
    exhausted: [bool; 3],
    attempted: [u64; 6],
}
impl Book {
    fn clear(&mut self, group: usize) {
        self.exhausted[group] = false;
        for i in group * 2..group * 2 + 2 {
            self.view.rows[i] = Row::default();
            self.attempted[i] = 0;
        }
    }
    // Both windows must be usable in a single fresh observation. Never infer
    // recovery by joining a fresh sample with a previously cached percentage.
    fn observe(&mut self, g: usize, pair: [Option<Row>; 2], now: u64) -> bool {
        let mut usable = true;
        for (j, sample) in pair.into_iter().enumerate() {
            let Some(mut row) = sample else {
                usable = false;
                continue;
            };
            let i = 2 * g + j;
            if row.reset_at.is_some_and(|t| t <= now) {
                usable = false;
                row.pending = true;
                row.remaining = None;
                row.cost_usd = None;
            }
            self.view.rows[i] = row;
            if row.remaining == Some(0.) {
                self.exhausted[g] = true;
            }
            usable &= row.remaining.is_some_and(|n| n > 0.);
        }
        usable && std::mem::take(&mut self.exhausted[g]) && self.view.alerts
    }
    // Consume the deadline before running a probe. A failed command cannot
    // arm itself again. All AGY buckets that expire together share one command.
    fn expire(&mut self, now: u64) -> bool {
        let mut probe = false;
        for (i, row) in self.view.rows.iter_mut().enumerate() {
            if let Some(t) = row.reset_at
                && t <= now
                && !row.pending
            {
                if i >= 2 && row.remaining == Some(0.) && t > self.attempted[i] {
                    self.attempted[i] = t;
                    probe = true;
                }
                row.pending = true;
                row.remaining = None;
                row.cost_usd = None;
            }
        }
        probe
    }
    fn deadline(&self) -> Option<u64> {
        self.view
            .rows
            .iter()
            .filter(|r| !r.pending)
            .filter_map(|r| r.reset_at)
            .min()
    }
}

static INPUT: OnceLock<wake::Sender> = OnceLock::new();
pub(super) fn usage_changed() {
    if let Some(sender) = INPUT.get() {
        sender.send(observer::Message::Activity);
    }
}
pub fn command(cmd: Command) {
    if let Some(sender) = INPUT.get() {
        sender.send(observer::Message::User(cmd));
    }
}
pub fn start(home: PathBuf, emit: impl Fn(Snapshot) -> bool + Send + 'static) {
    let Ok((tx, rx)) = wake::channel() else {
        return;
    };
    if INPUT.set(tx.clone()).is_err() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("neuzot-quota".into())
        .spawn(move || observer::run(home, tx, rx, emit));
}

#[cfg(test)]
mod tests;
