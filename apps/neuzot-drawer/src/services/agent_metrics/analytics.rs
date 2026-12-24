//! Read-only projections of T3's local caches. No token counts from the
//! Drawer monitor are added here, because both can cover the same sessions.
mod records;
#[cfg(test)]
mod tests;
mod usage;

use super::{Stamp, agy, stamp};
use chrono::{DateTime, SecondsFormat};
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[derive(Clone, Copy, Debug, Default)]
pub struct Limit {
    pub remaining: Option<f64>,
    pub reset_at: Option<u64>,
    pub checked_at: u64,
}

type Runs = [[u64; 4]; 6];

#[derive(Clone, Debug, Default)]
pub struct Analytics {
    pub read_at: u64,
    /// Columns are Codex subscription, Codex API, AGY, OpenCode.
    pub series: Vec<[u64; 4]>,
    /// False means no source for this column, distinct from a measured zero.
    pub available: [bool; 4],
    /// Uncached input, cache read, cache write, output (including reasoning).
    pub types: [u64; 4],
    pub models: Vec<(String, u64)>,
    pub runs: Option<Runs>,
    pub limits: [Limit; 9],
    pub partial: bool,
}

fn millis(value: &str) -> Option<u64> {
    DateTime::parse_from_rfc3339(value)
        .ok()?
        .timestamp_millis()
        .try_into()
        .ok()
}

// Keep only normalized data in memory. Missing, malformed and unsupported
// versions are unknown, and will be retried on the next file change.
#[derive(Default)]
struct Cached<T> {
    stamp: Option<Stamp>,
    data: Option<T>,
}

impl<T> Cached<T> {
    fn get(&mut self, path: &Path, decode: impl FnOnce(&[u8]) -> Option<T>) -> Option<&T> {
        let current = stamp(path);
        if current != self.stamp {
            self.stamp = current;
            self.data = current
                .filter(|s| s.size <= 128 * 1024 * 1024)
                .and_then(|_| fs::read(path).ok())
                .and_then(|bytes| decode(&bytes));
        }
        self.data.as_ref()
    }
}

#[derive(Default)]
struct Cache {
    root: PathBuf,
    summary: Cached<usage::Snapshot>,
    scan_scope: usage::Scope,
    scans: [Cached<records::Table>; 3],
    quotas: [Cached<[Limit; 9]>; 3],
}

