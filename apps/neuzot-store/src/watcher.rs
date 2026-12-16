//! Background No-Filesystem auto-indexer for `neuzot-store`.
//!
//! Periodically scans watched user directories (e.g. `~/Downloads`, `~/Documents`)
//! without external crates or unsafe code, auto-ingesting new/updated files into
//! SQLite + FTS5 and mirroring them into semantic Spaces (`Docs`, `Media`, `Dev`).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use tokio::sync::Mutex;

use crate::db::StoreDb;

#[derive(Debug, Clone)]
pub struct WatchRule {
    pub dir: PathBuf,
    pub primary_space: String,
    pub max_depth: usize,
}

impl WatchRule {
    pub fn default_user_rules() -> Vec<Self> {
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
            return Vec::new();
        };
        let mut rules = Vec::new();
        let downloads = home.join("Downloads");
        if downloads.is_dir() {
            rules.push(Self {
                dir: downloads,
                primary_space: "Inbox".to_string(),
                max_depth: 2,
            });
        }
        let documents = home.join("Documents");
        if documents.is_dir() {
            rules.push(Self {
                dir: documents,
                primary_space: "Docs".to_string(),
                max_depth: 3,
            });
        }
        rules
    }
}

pub fn should_ignore_entry(name: &str) -> bool {
    if name.is_empty()
        || name.starts_with('.')
        || name.ends_with('~')
        || name.ends_with(".tmp")
        || name.ends_with(".part")
        || name.ends_with(".crdownload")
        || name.ends_with(".swp")
    {
        return true;
    }
    matches!(
        name,
        "target" | "node_modules" | "__pycache__" | ".git" | ".obsidian"
    )
}

pub fn classify_file(path: &Path) -> (&'static str, Vec<String>, Option<&'static str>) {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let mut tags = Vec::new();
    if !ext.is_empty() {
        tags.push(ext.clone());
    }

    let (mime, extra_space) = match ext.as_str() {
        "md" | "markdown" => {
            tags.push("doc".into());
            ("text/markdown", Some("Docs"))
        }
        "txt" | "log" => {
            tags.push("doc".into());
            ("text/plain", Some("Docs"))
        }
        "pdf" => {
            tags.push("doc".into());
            ("application/pdf", Some("Docs"))
        }
        "png" | "jpg" | "jpeg" | "webp" | "svg" => {
            tags.push("image".into());
            if file_name.contains("screenshot") || file_name.contains("스크린샷") {
                tags.push("screenshot".into());
            }
            let m = match ext.as_str() {
                "png" => "image/png",
                "jpg" | "jpeg" => "image/jpeg",
                "webp" => "image/webp",
                _ => "image/svg+xml",
            };
            (m, Some("Media"))
        }
        "rs" | "toml" | "json" | "py" | "ts" | "js" | "sh" => {
            tags.push("code".into());
            let m = match ext.as_str() {
                "rs" => "text/x-rust",
                "toml" => "application/toml",
                "json" => "application/json",
                _ => "text/plain",
            };
            (m, Some("Dev"))
        }
        _ => ("application/octet-stream", None),
    };

    (mime, tags, extra_space)
}

pub struct AutoIndexer {
    rules: Vec<WatchRule>,
    seen: HashMap<PathBuf, SystemTime>,
}

impl AutoIndexer {
    pub fn new(rules: Vec<WatchRule>) -> Self {
        Self {
            rules,
            seen: HashMap::new(),
        }
    }

    /// Scans all watch rules once and upserts any new or modified files into `db`.
    /// Returns the number of newly indexed or updated objects.
    pub fn scan_once(&mut self, db: &StoreDb) -> usize {
        self.scan_with(&|| db)
    }

    fn scan_with<D: std::ops::Deref<Target = StoreDb>>(
        &mut self,
        acquire: &impl Fn() -> D,
    ) -> usize {
        let mut indexed = 0;
        let rules = self.rules.clone();
        for rule in &rules {
            self.walk(
                &rule.dir,
                &rule.primary_space,
                0,
                rule.max_depth,
                acquire,
                &mut indexed,
            );
        }
        indexed
    }

