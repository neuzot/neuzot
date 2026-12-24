//! On-demand usage history and dashboard graphics.
pub mod activity;
mod agy;
pub mod analytics;
mod credit;
mod codex;
mod plots;
mod pricing;
mod summary;

pub use plots::{Metric, Pictures, load_portraits, pigment, portrait};
use std::{
    collections::HashMap,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
pub use summary::{Report, local_clock, local_date, local_stamp};

pub const ASTRA: usize = 0;
pub const NEON: usize = 1;
pub const CODEX: usize = ASTRA;
const AGY: usize = NEON;
pub const DAY: u64 = 86_400;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Query {
    pub week: bool,
    pub light: bool,
}

impl Query {
    pub fn seconds(self) -> u64 {
        if self.week { DAY * 7 } else { DAY }
    }
}

fn model_name(name: &str) -> String {
    if name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./:".contains(&b))
    {
        name.to_owned()
    } else {
        String::new()
    }
}

#[derive(Clone, Copy, Default)]
struct Counts {
    input: u64,
    read: u64,
    write: u64,
    output: u64,
}

impl Counts {
    fn total(self) -> u64 {
        self.input
            .saturating_add(self.read)
            .saturating_add(self.write)
            .saturating_add(self.output)
    }

    fn valid(self) -> bool {
        (1..=u32::MAX as u64).contains(&self.total())
    }
}

struct Event {
    at: u64,
    model: String,
    counts: Counts,
}

struct Run {
    start: u64,
    end: u64,
    id: Option<String>,
}

#[derive(Default)]
struct History {
    events: Vec<Event>,
    runs: Vec<Run>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    inode: u64,
    size: u64,
    modified: SystemTime,
}

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    Some(Stamp {
        inode: meta.ino(),
        size: meta.len(),
        modified: meta.modified().ok()?,
    })
}

struct Session {
    stamp: Stamp,
    wal: Option<Stamp>,
    cursor: codex::Cursor,
    history: History,
}

#[derive(Default)]
pub struct Monitor {
    sessions: [HashMap<PathBuf, Session>; 2],
    prices: pricing::Prices,
}

