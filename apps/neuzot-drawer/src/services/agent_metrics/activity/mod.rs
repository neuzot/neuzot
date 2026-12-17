//! Local turn history, requested only while the user is looking at Activity.
//! Keep excerpts out of the always-on sidebar, chart cache, diagnostics and disk.
mod jsonl;

use super::{DAY, Stamp, agy, stamp};
use crate::services::sidebar_status::{
    AGY_DIR, EVENT_DIRS, PICKLE_LOG, codex_logs, codex_sessions, entries,
};
use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

const LIMIT: usize = 100;
const MAX_FILES: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Running,
    Done,
    Failed,
    Stopped,
    Unfinished,
}

pub struct Task {
    pub id: u64,
    pub agent: &'static str,
    pub start: u64,
    pub last: u64,
    pub status: Status,
    pub project: String,
    pub request: String,
    pub summary: String,
    pub files: Vec<String>,
    pub file_count: Option<usize>,
    pub tokens: Option<u64>,
}

fn key(value: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

pub(super) fn excerpt(s: &str, limit: usize) -> String {
    let mut result = String::new();
    let mut space = false;
    let mut left = limit;
    for ch in s.chars() {
        if ch.is_whitespace() || ch.is_control() {
            space = !result.is_empty();
        } else if !matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            if left <= usize::from(space) {
                result.push('…');
                break;
            }
            if space {
                result.push(' ');
                left -= 1;
                space = false;
            }
            left -= 1;
            result.push(ch);
        }
    }
    result
}

impl Task {
    pub(super) fn new(agent: &'static str, identity: impl Hash, start: u64) -> Self {
        Self {
            id: key((agent, identity)),
            agent,
            start,
            last: start,
            status: Status::Running,
            project: String::new(),
            request: String::new(),
            summary: String::new(),
            files: vec![],
            file_count: None,
            tokens: None,
        }
    }

    pub fn status_at(&self, now: u64) -> Status {
        if self.status == Status::Running && now.saturating_sub(self.last) > 15 * 60 {
            Status::Unfinished
        } else {
            self.status
        }
    }

    pub(super) fn add_tokens(&mut self, n: u64) {
        if n > 0 {
            self.tokens = Some(self.tokens.unwrap_or_default().saturating_add(n));
        }
    }

    pub(super) fn change(&mut self, path: &str) {
        let path = excerpt(path.trim_start_matches("file://"), 512);
        if path.is_empty() || self.files.contains(&path) {
            return;
        }
        if self.files.len() < MAX_FILES {
            self.files.push(path);
            self.file_count = Some(self.files.len());
        } else {
            // The list is capped. Do not count further edits to the same path twice.
            self.file_count = None;
        }
    }
}

#[derive(Clone)]
struct Source {
    file: Stamp,
    wal: Option<Stamp>,
    tasks: Vec<Arc<Task>>,
    partial: bool,
}

#[derive(Default)]
pub struct Feed {
    pub now: u64,
    pub tasks: Vec<Arc<Task>>,
    pub partial: bool,
    sources: HashMap<PathBuf, Source>,
}

impl std::fmt::Debug for Feed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Feed")
            .field("tasks", &self.tasks.len())
            .field("partial", &self.partial)
            .finish()
    }
}

impl Feed {
    pub fn read(home: &Path, previous: Option<&Self>) -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        Self::collect(home, &codex_sessions(home), now, previous)
    }

    fn collect(home: &Path, codex: &Path, now: u64, previous: Option<&Self>) -> Self {
        let mut feed = Self {
            now,
            ..Self::default()
        };
        let mut logs = vec![];
        let since = now.saturating_sub(7 * DAY);
        let mut push = |agent: &'static str, path: PathBuf| {
            let Some(file) = stamp(&path) else { return };
            let wal = if agent == "AGY" {
                stamp(&path.with_extension("db-wal"))
            } else {
                None
            };
            let modified = wal.map_or(file.modified, |s| s.modified.max(file.modified));
            let at = modified
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            if at >= since {
                logs.push((at, agent, path, file, wal));
            }
        };
        for path in codex_logs(codex) {
            push("Codex", path);
        }
        for path in
            entries(&home.join(AGY_DIR)).filter(|p| p.extension().is_some_and(|e| e == "db"))
        {
            push("AGY", path);
        }
        for (name, dir) in EVENT_DIRS {
            for root in entries(&home.join(dir)) {
                push(name, root.join("events.jsonl"));
            }
        }
        push("Big Pickle", home.join(PICKLE_LOG));
        logs.sort_by_key(|log| std::cmp::Reverse(log.0));
        let mut seen = HashSet::new();
        for (at, agent, path, file, wal) in logs {
            if feed.tasks.len() == LIMIT && feed.tasks[LIMIT - 1].last > at {
                break;
            }
            let source = if let Some(old) = previous.and_then(|p| p.sources.get(&path))
                && old.file == file
                && old.wal == wal
            {
                old.clone()
            } else {
                let mut partial = false;
                let tasks = if agent == "AGY" {
                    agy::turns::read(&path, &mut partial).ok()
                } else {
                    jsonl::read(&path, agent, file.size, &mut partial).ok()
                };
                let Some(mut tasks) = tasks else {
                    feed.partial = true;
                    continue;
                };
                tasks.retain(|task| (since..=now.saturating_add(1)).contains(&task.last));
                tasks.sort_by_key(|task| std::cmp::Reverse(task.last));
                tasks.truncate(LIMIT);
                Source {
                    file,
                    wal,
                    tasks: tasks.into_iter().map(Arc::new).collect(),
                    partial,
                }
            };
            feed.partial |= source.partial;
            feed.tasks.extend(
                source
                    .tasks
                    .iter()
                    .filter(|task| task.last >= since && seen.insert(task.id))
                    .cloned(),
            );
            feed.sources.insert(path, source);
            feed.tasks
                .sort_by_key(|task| std::cmp::Reverse((task.last, task.start, task.id)));
            feed.tasks.truncate(LIMIT);
        }
        feed
    }
}

#[cfg(test)]
pub(crate) fn sample_feed(ids: impl IntoIterator<Item = u64>) -> Arc<Feed> {
    let now = 1_700_000_000;
    let tasks = ids
        .into_iter()
        .map(|id| {
            let mut task = Task::new("Codex", id, now - 65);
            task.id = id;
            task.status = Status::Done;
            task.last = now;
            task.request = format!("작업 {id}");
            task.summary = "결과".into();
            task.project = "/tmp/demo".into();
            task.tokens = Some(1_234_567);
            for i in 0..32 {
                task.change(&format!("src/file{i}.rs"));
            }
            Arc::new(task)
        })
        .collect();
    Arc::new(Feed {
        tasks,
        now,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests;
