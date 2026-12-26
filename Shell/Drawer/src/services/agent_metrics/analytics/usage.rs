//! Seven local calendar days from T3's already deduplicated day summaries.
use super::{Analytics, millis};
use crate::services::agent_metrics::model_name;
use chrono::{Days, NaiveDate};
use serde::Deserialize;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(super) struct Snapshot {
    pub(super) end: u64,
    pub(super) week: Analytics,
    pub(super) scope: Scope,
}

/// Scan caches are shared between profiles and can outlive their registration.
#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Scope {
    pub(super) roots: [Vec<PathBuf>; 4],
    pub(super) expects_files: [bool; 4],
}

impl Scope {
    pub(super) fn includes(&self, route: usize, path: &str) -> bool {
        self.roots[route]
            .iter()
            .any(|root| Path::new(path).starts_with(root))
    }
}

#[derive(Default)]
pub(super) struct Buckets {
    data: Analytics,
    models: HashMap<String, u64>,
}

impl Buckets {
    pub(super) fn new(count: usize) -> Self {
        let mut buckets = Self::default();
        buckets.data.series.resize(count, [0; 4]);
        buckets
    }

    pub(super) fn add(&mut self, index: usize, route: usize, model: &str, parts: [u64; 4]) {
        // The source includes reasoning in output, so only add these four fields.
        let total = parts.into_iter().fold(0u64, u64::saturating_add);
        if total == 0 {
            return;
        }
        for (slot, count) in self.data.types.iter_mut().zip(parts) {
            *slot = slot.saturating_add(count);
        }
        let slot = &mut self.data.series[index][route];
        *slot = slot.saturating_add(total);
        let name = model_name(model);
        let slot = self
            .models
            .entry(if name.is_empty() { "—".into() } else { name })
            .or_default();
        *slot = slot.saturating_add(total);
    }

    pub(super) fn finish(mut self, available: [bool; 4], partial: bool) -> Analytics {
        self.data.models = self.models.into_iter().collect();
        self.data
            .models
            .sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        self.data.models.truncate(5);
        self.data.available = available;
        self.data.partial = partial || available.contains(&false);
        if !available.contains(&true) {
            self.data.series.clear();
        }
        self.data
    }
}

pub(super) fn codex_route(path: &str) -> usize {
    usize::from(path.split('/').any(|segment| segment == "openai-api"))
}

fn route(provider: &str, path: &str) -> Option<usize> {
    match provider {
        "codex" => Some(codex_route(path)),
        "antigravity" => Some(2),
        "opencode" => Some(3),
        _ => None,
    }
}

#[derive(Deserialize)]
struct SummaryCache {
    version: u32,
    entries: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    summary: Summary,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
    contract_version: u32,
    read_at: String,
    since_day: String,
    until_day: String,
    buckets: Vec<Bucket>,
    sources: Vec<Source>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Source {
    fingerprint: Fingerprint,
    status: String,
    scanned_files: u64,
    skipped_files: u64,
    malformed_records: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fingerprint {
    provider: String,
    resolved_home_path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bucket {
    day: String,
    provider: String,
    source_path: String,
    model: String,
    totals: Totals,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Totals {
    uncached_input_tokens: u64,
    cached_input_tokens: u64,
    cache_creation_tokens: u64,
    output_tokens: u64,
}

pub(super) fn decode(bytes: &[u8]) -> Option<Snapshot> {
    let cache: SummaryCache = serde_json::from_slice(bytes).ok()?;
    if cache.version != 1 {
        return None;
    }
    let (end, start, entry) = cache
        .entries
        .into_iter()
        .filter_map(|e| {
            let s = e.summary;
            let end = millis(&s.read_at)?;
            let today = s.until_day.parse::<NaiveDate>().ok()?;
            let start = today.checked_sub_days(Days::new(6))?;
            let since = s.since_day.parse::<NaiveDate>().ok()?;
            (s.contract_version == 6 && since <= start).then_some((end, start, s))
        })
        .max_by_key(|(end, _, _)| *end)?;
    let mut buckets = Buckets::new(7);
    let mut partial = false;
    let mut scope = Scope::default();
    for s in entry.sources {
        let path = s.fingerprint.resolved_home_path;
        let Some(route) = route(&s.fingerprint.provider, &path) else {
            continue;
        };
        // T3 probes several optional Antigravity directories. Missing ones
        // don't invalidate a different, successfully scanned directory.
        if s.status == "missing" {
            continue;
        }
        if s.status != "ok" || path.is_empty() {
            partial = true;
            continue;
        }
        partial |= s.skipped_files > 0 || s.malformed_records > 0;
        scope.roots[route].push(path.into());
        scope.expects_files[route] |= s.scanned_files > 0;
    }
    for b in entry.buckets {
        let Ok(day) = b.day.parse::<NaiveDate>() else {
            partial = true;
            continue;
        };
        let delta = day.signed_duration_since(start).num_days();
        if !(0..7).contains(&delta) {
            continue;
        }
        let Some(route) = route(&b.provider, &b.source_path) else {
            continue;
        };
        if !scope.includes(route, &b.source_path) {
            continue;
        }
        let t = b.totals;
        buckets.add(
            delta as usize,
            route,
            &b.model,
            [
                t.uncached_input_tokens,
                t.cached_input_tokens,
                t.cache_creation_tokens,
                t.output_tokens,
            ],
        );
    }
    Some(Snapshot {
        end,
        week: buckets.finish(
            scope.roots.each_ref().map(|roots| !roots.is_empty()),
            partial,
        ),
        scope,
    })
}