pub fn read(week: bool, now: u64) -> Analytics {
    static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
    let root = std::env::var_os("T3CODE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::paths::home_dir().join(".AI/agents/t3"));
    let mut cache = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    let cache = cache.get_or_insert_with(Cache::default);
    if cache.root != root {
        *cache = Cache {
            root,
            ..Cache::default()
        };
    }
    cache.read(week, now)
}

impl Cache {
    fn read(&mut self, week: bool, now: u64) -> Analytics {
        let base = self.root.join("userdata");
        let summary = self
            .summary
            .get(&base.join("usage-summary-cache-v1.json"), usage::decode);
        let mut result = Analytics::default();
        let end = summary
            .map(|s| s.end)
            .filter(|&ms| ms / 1000 <= now)
            .unwrap_or_else(|| now.saturating_mul(1000));
        if let Some(snapshot) = summary.filter(|s| s.end == end) {
            result = if week {
                snapshot.week.clone()
            } else {
                // A profile can be disabled without rewriting its scan file.
                if self.scan_scope != snapshot.scope {
                    self.scans = Default::default();
                    self.scan_scope.clone_from(&snapshot.scope);
                }
                records::day(&base, &mut self.scans, end, &snapshot.scope)
            };
            result.read_at = end / 1000;
            result.partial |= snapshot.week.partial || now.saturating_sub(result.read_at) > 3600;
        } else {
            result.partial = true;
        }
        result.runs = read_runs(&base.join("statev2.sqlite"), week, end);
        result.limits = self.limits(now);
        result
    }

    fn limits(&mut self, now: u64) -> [Limit; 9] {
        let mut out = [Limit::default(); 9];
        for (i, name) in ["codex", "antigravity", "opencode"].iter().enumerate() {
            let path = self.root.join("caches").join(format!("{name}.json"));
            if let Some(windows) = self.quotas[i].get(&path, |data| decode_limits(name, data)) {
                for (slot, &window) in out.iter_mut().zip(windows) {
                    if window.checked_at != 0 && window.checked_at <= now {
                        *slot = window;
                        if window.reset_at.is_some_and(|t| t <= now) {
                            slot.remaining = None;
                        }
                    }
                }
            }
        }
        out
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Provider {
    status: String,
    usage_limits: Windows,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Windows {
    checked_at: String,
    windows: Vec<Window>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Window {
    id: String,
    kind: String,
    used_percent: Option<f64>,
    resets_at: Option<String>,
}

fn decode_limits(provider: &str, data: &[u8]) -> Option<[Limit; 9]> {
    let state: Provider = serde_json::from_slice(data).ok()?;
    if state.status != "ready" {
        return None;
    }
    let checked_at = millis(&state.usage_limits.checked_at)? / 1000;
    let mut out = [Limit::default(); 9];
    for w in state.usage_limits.windows {
        let slot = match (provider, w.id.as_str(), w.kind.as_str()) {
            ("codex", _, "session") => 0,
            ("codex", _, "weekly") => 1,
            ("antigravity", "gemini-5h", "session") => 2,
            ("antigravity", "gemini-weekly", "weekly") => 3,
            ("antigravity", "3p-5h", "session") => 4,
            ("antigravity", "3p-weekly", "weekly") => 5,
            ("opencode", "go_rolling", "session") => 6,
            ("opencode", "go_weekly", "weekly") => 7,
            ("opencode", "go_monthly", "monthly") => 8,
            _ => continue,
        };
        let reset_at = match w.resets_at {
            Some(s) => match millis(&s) {
                Some(ms) => Some(ms / 1000),
                None => continue,
            },
            None => None,
        };
        out[slot] = Limit {
            checked_at,
            reset_at,
            remaining: w
                .used_percent
                .filter(|p| (0.0..=100.0).contains(p))
                .map(|p| 100.0 - p),
        };
    }
    Some(out)
}

fn read_runs(path: &Path, week: bool, end: u64) -> Option<Runs> {
    let end = DateTime::from_timestamp_millis(end.try_into().ok()?)?
        .to_rfc3339_opts(SecondsFormat::Millis, true);
    let db = agy::open(path).ok()?;
    let mut query = db
        .prepare(
            "SELECT provider_instance_id, status, COUNT(*)
         FROM orchestration_v2_projection_runs
         WHERE requested_at >= CASE WHEN ?1
           THEN strftime('%Y-%m-%dT%H:%M:%fZ', ?2, 'localtime', 'start of day', '-6 days', 'utc')
           ELSE strftime('%Y-%m-%dT%H:%M:%fZ', ?2, '-1 day') END
           AND requested_at < ?2
         GROUP BY provider_instance_id, status",
        )
        .ok()?;
    let mut rows = query.query(rusqlite::params![week, end]).ok()?;
    let mut out = Runs::default();
    while let Some(row) = rows.next().ok()? {
        let Some(provider) = row.get::<_, Option<String>>(0).ok()? else {
            continue;
        };
        let route = match provider.as_str() {
            "codex" | "codex-vanilla" => 0,
            "codex-api" | "codex-api-vanilla" => 1,
            "openai-dots" => 2,
            "agy_agy" | "antigravity" | "antigravity-vanilla" => 3,
            "gemini-web" | "gemini-web-local" => 4,
            "opencode" | "opencode-vanilla" => 5,
            _ => continue,
        };
        let state = match row.get::<_, String>(1).ok()?.as_str() {
            "completed" => 0,
            "failed" => 1,
            "cancelled" => 2,
            "interrupted" => 3,
            _ => continue,
        };
        out[route][state] += row.get::<_, u64>(2).ok()?;
    }
    Some(out)
}
