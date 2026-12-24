use super::{History, Pictures, Query, pricing::Prices};
use chrono::NaiveDate;
use std::collections::HashMap;

#[derive(Debug, Clone, Default)]
pub struct Agent {
    pub available: bool,
    pub model: String,
    pub latest: Option<u64>,
    pub tokens: u64,
    pub runs: usize,
    pub cost: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct Model {
    pub name: String,
    pub color: usize,
    pub tokens: u64,
    pub cost: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct Execution {
    pub lane: usize,
    pub start: u64,
    pub end: u64,
}

#[derive(Debug, Clone)]
pub struct Report {
    pub now: u64,
    pub analytics: super::analytics::Analytics,
    pub credit: super::credit::Credit,
    pub query: Query,
    pub partial: bool,
    pub agents: [Agent; 2],
    pub cost_trend: Vec<[Option<f64>; 2]>,
    pub type_tokens: [u64; 4],
    pub type_costs: Option<[f64; 4]>,
    pub trend: Vec<u64>,
    pub rate: [f64; 61],
    pub models: Vec<Model>,
    pub runs: Vec<Execution>,
    pub heat: [[Option<u32>; 24]; 7],
    pub today: NaiveDate,
    pub pictures: Pictures,
}

fn local(at: u64) -> Option<(NaiveDate, usize, i32)> {
    let seconds: libc::time_t = at.try_into().ok()?;
    // SAFETY: localtime_r uses caller-owned storage, checked before reading.
    let t = unsafe {
        let mut tm = std::mem::MaybeUninit::uninit();
        if libc::localtime_r(&seconds, tm.as_mut_ptr()).is_null() {
            return None;
        }
        tm.assume_init()
    };
    let day = NaiveDate::from_ymd_opt(t.tm_year + 1900, (t.tm_mon + 1) as u32, t.tm_mday as u32)?;
    Some((day, t.tm_hour as usize, t.tm_min))
}

pub fn local_date(at: u64) -> Option<NaiveDate> {
    local(at).map(|(day, _, _)| day)
}

pub fn local_clock(at: u64) -> String {
    local(at).map_or_else(|| "—".into(), |(_, h, m)| format!("{h:02}:{m:02}"))
}

pub fn local_stamp(at: u64) -> String {
    local(at).map_or_else(
        || "—".into(),
        |(d, h, m)| format!("{} {h:02}:{m:02}", d.format("%m/%d")),
    )
}

impl Report {
    pub(super) fn new(now: u64, query: Query) -> Self {
        let (today, hour, _) = local(now).unwrap_or_default();
        let mut heat = [[Some(0); 24]; 7];
        heat[6][hour + 1..].fill(None);
        Self {
            now,
            query,
            analytics: Default::default(),
            credit: Default::default(),
            partial: false,
            agents: Default::default(),
            cost_trend: vec![[Some(0.); 2]; if query.week { 56 } else { 24 }],
            type_tokens: [0; 4],
            type_costs: Some([0.; 4]),
            trend: vec![0; if query.week { 56 } else { 24 }],
            rate: [0.; 61],
            models: vec![],
            runs: vec![],
            heat,
            today,
            pictures: Pictures::default(),
        }
    }

    pub(super) fn include(
        &mut self,
        lane: usize,
        history: &History,
        prices: &Prices,
        seen: &mut HashMap<String, usize>,
    ) {
        let span = self.query.seconds();
        let agent = &mut self.agents[lane];
        agent.available = true;
        for e in &history.events {
            let Some(age) = self.now.checked_sub(e.at) else {
                continue;
            };
            if agent.latest.is_none_or(|t| e.at > t) {
                agent.latest = Some(e.at);
                agent.model.clone_from(&e.model);
            }
            if let Some((day, hour, _)) = local(e.at) {
                let days = self.today.signed_duration_since(day).num_days();
                if (0..7).contains(&days)
                    && let Some(cell) = &mut self.heat[6 - days as usize][hour]
                {
                    *cell = cell.saturating_add(1);
                }
            }
            if age >= span {
                continue;
            }
            let tokens = e.counts.total();
            let parts = prices.estimate_parts(&e.model, e.counts);
            let amount = parts.map(|p| p.iter().sum::<f64>());
            agent.cost = if agent.tokens == 0 {
                amount
            } else {
                add(agent.cost, amount)
            };
            agent.tokens += tokens;
            for (total, value) in self.type_tokens.iter_mut().zip([
                e.counts.input,
                e.counts.read,
                e.counts.write,
                e.counts.output,
            ]) {
                *total += value;
            }
            self.type_costs = self.type_costs.zip(parts).map(|(mut totals, parts)| {
                for (v, c) in totals.iter_mut().zip(parts) {
                    *v += c;
                }
                totals
            });
            let i = self.trend.len() - 1 - (age * self.trend.len() as u64 / span) as usize;
            self.trend[i] += tokens;
            self.cost_trend[i][lane] = add(self.cost_trend[i][lane], amount);
            // A new rate sample every five seconds, always over (t - 60s, t].
            if age < 360 {
                for (i, rate) in self.rate.iter_mut().rev().enumerate() {
                    let end = 5 * i as u64;
                    if (end..end + 60).contains(&age) {
                        *rate += e.counts.output as f64 / 60.;
                    }
                }
            }
            let model = if let Some(m) = self.models.iter_mut().find(|m| m.name == e.model) {
                m
            } else {
                self.models.push(Model {
                    name: e.model.clone(),
                    color: lane,
                    tokens: 0,
                    cost: Some(0.),
                });
                self.models.last_mut().unwrap()
            };
            model.tokens += tokens;
            model.cost = add(model.cost, amount);
        }
        for run in &history.runs {
            if run.start > self.now || run.end <= self.now.saturating_sub(span) {
                continue;
            }
            if let Some(id) = &run.id {
                if let Some(&index) = seen.get(id) {
                    let other = &mut self.runs[index];
                    other.start = other.start.min(run.start);
                    other.end = other.end.max(run.end);
                    continue;
                }
                seen.insert(id.clone(), self.runs.len());
            }
            agent.runs += 1;
            self.runs.push(Execution {
                lane,
                start: run.start,
                end: run.end.min(self.now),
            });
        }
    }

    pub(super) fn finish(&mut self) {
        self.models
            .sort_by(|a, b| b.tokens.cmp(&a.tokens).then_with(|| a.name.cmp(&b.name)));
        // Reserve each character's color for its most-used model, regardless
        // of its position in the combined ranking.
        let mut assigned = [false; 2];
        let mut extra = 2;
        for model in &mut self.models {
            if assigned[model.color] {
                model.color = extra;
                extra += 1;
            } else {
                assigned[model.color] = true;
            }
        }
        self.runs.sort_by_key(|r| std::cmp::Reverse(r.start));
        if !self.agents.iter().any(|a| a.available) {
            self.heat = [[None; 24]; 7];
        }
    }

    pub fn tokens(&self) -> u64 {
        self.agents.iter().map(|a| a.tokens).sum()
    }

    pub fn hours(&self) -> [u32; 24] {
        std::array::from_fn(|h| self.heat.iter().filter_map(|day| day[h]).sum())
    }

    pub fn cost(&self) -> Option<f64> {
        if self.partial || self.models.is_empty() {
            return None;
        }
        self.models
            .iter()
            .map(|m| m.cost)
            .sum::<Option<f64>>()
            .filter(|v| v.is_finite())
    }
}

fn add(total: Option<f64>, amount: Option<f64>) -> Option<f64> {
    total
        .zip(amount)
        .map(|(a, b)| a + b)
        .filter(|n| n.is_finite())
}
