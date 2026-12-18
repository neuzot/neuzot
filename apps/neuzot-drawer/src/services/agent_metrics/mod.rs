//! On-demand dashboard snapshots. The AGY quota probe runs independently of
//! the worker that reads local history and prepares chart textures.
pub mod activity;
mod agy;
mod codex;
mod plots;
mod pricing;
mod summary;

pub use agy::limits::AgyUsage;
pub use plots::{Metric, Pictures, load_portraits, pigment, portrait};
use std::{
    collections::HashMap,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
pub use summary::{Report, local_clock, local_stamp};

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
    agy: agy::limits::Probe,
}

impl Monitor {
    pub fn sample(&mut self, home: &Path, query: Query) -> Report {
        self.agy.refresh(home);
        let codex = super::sidebar_status::codex_sessions(home);
        let t3 = std::env::var_os("T3CODE_HOME")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".AI/agents/t3"));
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let mut report = self.collect(
            &codex,
            &home.join(super::sidebar_status::AGY_DIR),
            &t3.join("userdata/usage-model-rates.json"),
            query,
            now,
        );
        report.agy = self.agy.snapshot();
        report
    }

    fn collect(
        &mut self,
        codex: &Path,
        agy: &Path,
        rates: &Path,
        query: Query,
        now: u64,
    ) -> Report {
        self.prices.refresh(rates);
        let mut report = Report::new(now, query);
        let mut runs = HashMap::new();
        for (lane, root) in [(CODEX, codex), (AGY, agy)] {
            let Ok(entries) = fs::read_dir(root) else {
                self.sessions[lane].clear();
                continue;
            };
            report.agents[lane].available = true;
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
                    report.partial = true;
                    continue;
                };
                report.include(lane, &session.history, &self.prices, &mut runs);
                self.sessions[lane].insert(path, session);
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
