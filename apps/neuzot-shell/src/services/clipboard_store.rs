//! Persistent Raycast-style Clipboard History & Snippet store for `neuzot-shell`.
//!
//! Captures Wayland clipboard updates in a background thread via `wl-paste --watch`
//! and persists entries + snippets as JSON under `~/.local/share/rice-shell/`.

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::paths;

const MAX_HISTORY_ENTRIES: usize = 100;
const MAX_ENTRY_BYTES: usize = 64 * 1024;
const WATCH_DELIM: &str = "__NEUZOT_CLIP_BOUNDARY_9F3A__";

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipEntry {
    pub id: u64,
    pub content: String,
    pub preview: String,
    pub pinned: bool,
    pub copied_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetEntry {
    pub keyword: String,
    pub name: String,
    pub content: String,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct ClipboardStoreData {
    pub next_id: u64,
    pub entries: Vec<ClipEntry>,
    pub snippets: Vec<SnippetEntry>,
}

impl ClipboardStoreData {
    pub fn with_default_snippets() -> Self {
        Self {
            next_id: 1,
            entries: Vec::new(),
            snippets: vec![
                SnippetEntry {
                    keyword: ";status".into(),
                    name: "Neuzot 0S Status".into(),
                    content: "neuzot-ctl status".into(),
                },
                SnippetEntry {
                    keyword: ";bash".into(),
                    name: "Strict Bash Header".into(),
                    content: "#!/usr/bin/env bash\nset -euo pipefail\n".into(),
                },
                SnippetEntry {
                    keyword: ";doctor".into(),
                    name: "Store Integrity Repair".into(),
                    content: "neuzot-store doctor --repair".into(),
                },
            ],
        }
    }

    pub fn push_clip(&mut self, raw: &str) -> bool {
        let trimmed = raw.trim();
        if trimmed.is_empty() || raw.len() > MAX_ENTRY_BYTES {
            return false;
        }
        // Deduplicate: if already present, refresh timestamp and move to top
        if let Some(pos) = self.entries.iter().position(|e| e.content == raw) {
            let mut existing = self.entries.remove(pos);
            existing.copied_at = now_unix();
            self.entries.insert(0, existing);
            self.sort_pinned_first();
            return true;
        }

        let id = self.next_id.max(1);
        self.next_id = id + 1;
        let preview = make_preview(trimmed);
        self.entries.insert(
            0,
            ClipEntry {
                id,
                content: raw.to_string(),
                preview,
                pinned: false,
                copied_at: now_unix(),
            },
        );
        self.sort_pinned_first();
        self.enforce_limit();
        true
    }

    pub fn toggle_pin(&mut self, id: u64) -> bool {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.pinned = !entry.pinned;
            let pinned = entry.pinned;
            self.sort_pinned_first();
            return pinned;
        }
        false
    }

    #[allow(dead_code)]
    pub fn clear_unpinned(&mut self) {
        self.entries.retain(|e| e.pinned);
    }

    fn sort_pinned_first(&mut self) {
        self.entries.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.copied_at.cmp(&a.copied_at))
                .then_with(|| b.id.cmp(&a.id))
        });
    }

    fn enforce_limit(&mut self) {
        if self.entries.len() <= MAX_HISTORY_ENTRIES {
            return;
        }
        // Keep all pinned entries plus newest unpinned up to MAX_HISTORY_ENTRIES
        let mut kept = Vec::with_capacity(MAX_HISTORY_ENTRIES);
        for e in self.entries.drain(..) {
            if e.pinned || kept.len() < MAX_HISTORY_ENTRIES {
                kept.push(e);
            }
        }
        self.entries = kept;
    }
}

