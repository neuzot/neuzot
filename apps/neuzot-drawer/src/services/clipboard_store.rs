//! Persistent Raycast-style Clipboard History & Snippet store for `neuzot-shell`.
//!
//! Captures Wayland clipboard updates in a background thread via `wl-paste --watch`
//! and persists entries + snippets as JSON under `~/.local/share/rice-shell/`.

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::paths;

const MAX_HISTORY_ENTRIES: usize = 100;
const MAX_ENTRY_BYTES: usize = 64 * 1024;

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

    #[cfg(test)]
    fn toggle_pin(&mut self, id: u64) -> bool {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.pinned = !entry.pinned;
            let pinned = entry.pinned;
            self.sort_pinned_first();
            return pinned;
        }
        false
    }

    #[cfg(test)]
    fn clear_unpinned(&mut self) {
        self.entries.retain(|e| e.pinned);
    }

    fn sort_pinned_first(&mut self) {
        // Stable sorting keeps the most recent copy first within the same second.
        self.entries.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.copied_at.cmp(&a.copied_at))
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
        let history = Self {
            inner: Arc::new(Mutex::new(load_store())),
        };
        let bg = history.clone();
        thread::Builder::new()
            .name("neuzot-clip-watch".into())
            .spawn(move || watch_loop(bg))
            .ok();
        history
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
}

// wl-paste runs one command per copy. Reserve NUL for framing and keep one
// extra byte so oversized copies are rejected instead of silently truncated.
// Map embedded NUL to invalid UTF-8 to reject the entire non-text record.
fn watch_script() -> String {
    format!(
        r#"case "$CLIPBOARD_STATE" in sensitive|nil|clear) exit 0;; esac
head -c {} | LC_ALL=C tr '\000' '\377'
printf '\000'"#,
        MAX_ENTRY_BYTES + 1
    )
}

fn read_copies(mut reader: impl BufRead, mut record: impl FnMut(&str)) {
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        if reader.read_until(0, &mut bytes).is_err() || bytes.pop() != Some(0) {
            break;
        }
        if bytes.len() <= MAX_ENTRY_BYTES
            && let Ok(text) = std::str::from_utf8(&bytes)
        {
            record(text);
        }
    }
}

// The session service lets user-launched apps outlive the drawer. Its private
// clipboard watcher, however, must not survive a restart until the next copy.
fn watch_child(cmd: &mut Command) -> std::io::Result<std::process::Child> {
    let parent = std::process::id() as libc::pid_t;
    // SAFETY: after fork this closure only uses syscall wrappers and errno.
    // Checking the parent after prctl covers death between fork and prctl.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM, 0, 0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(std::io::Error::from_raw_os_error(libc::ECHILD));
            }
            Ok(())
        });
    }
    cmd.spawn()
}

fn watch_loop(history: ClipboardHistoryHandle) {
    let script = watch_script();
    loop {
        let Ok(mut child) = watch_child(Command::new("wl-paste")
            .args(["--type", "text", "--watch", "sh", "-c", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()))
        else {
            thread::sleep(std::time::Duration::from_secs(5));
            continue;
        };

        if let Some(stdout) = child.stdout.take() {
            read_copies(BufReader::new(stdout), |text| history.record_copy(text));
        }
        let _ = child.wait();
        thread::sleep(std::time::Duration::from_secs(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watcher_stops_when_its_owner_thread_exits() {
        use std::os::unix::process::ExitStatusExt;
        // On Linux the death signal is tied to the thread that called fork.
        let mut child = thread::spawn(|| watch_child(Command::new("sleep").arg("10")).unwrap())
            .join().unwrap();
        for _ in 0..100 {
            if let Some(status) = child.try_wait().unwrap() {
                assert_eq!(status.signal(), Some(libc::SIGTERM));
                return;
            }
            thread::sleep(std::time::Duration::from_millis(10));
        }
        let _ = child.kill();
        let _ = child.wait();
        panic!("watcher survived its owner");
    }

    #[test]
    fn dedup_pin_and_clear_unpinned_behave_deterministically() {
        let mut store = ClipboardStoreData::with_default_snippets();
        assert!(store.push_clip("cargo test --workspace"));
        assert!(store.push_clip("neuzot-ctl status"));
        assert_eq!(store.entries.len(), 2);

        // Re-copying an existing item deduplicates instead of growing
        assert!(store.push_clip("cargo test --workspace"));
        assert_eq!(store.entries.len(), 2);
        assert_eq!(store.entries[0].content, "cargo test --workspace");

        // Pinning keeps entry across clear_unpinned
        let pinned_id = store.entries[0].id;
        assert!(store.toggle_pin(pinned_id));
        store.clear_unpinned();
        assert_eq!(store.entries.len(), 1);
        assert!(store.entries[0].pinned);
    }

    #[test]
    fn watcher_ignores_sensitive_data_and_preserves_whitespace() {
        use std::io::Write;
        for (state, expected) in [("data", "\n한글\r\n\0"), ("sensitive", ""), ("nil", "")] {
            let mut child = Command::new("sh")
                .args(["-c", &watch_script()])
                .env("CLIPBOARD_STATE", state)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            if state == "data" {
                child
                    .stdin
                    .take()
                    .unwrap()
                    .write_all("\n한글\r\n".as_bytes())
                    .unwrap();
            }
            let output = child.wait_with_output().unwrap();
            assert!(output.status.success());
            assert_eq!(output.stdout, expected.as_bytes());
        }
    }

    #[test]
    fn copy_frames_preserve_lines_and_recover_after_invalid_data() {
        let original = "\n한글\r\n__NEUZOT_CLIP_BOUNDARY_9F3A__\n\n";
        let mut stream = vec![b'x'; MAX_ENTRY_BYTES + 1];
        stream.extend_from_slice(b"\0\xff\0");
        stream.extend_from_slice(original.as_bytes());
        stream.extend_from_slice(b"\0next\0incomplete");
        let mut copies = Vec::new();
        read_copies(stream.as_slice(), |s| copies.push(s.to_owned()));
        assert_eq!(copies, [original, "next"]);
    }

    #[test]
    fn preview_flattens_multiline_and_truncates() {
        let p = make_preview("line one\n  line two  \nline three");
        assert_eq!(p, "line one ↵ line two ↵ line three");
    }
}
