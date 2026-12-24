//! T3's day buckets cannot describe a rolling 24h window. Cache only the
//! normalized token records, discarding file names, session IDs and merge keys.
use super::{
    Analytics, Cached,
    usage::{Buckets, Scope, codex_route},
};
use serde::{Deserialize, de::IgnoredAny};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};

#[derive(Default)]
pub(super) struct Table {
    rows: Vec<Record>,
    seen: [bool; 4],
}

struct Record {
    at: u64,
    model: String,
    parts: [u64; 4],
    route: usize,
}

impl Table {
    // T3's mergeUsageCopies keeps the first record and takes the maximum of
    // each token category. Only non-null keys identify duplicate requests.
    fn add(&mut self, keys: &mut HashMap<String, usize>, key: Option<String>, row: Record) {
        if let Some(key) = key {
            let index = *keys.entry(key).or_insert(self.rows.len());
            if let Some(first) = self.rows.get_mut(index) {
                for (part, other) in first.parts.iter_mut().zip(row.parts) {
                    *part = (*part).max(other);
                }
                return;
            }
        }
        self.rows.push(row);
    }
}

pub(super) fn day(
    base: &Path,
    scans: &mut [Cached<Table>; 3],
    end: u64,
    scope: &Scope,
) -> Analytics {
    const SPAN: u64 = 86_400_000;
    let start = end.saturating_sub(SPAN);
    let mut buckets = Buckets::new(12);
    let mut available = [false; 4];
    let files = [
        (
            "usage-scan-cache-v18.json",
            codex as fn(&[u8], &Scope) -> Option<Table>,
            0..2,
        ),
        ("usage-antigravity-cache-v1.json", antigravity, 2..3),
        ("usage-opencode-cache-v1.json", opencode, 3..4),
    ];
    for (cache, (name, decode, routes)) in scans.iter_mut().zip(files) {
        let Some(table) = cache.get(&base.join(name), |data| decode(data, scope)) else {
            continue;
        };
        for route in routes {
            available[route] = table.seen[route]
                || (!scope.roots[route].is_empty() && !scope.expects_files[route]);
        }
        for row in &table.rows {
            if (start..end).contains(&row.at) {
                let index = ((row.at - start) / (SPAN / 12)) as usize;
                buckets.add(index, row.route, &row.model, row.parts);
            }
        }
    }
    buckets.finish(available, false)
}

// Positional rows are version-specific. Only keep request keys while merging,
// ignoring session indexes, reasoning (included in output), prices and speed.
type Skip = IgnoredAny;
type CodexRow = (
    u64,
    usize,
    Skip,
    u64,
    u64,
    u64,
    u64,
    Skip,
    Option<String>,
    Skip,
    Skip,
    Skip,
);
type OpenCodeRow = (
    u64,
    usize,
    Skip,
    Skip,
    u64,
    u64,
    u64,
    u64,
    Skip,
    Skip,
    Option<String>,
);

#[derive(Deserialize)]
struct Scan {
    version: u32,
    models: Vec<String>,
    files: BTreeMap<String, File>,
}

#[derive(Deserialize)]
struct File {
    p: String,
    r: Vec<CodexRow>,
}

fn codex(data: &[u8], scope: &Scope) -> Option<Table> {
    let scan: Scan = serde_json::from_slice(data).ok()?;
    if scan.version != 18 {
        return None;
    }
    let mut out = Table::default();
    let mut keys = HashMap::new();
    for (path, file) in scan.files {
        let route = codex_route(&path);
        if file.p != "codex" || !scope.includes(route, &path) {
            continue;
        }
        out.seen[route] = true;
        for (at, idx, _, input, read, write, output, _, key, ..) in file.r {
            out.add(
                &mut keys,
                key,
                Record {
                    at,
                    route,
                    model: scan.models.get(idx)?.clone(),
                    parts: [input, read, write, output],
                },
            );
        }
    }
    Some(out)
}

#[derive(Deserialize)]
struct Databases<T> {
    version: u32,
    strings: Vec<String>,
    databases: BTreeMap<String, T>,
}

#[derive(Deserialize)]
struct OpenCode {
    r: Vec<OpenCodeRow>,
}