fn paths(home: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let t3 = std::env::var_os("T3CODE_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".AI/agents/t3"));
    (
        super::sidebar_status::codex_sessions(home),
        home.join(super::sidebar_status::AGY_DIR),
        t3.join("userdata/usage-model-rates.json"),
    )
}

fn agy_group(model: &str) -> Option<usize> {
    let lower = model.to_ascii_lowercase();
    if lower == "gemini" || lower.starts_with("gemini-") || lower.starts_with("gemini/") {
        Some(1)
    } else if lower.starts_with("claude-")
        || lower.starts_with("anthropic.")
        || lower.starts_with("anthropic/")
        || lower.starts_with("gpt-")
        || lower.starts_with("openai/")
        || lower.starts_with("o1")
        || lower.starts_with("o3")
        || lower.starts_with("o4")
    {
        Some(2)
    } else {
        None
    }
}

fn add_cost(total: &mut Option<f64>, amount: Option<f64>) {
    *total = (*total)
        .zip(amount)
        .map(|(a, b)| a + b)
        .filter(|n| n.is_finite());
}

impl Monitor {
    pub fn sample(&mut self, home: &Path, query: Query) -> Report {
        let (codex, agy, rates) = paths(home);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let mut report = self.collect(&codex, &agy, &rates, query, now);
        // These sources can include the same sessions as the local monitor.
        // Keep their observation times and totals separate.
        report.analytics = analytics::read(query.week, now);
        report.credit = credit::read();
        report
    }

    pub(crate) fn weekly_costs(
        &mut self,
        home: &Path,
        resets: [Option<u64>; 3],
        now: u64,
    ) -> [Option<f64>; 3] {
        let (codex, agy, rates) = paths(home);
        self.weekly_costs_from(&codex, &agy, &rates, resets, now)
    }

    fn weekly_costs_from(
        &mut self,
        codex: &Path,
        agy: &Path,
        rates: &Path,
        resets: [Option<u64>; 3],
        now: u64,
    ) -> [Option<f64>; 3] {
        let (available, partial) = self.sync(codex, agy, rates, now);
        let windows: [Option<u64>; 3] = std::array::from_fn(|g| {
            let reset = resets[g].filter(|&r| r > now)?;
            let start = reset.saturating_sub(7 * DAY);
            (start <= now).then_some(start)
        });
        let mut totals: [Option<f64>; 3] = std::array::from_fn(|g| {
            let lane = usize::from(g > 0);
            (windows[g].is_some() && available[lane] && !partial[lane]).then_some(0.0)
        });
        if let Some(start) = windows[0] {
            for session in self.sessions[CODEX].values() {
                for e in &session.history.events {
                    if e.at >= start && e.at <= now {
                        let amount = self
                            .prices
                            .estimate_parts(&e.model, e.counts)
                            .map(|p| p.iter().sum::<f64>());
                        add_cost(&mut totals[0], amount);
                    }
                }
            }
        }
        for session in self.sessions[AGY].values() {
            for e in &session.history.events {
                if e.at > now {
                    continue;
                }
                match agy_group(&e.model) {
                    Some(g) => {
                        if windows[g].is_some_and(|start| e.at >= start) {
                            let amount = self
                                .prices
                                .estimate_parts(&e.model, e.counts)
                                .map(|p| p.iter().sum::<f64>());
                            add_cost(&mut totals[g], amount);
                        }
                    }
                    None => {
                        for g in [1, 2] {
                            if windows[g].is_some_and(|start| e.at >= start) {
                                totals[g] = None;
                            }
                        }
                    }
                }
            }
        }
        totals
    }

    fn sync(&mut self, codex: &Path, agy: &Path, rates: &Path, now: u64) -> ([bool; 2], [bool; 2]) {
        self.prices.refresh(rates);
        let mut available = [false; 2];
        let mut partial = [false; 2];
        for (lane, root) in [(CODEX, codex), (AGY, agy)] {
            let Ok(entries) = fs::read_dir(root) else {
                self.sessions[lane].clear();
                continue;
            };
            available[lane] = true;
            let paths: Vec<_> = if lane == CODEX {
                super::sidebar_status::codex_logs(root).collect()
            } else {
                entries
                    .flatten()
                    .map(|f| f.path())
                    .filter(|p| p.extension().is_some_and(|s| s == "db"))
                    .collect()
            };
            let mut previous = std::mem::take(&mut self.sessions[lane]);
            for path in paths {
                let Some(file) = stamp(&path) else { continue };
                let wal = if lane == AGY {
                    stamp(&path.with_extension("db-wal"))
                } else {
                    None
                };
                let modified = wal.map_or(file.modified, |s| s.modified.max(file.modified));
                let changed = modified
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                if changed < now.saturating_sub(8 * DAY) {
                    continue;
                }
                let old = previous.remove(&path);
                let session = if let Some(s) = old.as_ref()
                    && s.stamp == file
                    && s.wal == wal
                {
                    old
                } else {
                    read_session(lane, &path, file, wal, old)
                };
                let Some(session) = session else {
                    partial[lane] = true;
                    continue;
                };
                self.sessions[lane].insert(path, session);
            }
        }
        (available, partial)
    }

    fn collect(
        &mut self,
        codex: &Path,
        agy: &Path,
        rates: &Path,
        query: Query,
        now: u64,
    ) -> Report {
        let (available, partial) = self.sync(codex, agy, rates, now);
        let mut report = Report::new(now, query);
        report.partial = partial[CODEX] || partial[AGY];
        let mut runs = HashMap::new();
        for lane in [CODEX, AGY] {
            if !available[lane] {
                continue;
            }
            report.agents[lane].available = true;
            for session in self.sessions[lane].values() {
                report.include(lane, &session.history, &self.prices, &mut runs);
            }
        }
        report.finish();
        report.pictures = Pictures::prepare(&report);
        report
    }
}

fn read_session(
    lane: usize,
    path: &Path,
    file: Stamp,
    wal: Option<Stamp>,
    old: Option<Session>,
) -> Option<Session> {
    let mut session = Session {
        stamp: file,
        wal,
        history: History::default(),
        cursor: codex::Cursor::default(),
    };
    if lane == AGY {
        session.history = agy::read(path).ok()?;
    } else {
        if let Some(s) = old
            && s.stamp.inode == file.inode
            && s.stamp.size < file.size
        {
            session.cursor = s.cursor;
            session.history = s.history;
        }
        session
            .cursor
            .read(path, file.size, &mut session.history)
            .ok()?;
    }
    Some(session)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) fn sample_report() -> Report {
    let mut r = Report::new(1_790_000_000, Query::default());
    for lane in [ASTRA, NEON] {
        let history = History {
            events: vec![Event {
                at: r.now - 15,
                model: format!("agent-{lane}"),
                counts: Counts {
                    input: 100,
                    output: 30,
                    ..Default::default()
                },
            }],
            runs: vec![Run {
                start: r.now - 75,
                end: r.now - 15,
                id: None,
            }],
        };
        r.agents[lane].available = true;
        r.include(
            lane,
            &history,
            &pricing::Prices::default(),
            &mut HashMap::new(),
        );
    }
    for item in &mut r.models {
        item.cost = Some(2.5);
    }
    r.finish();
    load_portraits();
    r.pictures = Pictures::prepare(&r);
    r
}