    fn walk<D: std::ops::Deref<Target = StoreDb>>(
        &mut self,
        dir: &Path,
        primary_space: &str,
        depth: usize,
        max_depth: usize,
        acquire: &impl Fn() -> D,
        indexed: &mut usize,
    ) {
        if depth > max_depth {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if should_ignore_entry(&name) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                self.walk(&path, primary_space, depth + 1, max_depth, acquire, indexed);
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            let abs = path.canonicalize().unwrap_or(path);
            if self.seen.get(&abs) == Some(&mtime) {
                continue;
            }

            let (mime, tags, extra_space) = classify_file(&abs);
            let db = acquire();
            if let Ok(obj) =
                db.upsert_object(&name, &abs.to_string_lossy(), mime, &tags, primary_space)
            {
                if let Some(extra) = extra_space
                    && extra != primary_space
                {
                    let _ = db.mirror_object(obj.id, extra);
                }
                self.seen.insert(abs, mtime);
                *indexed += 1;
            }
        }
    }
}

/// Spawns a low-overhead background polling thread that keeps `neuzot-store`
/// synchronized with user directories while `neuzot-store serve` is running.
pub fn spawn_background_indexer(
    db: Arc<Mutex<StoreDb>>,
    stop: Arc<AtomicBool>,
    interval: Duration,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut indexer = AutoIndexer::new(WatchRule::default_user_rules());
        while !stop.load(Ordering::Relaxed) {
            {
                if let Err(e) = StoreDb::observe_portal_saves(|| db.blocking_lock()) {
                    eprintln!("[neuzot-store] could not observe portal saves: {e}");
                }
                let count = indexer.scan_with(&|| db.blocking_lock());
                if count > 0 {
                    eprintln!("[neuzot-store] auto-indexed {count} object(s)");
                }
            }
            // Sleep in 250ms slices so SIGTERM shutdown is snappy
            let steps = (interval.as_millis() / 250).max(1);
            for _ in 0..steps {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_hidden_and_partial_download_files() {
        assert!(should_ignore_entry(".hidden"));
        assert!(should_ignore_entry("archive.tar.part"));
        assert!(should_ignore_entry("iso.crdownload"));
        assert!(should_ignore_entry("target"));
        assert!(!should_ignore_entry("notes.md"));
        assert!(!should_ignore_entry("Screenshot-2026.png"));
    }

    #[test]
    fn auto_indexer_ingests_classifies_and_deduplicates_across_scans() {
        let db = StoreDb::open_in_memory().unwrap();
        let tmp = std::env::temp_dir().join(format!("neuzot-indexer-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        fs::write(tmp.join("design_note.md"), "# Design").unwrap();
        fs::write(tmp.join("Screenshot-01.png"), b"png").unwrap();
        fs::write(tmp.join("unfinished.crdownload"), b"tmp").unwrap();
        fs::write(tmp.join(".DS_Store"), b"x").unwrap();

        let mut indexer = AutoIndexer::new(vec![WatchRule {
            dir: tmp.clone(),
            primary_space: "Inbox".into(),
            max_depth: 2,
        }]);

        let first = indexer.scan_once(&db);
        assert_eq!(first, 2, "only .md and .png should be indexed");

        // Second scan with no mtime changes should be a 0-work no-op
        assert_eq!(
            indexer
                .scan_with(&|| -> &StoreDb { panic!("unchanged files must not acquire the DB") }),
            0
        );

        let docs = db.list_objects(Some("Docs"), 10).unwrap();
        assert_eq!(docs.len(), 1);
        assert_eq!(docs[0].title, "design_note.md");
        assert!(docs[0].tags.contains(&"doc".to_string()));

        let media = db.list_objects(Some("Media"), 10).unwrap();
        assert_eq!(media.len(), 1);
        assert_eq!(media[0].title, "Screenshot-01.png");
        assert!(media[0].tags.contains(&"screenshot".to_string()));

        let _ = fs::remove_dir_all(&tmp);
    }
}