fn opencode(data: &[u8], scope: &Scope) -> Option<Table> {
    let cache: Databases<OpenCode> = serde_json::from_slice(data).ok()?;
    if cache.version != 1 {
        return None;
    }
    let mut out = Table::default();
    let mut keys = HashMap::new();
    for (path, db) in cache.databases {
        if !scope.includes(3, &path) {
            continue;
        }
        out.seen[3] = true;
        for (at, idx, _, _, input, read, write, output, _, _, key) in db.r {
            out.add(
                &mut keys,
                key,
                Record {
                    at,
                    route: 3,
                    model: cache.strings.get(idx)?.clone(),
                    parts: [input, read, write, output],
                },
            );
        }
    }
    Some(out)
}

#[derive(Deserialize)]
struct Antigravity {
    #[serde(default)]
    m: Vec<(u64, Option<usize>)>,
    #[serde(default)]
    c: Vec<Candidate>,
    #[serde(default)]
    n: bool,
}

// Multiple databases may contain partial copies of a single generation.
// Each key links all rows sharing it; the links can be transitive.
#[derive(Deserialize)]
struct Candidate {
    at: u64,
    model: usize,
    _session: Skip,
    input: u64,
    read: u64,
    write: u64,
    output: u64,
    _reasoning: Skip,
    _dedupe: Skip,
    model_id: u64,
    model_quality: u64,
    time_quality: u64,
    keys: Vec<String>,
}

impl Candidate {
    fn merge(&mut self, other: &Self) {
        if other.model_quality > self.model_quality {
            self.model = other.model;
            self.model_quality = other.model_quality;
        }
        if other.time_quality > self.time_quality
            || (other.time_quality == self.time_quality && other.at < self.at)
        {
            self.at = other.at;
            self.time_quality = other.time_quality;
        }
        self.input = self.input.max(other.input);
        self.read = self.read.max(other.read);
        self.write = self.write.max(other.write);
        self.output = self.output.max(other.output);
    }
}

fn root(parents: &mut [usize], mut i: usize) -> usize {
    while parents[i] != i {
        parents[i] = parents[parents[i]];
        i = parents[i];
    }
    i
}

fn antigravity(data: &[u8], scope: &Scope) -> Option<Table> {
    let mut cache: Databases<Antigravity> = serde_json::from_slice(data).ok()?;
    if cache.version != 1 {
        return None;
    }
    cache.databases.retain(|path, _| scope.includes(2, path));
    let mut out = Table::default();
    out.seen[2] = cache.databases.values().any(|db| !db.n);
    let mut models = HashMap::new();
    for db in cache.databases.values() {
        for &(id, name) in &db.m {
            let known = models.entry(id).or_insert(name);
            if *known != name {
                *known = None;
            }
        }
    }
    let mut parents = Vec::new();
    let mut keys = HashMap::new();
    let mut candidates = Vec::new();
    for db in cache.databases.into_values().filter(|db| !db.n) {
        for mut row in db.c {
            if row.model_quality < 4
                && let Some(&Some(model)) = models.get(&row.model_id)
            {
                row.model = model;
                row.model_quality = 3;
            }
            let i = parents.len();
            parents.push(i);
            for key in std::mem::take(&mut row.keys) {
                if let Some(&previous) = keys.get(&key) {
                    let a = root(&mut parents, i);
                    let b = root(&mut parents, previous);
                    parents[a.max(b)] = a.min(b);
                } else {
                    keys.insert(key, i);
                }
            }
            candidates.push(row);
        }
    }
    for i in 0..candidates.len() {
        let parent = root(&mut parents, i);
        if parent != i {
            // Unions always keep the earliest row as the group's owner.
            let (earlier, later) = candidates.split_at_mut(i);
            earlier[parent].merge(&later[0]);
        }
    }
    for (i, row) in candidates.into_iter().enumerate() {
        if parents[i] == i {
            out.rows.push(Record {
                at: row.at,
                route: 2,
                model: cache.strings.get(row.model)?.clone(),
                parts: [row.input, row.read, row.write, row.output],
            });
        }
    }
    Some(out)
}
