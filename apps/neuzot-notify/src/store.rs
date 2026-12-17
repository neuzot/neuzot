use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

const MAX_MEMORY_ITEMS: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationRecord {
    pub id: u32,
    pub timestamp_unix: u64,
    pub app_name: String,
    #[serde(default)]
    pub desktop_entry: String,
    pub summary: String,
    pub body: String,
    pub urgency: u8,
}

impl NotificationRecord {
    pub fn new(id: u32, app_name: String, summary: String, body: String, urgency: u8) -> Self {
        let timestamp_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        Self {
            id,
            timestamp_unix,
            app_name,
            desktop_entry: String::new(),
            summary,
            body,
            urgency,
        }
    }
}

pub struct HistoryStore {
    items: VecDeque<NotificationRecord>,
    jsonl_path: PathBuf,
}

impl HistoryStore {
    pub fn new() -> Self {
        let state_dir = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
            .unwrap_or_else(std::env::temp_dir)
            .join("neuzot");
        let _ = fs::create_dir_all(&state_dir);
        let jsonl_path = state_dir.join("notifications.jsonl");
        let items = Self::load_existing(&jsonl_path);
        Self { items, jsonl_path }
    }

    fn load_existing(path: &PathBuf) -> VecDeque<NotificationRecord> {
        let Ok(file) = fs::File::open(path) else {
            return VecDeque::new();
        };
        Self::read_history(BufReader::new(file))
    }

    fn read_history(reader: impl BufRead) -> VecDeque<NotificationRecord> {
        let mut q = VecDeque::new();
        for line in reader.split(b'\n').map_while(Result::ok) {
            if let Ok(rec) = serde_json::from_slice::<NotificationRecord>(&line) {
                if q.len() >= MAX_MEMORY_ITEMS {
                    q.pop_front();
                }
                q.push_back(rec);
            }
        }
        q
    }

    fn append(&self, rec: &NotificationRecord) -> std::io::Result<()> {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .read(true)
            .open(&self.jsonl_path)?;
        let mut line = Vec::new();
        // Separate an interrupted write from the next valid record.
        if file.metadata()?.len() > 0 {
            file.seek(SeekFrom::End(-1))?;
            let mut last = [0];
            file.read_exact(&mut last)?;
            if last[0] != b'\n' {
                line.push(b'\n');
            }
        }
        serde_json::to_writer(&mut line, rec)?;
        line.push(b'\n');
        file.write_all(&line)
    }

    pub fn push(&mut self, rec: NotificationRecord) {
        if let Err(e) = self.append(&rec) {
            eprintln!("[neuzot-notify] cannot append history: {e}");
        }
        if self.items.len() >= MAX_MEMORY_ITEMS {
            self.items.pop_front();
        }
        self.items.push_back(rec);
    }

    pub fn recent(&self, limit: usize) -> Vec<NotificationRecord> {
        let n = limit.min(self.items.len());
        self.items.iter().rev().take(n).cloned().collect()
    }

    pub fn clear(&mut self) -> std::io::Result<()> {
        fs::write(&self.jsonl_path, "")?;
        self.items.clear();
        Ok(())
    }
}

#[test]
fn history_preserves_desktop_entry_and_reads_legacy_records() {
    let mut bytes = br#"{"id":1,"timestamp_unix":1,"app_name":"Mail","summary":"","body":"","urgency":1}
"#.to_vec();
    let mut current = NotificationRecord::new(2, "Mail".into(), String::new(), String::new(), 1);
    current.desktop_entry = "org.example.Mail".into();
    serde_json::to_writer(&mut bytes, &current).unwrap();
    let records = HistoryStore::read_history(bytes.as_slice());
    assert_eq!(records.len(), 2);
    assert!(records[0].desktop_entry.is_empty());
    assert_eq!(records[1].desktop_entry, "org.example.Mail");
}

#[test]
fn history_keeps_original_and_replacement_in_arrival_order() {
    let mut bytes = Vec::new();
    for summary in ["original", "replacement"] {
        let item = NotificationRecord::new(7, "Mail".into(), summary.into(), String::new(), 1);
        serde_json::to_writer(&mut bytes, &item).unwrap();
        bytes.push(b'\n');
    }
    let records = HistoryStore::read_history(bytes.as_slice());
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].summary, "original");
    assert_eq!(records[1].summary, "replacement");
}

#[test]
fn history_skips_damaged_lines_and_keeps_newest_valid_entries() {
    let mut bytes = Vec::new();
    for id in 0..=MAX_MEMORY_ITEMS as u32 {
        let item = NotificationRecord::new(id, "app".into(), "한글".into(), String::new(), 1);
        serde_json::to_writer(&mut bytes, &item).unwrap();
        bytes.extend_from_slice(b"\n\xff\n");
    }
    let records = HistoryStore::read_history(bytes.as_slice());
    assert_eq!(records.len(), MAX_MEMORY_ITEMS);
    assert_eq!(records.front().unwrap().id, 1);
    assert_eq!(records.back().unwrap().id, MAX_MEMORY_ITEMS as u32);
}

#[test]
fn history_recovers_after_partial_write_and_keeps_items_on_failed_clear() {
    let dir = std::env::temp_dir().join(format!("neuzot-history-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("history");
    fs::write(&path, b"{").unwrap();
    let mut store = HistoryStore {
        items: VecDeque::new(),
        jsonl_path: path.clone(),
    };
    store.push(NotificationRecord::new(7, "app".into(), "test".into(), String::new(), 1));
    assert_eq!(HistoryStore::load_existing(&path)[0].id, 7);
    store.jsonl_path = dir.clone();
    assert!(store.clear().is_err());
    assert_eq!(store.recent(1)[0].id, 7);
    store.jsonl_path = path.clone();
    store.clear().unwrap();
    assert!(store.items.is_empty());
    assert_eq!(fs::metadata(&path).unwrap().len(), 0);
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}