fn make_preview(s: &str) -> String {
    let single_line: String = s
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ↵ ");
    let mut out = String::new();
    for (idx, ch) in single_line.chars().enumerate() {
        if idx >= 80 {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn store_path() -> PathBuf {
    paths::rice_data_file("clipboard_history.json")
}

pub fn load_store() -> ClipboardStoreData {
    let p = store_path();
    let Ok(raw) = fs::read_to_string(&p) else {
        return ClipboardStoreData::with_default_snippets();
    };
    let mut data: ClipboardStoreData =
        serde_json::from_str(&raw).unwrap_or_else(|_| ClipboardStoreData::with_default_snippets());
    if data.snippets.is_empty() {
        data.snippets = ClipboardStoreData::with_default_snippets().snippets;
    }
    data
}

pub fn save_store(data: &ClipboardStoreData) {
    let p = store_path();
    if let Some(parent) = p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(data) {
        let tmp = p.with_extension("json.tmp");
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(tmp, p);
        }
    }
}

/// Shared handle to the live clipboard history + snippets store.
#[derive(Clone)]
pub struct ClipboardHistoryHandle {
    inner: Arc<Mutex<ClipboardStoreData>>,
}

impl ClipboardHistoryHandle {
    pub fn start_watching() -> Self {
        let data = load_store();
        let inner = Arc::new(Mutex::new(data));
        let bg = Arc::clone(&inner);
        thread::Builder::new()
            .name("neuzot-clip-watch".into())
            .spawn(move || watch_loop(bg))
            .ok();
        Self { inner }
    }

    pub fn snapshot(&self) -> (Vec<ClipEntry>, Vec<SnippetEntry>) {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        (guard.entries.clone(), guard.snippets.clone())
    }

    pub fn record_copy(&self, text: &str) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.push_clip(text) {
            save_store(&guard);
        }
    }

    #[allow(dead_code)]
    pub fn toggle_pin(&self, id: u64) -> bool {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let pinned = guard.toggle_pin(id);
        save_store(&guard);
        pinned
    }
}

fn watch_loop(store: Arc<Mutex<ClipboardStoreData>>) {
    let script = format!("wl-paste --no-newline 2>/dev/null; printf '\\n{WATCH_DELIM}\\n'");
    loop {
        let Ok(mut child) = Command::new("wl-paste")
            .args(["--type", "text", "--watch", "sh", "-c", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            thread::sleep(std::time::Duration::from_secs(5));
            continue;
        };

        if let Some(stdout) = child.stdout.take() {
            let reader = BufReader::new(stdout);
            let mut acc = String::new();
            for line in reader.lines().map_while(Result::ok) {
                if line == WATCH_DELIM {
                    let clip = acc.trim_end_matches('\n').to_string();
                    acc.clear();
                    if !clip.trim().is_empty() {
                        let mut guard = store.lock().unwrap_or_else(|e| e.into_inner());
                        if guard.push_clip(&clip) {
                            save_store(&guard);
                        }
                    }
                } else {
                    if !acc.is_empty() {
                        acc.push('\n');
                    }
                    acc.push_str(&line);
                }
            }
        }
        let _ = child.wait();
        thread::sleep(std::time::Duration::from_secs(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedup_pin_and_clear_unpinned_behave_deterministically() {
        let mut store = ClipboardStoreData::with_default_snippets();
        assert!(store.push_clip("cargo test --workspace"));
        assert!(store.push_clip("neuzot-ctl status"));
        assert_eq!(store.entries.len(), 2);

        // Re-copying an existing item deduplicates instead of growing
        assert!(store.push_clip("cargo test --workspace"));
        assert_eq!(store.entries.len(), 2);

        // Pinning keeps entry across clear_unpinned
        let pinned_id = store.entries[0].id;
        assert!(store.toggle_pin(pinned_id));
        store.clear_unpinned();
        assert_eq!(store.entries.len(), 1);
        assert!(store.entries[0].pinned);
    }

    #[test]
    fn preview_flattens_multiline_and_truncates() {
        let p = make_preview("line one\n  line two  \nline three");
        assert_eq!(p, "line one ↵ line two ↵ line three");
    }
}
