use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

const MAX_MEMORY_ITEMS: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationRecord {
    pub id: u32,
    pub timestamp_unix: u64,
    pub app_name: String,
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
        let mut q = VecDeque::new();
        let Ok(content) = fs::read_to_string(path) else {
            return q;
        };
        for line in content.lines() {
            if let Ok(rec) = serde_json::from_str::<NotificationRecord>(line) {
                if q.len() >= MAX_MEMORY_ITEMS {
                    q.pop_front();
                }
                q.push_back(rec);
            }
        }
        q
    }

    pub fn push(&mut self, rec: NotificationRecord) {
        if let Ok(line) = serde_json::to_string(&rec)
            && let Ok(mut f) = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.jsonl_path)
        {
            let _ = writeln!(f, "{line}");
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

    pub fn clear(&mut self) {
        self.items.clear();
        let _ = fs::write(&self.jsonl_path, "");
    }
}
