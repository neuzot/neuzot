use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};

use crate::model::{ClipEntry, Flow, SnippetEntry, Space, StoreObject};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreStats {
    pub space_count: usize,
    pub object_count: usize,
    pub mirror_link_count: usize,
    pub tag_count: usize,
    pub missing_backing_count: usize,
    pub active_space: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorReport {
    pub total_objects: usize,
    pub missing_paths: Vec<(i64, String)>,
    pub fts_desynced: bool,
    pub repaired_fts: bool,
    pub removed_missing: usize,
}

pub struct StoreDb {
    conn: Connection,
}

const PORTAL_RETENTION_SECS: i64 = 60 * 60;

/// Probe before acquiring the shared DB. Existing files (including symlinks)
/// and errors other than ENOENT do not qualify as new save destinations.
pub struct MissingDestination(String);

impl MissingDestination {
    pub fn probe(backing: String) -> Option<Self> {
        let path = Path::new(&backing);
        if !path.is_absolute() || path.file_name().is_none() {
            return None;
        }
        match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Self(backing)),
            _ => None,
        }
    }
}

fn parent_identity(path: &Path) -> Option<(i64, i64)> {
    use std::os::unix::fs::MetadataExt;
    let parent = path.parent()?.metadata().ok()?;
    Some((parent.dev() as i64, parent.ino() as i64))
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn default_db_path() -> PathBuf {
    let state_dir = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_else(std::env::temp_dir)
        .join("neuzot");
    let _ = fs::create_dir_all(&state_dir);
    state_dir.join("store.db")
}

fn guess_mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("md" | "markdown") => "text/markdown",
        Some("txt" | "log") => "text/plain",
        Some("rs") => "text/x-rust",
        Some("toml") => "application/toml",
        Some("json") => "application/json",
        Some("pdf") => "application/pdf",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("svg") => "image/svg+xml",
        Some("mp4" | "mkv" | "webm") => "video/mp4",
        Some("mp3" | "flac" | "ogg") => "audio/mpeg",
        _ => "application/octet-stream",
    }
}

impl StoreDb {
    pub fn open_default() -> Result<Self, String> {
        let path = default_db_path();
        let conn = Connection::open(&path)
            .map_err(|e| format!("failed to open {}: {e}", path.display()))?;
        let db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory().map_err(|e| e.to_string())?;
        let db = Self { conn };
        db.init_schema()?;
        Ok(db)
    }

    fn init_schema(&self) -> Result<(), String> {
        self.conn
            .execute_batch(
                "PRAGMA foreign_keys = ON;
                 PRAGMA journal_mode = WAL;
                 PRAGMA synchronous = NORMAL;
                 CREATE TABLE IF NOT EXISTS meta (
                     key TEXT PRIMARY KEY,
                     value TEXT NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS spaces (
                     id INTEGER PRIMARY KEY,
                     name TEXT UNIQUE NOT NULL,
                     intent TEXT NOT NULL DEFAULT '',
                     created_at INTEGER NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS flows (
                     id INTEGER PRIMARY KEY,
                     space_id INTEGER NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
                     name TEXT NOT NULL,
                     position INTEGER NOT NULL DEFAULT 0
                 );
                 CREATE TABLE IF NOT EXISTS objects (
                     id INTEGER PRIMARY KEY,
                     title TEXT NOT NULL,
                     backing_path TEXT UNIQUE NOT NULL,
                     mime_type TEXT NOT NULL DEFAULT 'application/octet-stream',
                     created_at INTEGER NOT NULL,
                     updated_at INTEGER NOT NULL,
                     last_used_at INTEGER NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS pending_portal_saves (
                     backing_path TEXT PRIMARY KEY,
                     space_name TEXT NOT NULL REFERENCES spaces(name) ON DELETE CASCADE,
                     queued_at INTEGER NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS space_objects (
                     space_id INTEGER NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
                     object_id INTEGER NOT NULL REFERENCES objects(id) ON DELETE CASCADE,
                     flow_id INTEGER REFERENCES flows(id) ON DELETE SET NULL,
                     pinned INTEGER NOT NULL DEFAULT 0,
                     PRIMARY KEY (space_id, object_id)
                 );
                CREATE TABLE IF NOT EXISTS object_tags (
                object_id INTEGER NOT NULL REFERENCES objects(id) ON DELETE CASCADE,
                tag TEXT NOT NULL,
                PRIMARY KEY (object_id, tag)
                );
                CREATE TABLE IF NOT EXISTS object_parents (
                    object_id INTEGER PRIMARY KEY REFERENCES objects(id) ON DELETE CASCADE,
                    device INTEGER NOT NULL, inode INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS clip_entries (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                content TEXT NOT NULL,
                preview TEXT NOT NULL DEFAULT '',
                pinned INTEGER NOT NULL DEFAULT 0,
                copied_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS snippets (
                keyword TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL DEFAULT '',
                content TEXT NOT NULL DEFAULT ''
                );
                CREATE VIRTUAL TABLE IF NOT EXISTS objects_fts USING fts5(
                     title, backing_path, tags
                 );",
            )
            .map_err(|e| format!("schema init failed: {e}"))?;

        self.ensure_space("Inbox", "Default landing space for uncategorized objects")?;
        self.conn
            .execute(
                "INSERT OR IGNORE INTO meta (key, value) VALUES ('active_space', 'Inbox')",
                [],
            )
            .map_err(|e| e.to_string())?;
        // Idempotent schema migration for Mercury OS Flows metadata
        let _ = self.conn.execute(
            "ALTER TABLE flows ADD COLUMN description TEXT NOT NULL DEFAULT ''",
            [],
        );
        let _ = self.conn.execute(
            "ALTER TABLE flows ADD COLUMN commands_json TEXT NOT NULL DEFAULT '[]'",
            [],
        );
        Ok(())
    }

    pub fn get_active_space(&self) -> Result<String, String> {
        self.conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'active_space'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())
            .map(|v| v.unwrap_or_else(|| "Inbox".to_string()))
    }

    pub fn set_active_space(&self, name: &str) -> Result<String, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("space name cannot be empty".to_string());
        }
        self.ensure_space(trimmed, "")?;
        self.conn
            .execute(
                "INSERT INTO meta (key, value) VALUES ('active_space', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![trimmed],
            )
            .map_err(|e| e.to_string())?;
        Ok(trimmed.to_string())
    }

    /// Remove objects whose `backing_path` no longer exists on disk (phantom object GC).
    pub fn gc_missing_objects(&self) -> Result<usize, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, backing_path FROM objects")
            .map_err(|e| e.to_string())?;
        let all: Vec<(i64, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;

        let mut removed = 0usize;
        for (id, path) in all {
            let p = Path::new(&path);
            let Some((dev, ino)) = parent_identity(p) else {
                continue;
            };
            match p.symlink_metadata() {
                Ok(_) => {
                    // Learn the original parent for pre-migration rows only while the file exists.
                    self.conn
                        .execute(
                            "INSERT OR IGNORE INTO object_parents VALUES (?1,?2,?3)",
                            params![id, dev, ino],
                        )
                        .map_err(|e| e.to_string())?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    let tx = self
                        .conn
                        .unchecked_transaction()
                        .map_err(|e| e.to_string())?;
                    let same_parent:bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM object_parents WHERE object_id=?1 AND device=?2 AND inode=?3)",params![id,dev,ino],|r|r.get(0)).map_err(|e|e.to_string())?;
                    if !same_parent {
                        continue;
                    }
                    tx.execute("DELETE FROM objects WHERE id = ?1", params![id])
                        .map_err(|e| e.to_string())?;
                    tx.execute("DELETE FROM objects_fts WHERE rowid = ?1", params![id])
                        .map_err(|e| e.to_string())?;
                    tx.commit().map_err(|e| e.to_string())?;
                    removed += 1;
                }
                Err(_) => continue,
            }
        }
        Ok(removed)
    }

    pub fn export_snapshot_json(&self) -> Result<String, String> {
        let spaces = self.list_spaces()?;
        let objects = self.list_objects(None, 100_000)?;
        let active_space = self.get_active_space()?;
        let payload = serde_json::json!({
            "version": 1,
            "exported_at": now_unix(),
            "active_space": active_space,
            "spaces": spaces,
            "objects": objects,
        });
        serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())
    }

    fn ensure_space(&self, name: &str, intent: &str) -> Result<i64, String> {
        let now = now_unix();
        self.conn
            .execute(
                "INSERT OR IGNORE INTO spaces (name, intent, created_at) VALUES (?1, ?2, ?3)",
                params![name, intent, now],
            )
            .map_err(|e| e.to_string())?;
        self.conn
            .query_row(
                "SELECT id FROM spaces WHERE name = ?1",
                params![name],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }

    pub fn create_space(&self, name: &str, intent: &str) -> Result<Space, String> {
        let now = now_unix();
        self.conn
            .execute(
                "INSERT INTO spaces (name, intent, created_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(name) DO UPDATE SET intent = excluded.intent",
                params![name, intent, now],
            )
            .map_err(|e| e.to_string())?;
        self.conn
            .query_row(
                "SELECT id, name, intent, created_at FROM spaces WHERE name = ?1",
                params![name],
                |r| {
                    Ok(Space {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        intent: r.get(2)?,
                        created_at: r.get(3)?,
                    })
                },
            )
            .map_err(|e| e.to_string())
    }

    pub fn list_spaces(&self) -> Result<Vec<Space>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, intent, created_at FROM spaces ORDER BY id ASC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(Space {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    intent: r.get(2)?,
                    created_at: r.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    /// A SaveFile reply chooses a destination, not a completed write. Only
    /// remember a missing absolute path; do not link an overwrite target whose
    /// contents cannot be attributed to this request. Ordinary registrations
    /// still use upsert_object directly.
    pub fn queue_portal_save(&self, dest: MissingDestination, space: &str) -> Result<(), String> {
        // Refresh rowid even on same-second requeues to invalidate older probes.
        self.conn
            .execute(
                "INSERT INTO pending_portal_saves (backing_path, space_name, queued_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(backing_path) DO UPDATE SET
                     rowid=excluded.rowid, space_name=excluded.space_name, queued_at=excluded.queued_at",
                params![dest.0, space, now_unix()],
            )
            .map_err(|e| e.to_string())?;
        self.conn
            .execute(
                "DELETE FROM pending_portal_saves WHERE backing_path IN (
                     SELECT backing_path FROM pending_portal_saves
                     ORDER BY queued_at DESC, rowid DESC LIMIT -1 OFFSET 128
                 )",
                [],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn pending_portal_saves(&self) -> Result<Vec<(i64, String, String)>, String> {
        self.conn
            .execute(
                "DELETE FROM pending_portal_saves WHERE queued_at < ?1",
                params![now_unix().saturating_sub(PORTAL_RETENTION_SECS)],
            )
            .map_err(|e| e.to_string())?;
        let mut stmt = self
            .conn
            .prepare("SELECT rowid, backing_path, space_name FROM pending_portal_saves")
            .map_err(|e| e.to_string())?;
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    /// Snapshot pending rows, then release the DB before probing any mount.
    /// A regular file is not proof of a completed write or of its author.
    pub fn observe_portal_saves<D: std::ops::Deref<Target = Self>>(
        acquire: impl Fn() -> D,
    ) -> Result<(), String> {
        let rows = acquire().pending_portal_saves()?;
        for (generation, backing, space) in rows {
            let path = Path::new(&backing);
            let Some(title) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
                continue;
            }
            let tags = path
                .extension()
                .and_then(|ext| ext.to_str())
                .map(|ext| vec![ext.to_ascii_lowercase()])
                .unwrap_or_default();
            let parent = parent_identity(path);
            let db = acquire();
            let tx = db.conn.unchecked_transaction().map_err(|e| e.to_string())?;
            // Requeue, eviction or expiry during the probe invalidates this
            // observation. A later write failure rolls the claim back too.
            let claimed = tx
                .execute(
                    "DELETE FROM pending_portal_saves
                 WHERE rowid = ?1 AND backing_path = ?2 AND space_name = ?3 AND queued_at >= ?4",
                    params![
                        generation,
                        backing,
                        space,
                        now_unix().saturating_sub(PORTAL_RETENTION_SECS)
                    ],
                )
                .map_err(|e| e.to_string())?;
            if claimed == 0 {
                continue;
            }
            let known_id: Option<i64> = tx
                .query_row(
                    "SELECT id FROM objects WHERE backing_path = ?1",
                    params![backing],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            if let Some(id) = known_id {
                db.mirror_object(id, &space)?;
            } else {
                db.upsert_with_parent(
                    title,
                    &backing,
                    "application/octet-stream",
                    &tags,
                    &space,
                    parent,
                )?;
            }
            tx.commit().map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn upsert_object(
        &self,
        title: &str,
        backing_path: &str,
        mime_type: &str,
        tags: &[String],
        space_name: &str,
    ) -> Result<StoreObject, String> {
        self.upsert_with_parent(
            title,
            backing_path,
            mime_type,
            tags,
            space_name,
            parent_identity(Path::new(backing_path)),
        )
    }

    fn upsert_with_parent(
        &self,
        title: &str,
        backing_path: &str,
        mime_type: &str,
        tags: &[String],
        space_name: &str,
        parent: Option<(i64, i64)>,
    ) -> Result<StoreObject, String> {
        let now = now_unix();
        let active;
        let space = if space_name.trim().is_empty() {
            active = self.get_active_space()?;
            active.as_str()
        } else {
            space_name.trim()
        };
        let space_id = self.ensure_space(space, "")?;

        let existing_id: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM objects WHERE backing_path = ?1",
                params![backing_path],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;

        let obj_id = if let Some(id) = existing_id {
            self.conn
                .execute(
                    "UPDATE objects SET title = ?1, mime_type = ?2, updated_at = ?3 WHERE id = ?4",
                    params![title, mime_type, now, id],
                )
                .map_err(|e| e.to_string())?;
            id
        } else {
            self.conn
                .execute(
                    "INSERT INTO objects (title, backing_path, mime_type, created_at, updated_at, last_used_at)
                     VALUES (?1, ?2, ?3, ?4, ?4, ?4)",
                    params![title, backing_path, mime_type, now],
                )
                .map_err(|e| e.to_string())?;
            self.conn.last_insert_rowid()
        };

        self.conn
            .execute(
                "INSERT OR IGNORE INTO space_objects (space_id, object_id) VALUES (?1, ?2)",
                params![space_id, obj_id],
            )
            .map_err(|e| e.to_string())?;

        for tag in tags {
            let t = tag.trim();
            if !t.is_empty() {
                self.conn
                    .execute(
                        "INSERT OR IGNORE INTO object_tags (object_id, tag) VALUES (?1, ?2)",
                        params![obj_id, t],
                    )
                    .map_err(|e| e.to_string())?;
            }
        }

        if let Some((dev, ino)) = parent {
            self.conn
                .execute(
                    "INSERT OR REPLACE INTO object_parents VALUES (?1,?2,?3)",
                    params![obj_id, dev, ino],
                )
                .map_err(|e| e.to_string())?;
        }
        self.sync_fts(obj_id)?;
        self.get_object(obj_id)
    }

    pub fn mirror_object(&self, object_id: i64, space_name: &str) -> Result<(), String> {
        let space_id = self.ensure_space(space_name.trim(), "")?;
        self.conn
            .execute(
                "INSERT OR IGNORE INTO space_objects (space_id, object_id) VALUES (?1, ?2)",
                params![space_id, object_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn touch_object(&self, object_id: i64) -> Result<(), String> {
        self.touch_object_at(object_id, now_unix())
    }

    fn touch_object_at(&self, object_id: i64, ts: i64) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE objects SET last_used_at = ?1 WHERE id = ?2",
                params![ts, object_id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn sync_fts(&self, object_id: i64) -> Result<(), String> {
        let obj = self.get_object(object_id)?;
        let tags_joined = obj.tags.join(" ");
        self.conn
            .execute(
                "DELETE FROM objects_fts WHERE rowid = ?1",
                params![object_id],
            )
            .map_err(|e| e.to_string())?;
        self.conn
            .execute(
                "INSERT INTO objects_fts (rowid, title, backing_path, tags) VALUES (?1, ?2, ?3, ?4)",
                params![object_id, obj.title, obj.backing_path, tags_joined],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn get_object(&self, object_id: i64) -> Result<StoreObject, String> {
        let (title, backing_path, mime_type, last_used_at): (String, String, String, i64) = self
            .conn
            .query_row(
                "SELECT title, backing_path, mime_type, last_used_at FROM objects WHERE id = ?1",
                params![object_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .map_err(|e| e.to_string())?;

        let mut tag_stmt = self
            .conn
            .prepare("SELECT tag FROM object_tags WHERE object_id = ?1 ORDER BY tag ASC")
            .map_err(|e| e.to_string())?;
        let tags: Vec<String> = tag_stmt
            .query_map(params![object_id], |r| r.get(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;

        let mut sp_stmt = self
            .conn
            .prepare(
                "SELECT s.name FROM spaces s
                 JOIN space_objects so ON so.space_id = s.id
                 WHERE so.object_id = ?1
                 ORDER BY s.name ASC",
            )
            .map_err(|e| e.to_string())?;
        let spaces: Vec<String> = sp_stmt
            .query_map(params![object_id], |r| r.get(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;

        Ok(StoreObject {
            id: object_id,
            title,
            backing_path,
            mime_type,
            tags,
            spaces,
            last_used_at,
        })
    }

    pub fn list_objects(
        &self,
        space_filter: Option<&str>,
        limit: usize,
    ) -> Result<Vec<StoreObject>, String> {
        let ids: Vec<i64> = if let Some(space) = space_filter.filter(|s| !s.trim().is_empty()) {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT o.id FROM objects o
                     JOIN space_objects so ON so.object_id = o.id
                     JOIN spaces s ON s.id = so.space_id
                     WHERE s.name = ?1
                     ORDER BY o.last_used_at DESC, o.id DESC
                     LIMIT ?2",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![space.trim(), limit as i64], |r| r.get(0))
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        } else {
            let mut stmt = self
                .conn
                .prepare("SELECT id FROM objects ORDER BY last_used_at DESC, id DESC LIMIT ?1")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![limit as i64], |r| r.get(0))
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };

        ids.into_iter().map(|id| self.get_object(id)).collect()
    }

    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<StoreObject>, String> {
        let q = query.trim();
        if q.is_empty() {
            return self.list_objects(None, limit);
        }

        let mut seen = BTreeSet::new();
        let mut ordered_ids = Vec::new();

        // 1) FTS5 prefix match (best-effort; syntax errors fall through cleanly)
        let fts_query = q
            .split_whitespace()
            .map(|tok| format!("\"{}\"*", tok.replace('"', "")))
            .collect::<Vec<_>>()
            .join(" ");
        if let Ok(mut stmt) = self
            .conn
            .prepare("SELECT rowid FROM objects_fts WHERE objects_fts MATCH ?1 LIMIT ?2")
            && let Ok(rows) =
                stmt.query_map(params![fts_query, limit as i64], |r| r.get::<_, i64>(0))
        {
            for id in rows.flatten() {
                if seen.insert(id) {
                    ordered_ids.push(id);
                }
            }
        }

        // 2) Substring LIKE fallback (handles Korean & partial filenames reliably)
        let like_pat = format!("%{q}%");
        let mut like_stmt = self
            .conn
            .prepare(
                "SELECT DISTINCT o.id FROM objects o
                 LEFT JOIN object_tags t ON t.object_id = o.id
                 WHERE o.title LIKE ?1 OR o.backing_path LIKE ?1 OR t.tag LIKE ?1
                 ORDER BY o.last_used_at DESC, o.id DESC
                 LIMIT ?2",
            )
            .map_err(|e| e.to_string())?;
        let like_rows = like_stmt
            .query_map(params![like_pat, limit as i64], |r| r.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;
        for id in like_rows.flatten() {
            if seen.insert(id) {
                ordered_ids.push(id);
            }
        }

        ordered_ids.truncate(limit);
        ordered_ids
            .into_iter()
            .map(|id| self.get_object(id))
            .collect()
    }

    pub fn ingest_dir(
        &self,
        dir: &Path,
        space_name: &str,
        max_depth: usize,
    ) -> Result<usize, String> {
        let mut count = 0usize;
        self.ingest_walk(dir, space_name, 0, max_depth, &mut count)?;
        Ok(count)
    }

    fn ingest_walk(
        &self,
        dir: &Path,
        space_name: &str,
        depth: usize,
        max_depth: usize,
        count: &mut usize,
    ) -> Result<(), String> {
        if depth > max_depth {
            return Ok(());
        }
        let entries =
            fs::read_dir(dir).map_err(|e| format!("failed to read {}: {e}", dir.display()))?;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || matches!(name.as_str(), "target" | "node_modules") {
                continue;
            }
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                let _ = self.ingest_walk(&path, space_name, depth + 1, max_depth, count);
            } else if ft.is_file() {
                let abs = path.canonicalize().unwrap_or(path);
                let mime = guess_mime(&abs);
                let ext_tag = abs
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| vec![s.to_ascii_lowercase()])
                    .unwrap_or_default();
                self.upsert_object(&name, &abs.to_string_lossy(), mime, &ext_tag, space_name)?;
                *count += 1;
            }
        }
        Ok(())
    }

    pub fn stats(&self) -> Result<StoreStats, String> {
        let count_query = |sql: &str| -> Result<usize, String> {
            self.conn
                .query_row(sql, [], |r| r.get::<_, i64>(0))
                .map(|v| v.max(0) as usize)
                .map_err(|e| e.to_string())
        };
        let space_count = count_query("SELECT COUNT(*) FROM spaces")?;
        let object_count = count_query("SELECT COUNT(*) FROM objects")?;
        let mirror_link_count = count_query("SELECT COUNT(*) FROM space_objects")?;
        let tag_count = count_query("SELECT COUNT(*) FROM object_tags")?;
        let active_space = self.get_active_space()?;

        let mut stmt = self
            .conn
            .prepare("SELECT backing_path FROM objects")
            .map_err(|e| e.to_string())?;
        let paths = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let missing_backing_count = paths.iter().filter(|p| !Path::new(p).exists()).count();

        Ok(StoreStats {
            space_count,
            object_count,
            mirror_link_count,
            tag_count,
            missing_backing_count,
            active_space,
        })
    }

    /// Inspects store integrity (missing backing files & FTS5 index drift).
    /// When `repair` is true, prunes phantom objects and rebuilds `objects_fts`.
    pub fn doctor(&self, repair: bool) -> Result<DoctorReport, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, backing_path FROM objects ORDER BY id ASC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;

        let total_objects = rows.len();
        let missing_paths: Vec<(i64, String)> = rows
            .into_iter()
            .filter(|(_, p)| !Path::new(p).exists())
            .collect();

        let fts_count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM objects_fts", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        let fts_desynced = fts_count as usize != total_objects;

        let mut removed_missing = 0;
        let mut repaired_fts = false;
        if repair {
            if !missing_paths.is_empty() {
                removed_missing = self.gc_missing_objects()?;
            }
            if fts_desynced || removed_missing > 0 {
                self.rebuild_fts()?;
                repaired_fts = true;
            }
        }

        Ok(DoctorReport {
            total_objects,
            missing_paths,
            fts_desynced,
            repaired_fts,
            removed_missing,
        })
    }

    fn rebuild_fts(&self) -> Result<(), String> {
        self.conn
            .execute("DELETE FROM objects_fts", [])
            .map_err(|e| e.to_string())?;
        let mut stmt = self
            .conn
            .prepare("SELECT id, title, backing_path FROM objects")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;

        for (id, title, path) in rows {
            let mut tstmt = self
                .conn
                .prepare("SELECT tag FROM object_tags WHERE object_id = ?1 ORDER BY tag ASC")
                .map_err(|e| e.to_string())?;
            let tags: Vec<String> = tstmt
                .query_map(params![id], |r| r.get(0))
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            self.conn
                .execute(
                    "INSERT INTO objects_fts (rowid, title, backing_path, tags) VALUES (?1, ?2, ?3, ?4)",
                    params![id, title, path, tags.join(" ")],
                )
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Exports all objects in `space` (or all spaces if `space == "*"`) as a Markdown index.
    pub fn export_space_markdown(&self, space: &str) -> Result<String, String> {
        let filter = if space == "*" || space.eq_ignore_ascii_case("all") {
            None
        } else {
            Some(space)
        };
        let objects = self.list_objects(filter, 500)?;
        let title = filter.unwrap_or("All Spaces");
        let mut out = String::new();
        out.push_str(&format!(
            "---\ntype: neuzot-space-snapshot\nspace: \"{title}\"\nobject_count: {}\n---\n\n# Space: {title}\n\n",
            objects.len()
        ));
        if objects.is_empty() {
            out.push_str("_(No objects in this space.)_\n");
            return Ok(out);
        }
        out.push_str("| ID | Title | Spaces | Tags | Path |\n|---:|---|---|---|---|\n");
        for obj in &objects {
            let spaces_str = obj.spaces.join(", ");
            let tags_str = obj
                .tags
                .iter()
                .map(|t| format!("#{t}"))
                .collect::<Vec<_>>()
                .join(" ");
            let safe_title = obj.title.replace('|', "\\|");
            let safe_path = obj.backing_path.replace('|', "\\|");
            out.push_str(&format!(
                "| {} | {} | {} | {} | `{}` |\n",
                obj.id, safe_title, spaces_str, tags_str, safe_path
            ));
        }
        Ok(out)
    }

    /// Exports all objects in `space` (or all spaces if `space == "*"`) as pretty JSON.
    pub fn export_space_json(&self, space: &str) -> Result<String, String> {
        let filter = if space == "*" || space.eq_ignore_ascii_case("all") {
            None
        } else {
            Some(space)
        };
        let objects = self.list_objects(filter, 500)?;
        serde_json::to_string_pretty(&objects).map_err(|e| e.to_string())
    }

    /// Creates (or updates by space+name) a Mercury OS Flow.
    pub fn create_flow(
        &self,
        space_name: &str,
        name: &str,
        description: &str,
        commands: &[String],
    ) -> Result<Flow, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("flow name cannot be empty".into());
        }
        let space_name = space_name.trim();
        let space_id = self.ensure_space(space_name, "")?;
        let cmds_json = serde_json::to_string(commands).map_err(|e| e.to_string())?;

        let existing: Option<(i64, i64)> = self
            .conn
            .query_row(
                "SELECT id, position FROM flows WHERE space_id = ?1 AND name = ?2",
                params![space_id, name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;

        let (id, position) = if let Some((id, pos)) = existing {
            self.conn
                .execute(
                    "UPDATE flows SET description = ?1, commands_json = ?2 WHERE id = ?3",
                    params![description.trim(), cmds_json, id],
                )
                .map_err(|e| e.to_string())?;
            (id, pos)
        } else {
            let next_pos: i64 = self
                .conn
                .query_row(
                    "SELECT COALESCE(MAX(position) + 1, 0) FROM flows WHERE space_id = ?1",
                    params![space_id],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            self.conn
                .execute(
                    "INSERT INTO flows (space_id, name, position, description, commands_json)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![space_id, name, next_pos, description.trim(), cmds_json],
                )
                .map_err(|e| e.to_string())?;
            (self.conn.last_insert_rowid(), next_pos)
        };

        Ok(Flow {
            id,
            space_name: space_name.to_string(),
            name: name.to_string(),
            description: description.trim().to_string(),
            commands: commands.to_vec(),
            position,
        })
    }

    pub fn list_flows(&self, space_filter: Option<&str>) -> Result<Vec<Flow>, String> {
        let mut flows = Vec::new();
        if let Some(sp) = space_filter.map(str::trim).filter(|s| !s.is_empty()) {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT f.id, s.name, f.name, f.description, f.commands_json, f.position
                     FROM flows f
                     JOIN spaces s ON s.id = f.space_id
                     WHERE s.name = ?1
                     ORDER BY f.position ASC, f.id ASC",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![sp], Self::map_flow_row)
                .map_err(|e| e.to_string())?;
            for r in rows {
                flows.push(r.map_err(|e| e.to_string())?);
            }
        } else {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT f.id, s.name, f.name, f.description, f.commands_json, f.position
                     FROM flows f
                     JOIN spaces s ON s.id = f.space_id
                     ORDER BY s.id ASC, f.position ASC, f.id ASC",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], Self::map_flow_row)
                .map_err(|e| e.to_string())?;
            for r in rows {
                flows.push(r.map_err(|e| e.to_string())?);
            }
        }
        Ok(flows)
    }

    fn map_flow_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Flow> {
        let cmds_raw: String = r.get(4)?;
        let commands: Vec<String> = serde_json::from_str(&cmds_raw).unwrap_or_default();
        Ok(Flow {
            id: r.get(0)?,
            space_name: r.get(1)?,
            name: r.get(2)?,
            description: r.get(3)?,
            commands,
            position: r.get(5)?,
        })
    }

    pub fn delete_flow(&self, id: i64) -> Result<bool, String> {
        let n = self
            .conn
            .execute("DELETE FROM flows WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(n > 0)
    }

    // ── Clipboard history & snippets ──────────────────────────────────────

    pub fn push_clip(&self, content: &str) -> Result<Option<ClipEntry>, String> {
        let trimmed = content.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let max_bytes = 64 * 1024;
        if content.len() > max_bytes {
            return Ok(None);
        }
        let now = now_unix();
        let preview = {
            let single: String = trimmed
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join(" ↵ ");
            single.chars().take(80).collect::<String>()
        };

        // Deduplicate: if identical content exists, refresh timestamp and move to top
        let existing_id: Option<u64> = self
            .conn
            .query_row(
                "SELECT id FROM clip_entries WHERE content = ?1 ORDER BY copied_at DESC LIMIT 1",
                params![content],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;

        if let Some(id) = existing_id {
            self.conn
                .execute(
                    "UPDATE clip_entries SET copied_at = ?1 WHERE id = ?2",
                    params![now, id],
                )
                .map_err(|e| e.to_string())?;
            return self.get_clip(id);
        }

        self.conn
            .execute(
                "INSERT INTO clip_entries (content, preview, pinned, copied_at)
                 VALUES (?1, ?2, 0, ?3)",
                params![content, preview, now],
            )
            .map_err(|e| e.to_string())?;
        let id = self.conn.last_insert_rowid() as u64;

        // Enforce limit: keep all pinned + newest unpinned up to 100
        self.enforce_clip_limit()?;

        self.get_clip(id)
    }

    fn enforce_clip_limit(&self) -> Result<(), String> {
        const MAX: i64 = 100;
        let count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM clip_entries WHERE pinned = 0",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if count <= MAX {
            return Ok(());
        }
        // Delete oldest unpinned entries until we're at MAX
        let to_delete = count - MAX;
        self.conn
            .execute(
                "DELETE FROM clip_entries WHERE id IN (
                    SELECT id FROM clip_entries
                    WHERE pinned = 0
                    ORDER BY copied_at ASC, id ASC
                    LIMIT ?1
                )",
                params![to_delete],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_clips(&self) -> Result<Vec<ClipEntry>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, content, preview, pinned, copied_at FROM clip_entries
                 ORDER BY pinned DESC, copied_at DESC, id DESC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(ClipEntry {
                    id: r.get(0)?,
                    content: r.get(1)?,
                    preview: r.get(2)?,
                    pinned: r.get::<_, i32>(3)? != 0,
                    copied_at: r.get(4)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn get_clip(&self, id: u64) -> Result<Option<ClipEntry>, String> {
        self.conn
            .query_row(
                "SELECT id, content, preview, pinned, copied_at FROM clip_entries WHERE id = ?1",
                params![id],
                |r| {
                    Ok(ClipEntry {
                        id: r.get(0)?,
                        content: r.get(1)?,
                        preview: r.get(2)?,
                        pinned: r.get::<_, i32>(3)? != 0,
                        copied_at: r.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(|e| e.to_string())
    }

    pub fn toggle_pin_clip(&self, id: u64) -> Result<bool, String> {
        let current: Option<i32> = self
            .conn
            .query_row(
                "SELECT pinned FROM clip_entries WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(current) = current else {
            return Ok(false);
        };
        self.conn
            .execute(
                "UPDATE clip_entries SET pinned = ?1 WHERE id = ?2",
                params![1 - current, id],
            )
            .map_err(|e| e.to_string())?;
        Ok(true)
    }

    pub fn create_snippet(
        &self,
        keyword: &str,
        name: &str,
        content: &str,
    ) -> Result<SnippetEntry, String> {
        let keyword = keyword.trim();
        if keyword.is_empty() {
            return Err("snippet keyword cannot be empty".into());
        }
        self.conn
            .execute(
                "INSERT INTO snippets (keyword, name, content) VALUES (?1, ?2, ?3)
                 ON CONFLICT(keyword) DO UPDATE SET name = excluded.name, content = excluded.content",
                params![keyword, name, content],
            )
            .map_err(|e| e.to_string())?;
        Ok(SnippetEntry {
            keyword: keyword.to_string(),
            name: name.to_string(),
            content: content.to_string(),
        })
    }

    pub fn list_snippets(&self) -> Result<Vec<SnippetEntry>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT keyword, name, content FROM snippets ORDER BY keyword ASC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(SnippetEntry {
                    keyword: r.get(0)?,
                    name: r.get(1)?,
                    content: r.get(2)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portal_save_stays_out_of_objects_until_a_regular_file_is_observed() {
        let db = StoreDb::open_in_memory().unwrap();
        let dir = std::env::temp_dir().join(format!("neuzot-portal-saves-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let delayed = dir.join("delayed-clip.txt");
        let unwritten = dir.join("cancelled-clip.txt");
        let overwrite = dir.join("existing-clip.txt");
        let expired = dir.join("expired-clip.txt");
        let symlink = dir.join("untrusted-clip.txt");
        fs::write(&overwrite, "old bytes").unwrap();

        db.set_active_space("Creation Space").unwrap();
        for path in [&delayed, &unwritten, &overwrite, &expired, &symlink] {
            if let Some(dest) = MissingDestination::probe(path.to_str().unwrap().to_owned()) {
                db.queue_portal_save(dest, &db.get_active_space().unwrap())
                    .unwrap();
            }
        }
        db.conn
            .execute(
                "UPDATE pending_portal_saves SET queued_at = 0 WHERE backing_path = ?1",
                params![expired.to_str().unwrap()],
            )
            .unwrap();
        StoreDb::observe_portal_saves(|| &db).unwrap();
        assert!(db.list_objects(None, 20).unwrap().is_empty());
        assert!(db.search("clip", 20).unwrap().is_empty());

        db.set_active_space("Different Space").unwrap();
        fs::write(&delayed, "saved by synthetic app").unwrap();
        fs::write(&expired, "older intent expired before this appeared").unwrap();
        std::os::unix::fs::symlink(&overwrite, &symlink).unwrap();
        StoreDb::observe_portal_saves(|| &db).unwrap();
        StoreDb::observe_portal_saves(|| &db).unwrap();

        let found = db.list_objects(Some("Creation Space"), 20).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].backing_path, delayed.to_str().unwrap());
        assert_eq!(db.search("clip", 20).unwrap(), found);
        assert!(
            db.list_objects(Some("Different Space"), 20)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            fs::read_to_string(&delayed).unwrap(),
            "saved by synthetic app"
        );
        assert_eq!(fs::read_to_string(&overwrite).unwrap(), "old bytes");
        assert!(!unwritten.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn same_space_requeue_during_a_probe_keeps_the_new_intent() {
        let db = tokio::sync::Mutex::new(StoreDb::open_in_memory().unwrap());
        let path = std::env::temp_dir().join(format!("portal-requeue-{}", std::process::id()));
        let backing = path.to_str().unwrap().to_owned();
        let enqueue = |db: &StoreDb| {
            let dest = MissingDestination::probe(backing.clone()).unwrap();
            db.queue_portal_save(dest, &db.get_active_space().unwrap())
                .unwrap();
        };
        enqueue(&db.blocking_lock());
        fs::write(&path, "first").unwrap();
        let snapshot_taken = std::cell::Cell::new(false);
        StoreDb::observe_portal_saves(|| {
            let guard = db.try_lock().expect("a prior DB guard was retained");
            if snapshot_taken.replace(true) {
                // Interleave a new save after stat, just before claiming the row.
                fs::remove_file(&path).unwrap();
                enqueue(&guard);
            }
            guard
        })
        .unwrap();
        assert!(snapshot_taken.get());
        assert!(
            db.blocking_lock()
                .list_objects(None, 10)
                .unwrap()
                .is_empty()
        );
        assert_eq!(db.blocking_lock().pending_portal_saves().unwrap().len(), 1);
        fs::write(&path, "second").unwrap();
        StoreDb::observe_portal_saves(|| db.blocking_lock()).unwrap();
        assert_eq!(db.blocking_lock().list_objects(None, 10).unwrap().len(), 1);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn mirroring_projects_single_object_into_multiple_spaces() {
        let db = StoreDb::open_in_memory().unwrap();
        db.create_space("Devlog", "Engineering documentation")
            .unwrap();
        db.create_space("Portfolio", "Public showcase").unwrap();

        let obj = db
            .upsert_object(
                "roadmap.md",
                "/tmp/roadmap.md",
                "text/markdown",
                &["neuzot".into(), "roadmap".into()],
                "Devlog",
            )
            .unwrap();
        db.mirror_object(obj.id, "Portfolio").unwrap();

        let devlog = db.list_objects(Some("Devlog"), 10).unwrap();
        let portfolio = db.list_objects(Some("Portfolio"), 10).unwrap();
        assert_eq!(devlog.len(), 1);
        assert_eq!(portfolio.len(), 1);
        assert_eq!(devlog[0].id, portfolio[0].id);
        assert_eq!(devlog[0].spaces, vec!["Devlog", "Portfolio"]);
    }

    #[test]
    fn search_matches_english_and_korean_substrings() {
        let db = StoreDb::open_in_memory().unwrap();
        db.upsert_object(
            "2026-12-02 개발일지.md",
            "/tmp/devlog-kr.md",
            "text/markdown",
            &["네이티브".into(), "wayland".into()],
            "Inbox",
        )
        .unwrap();

        assert_eq!(db.search("개발일지", 10).unwrap().len(), 1);
        assert_eq!(db.search("wayland", 10).unwrap().len(), 1);
        assert_eq!(db.search("네이티브", 10).unwrap().len(), 1);
        assert_eq!(db.search("nonexistent", 10).unwrap().len(), 0);
    }

    #[test]
    fn upsert_by_backing_path_does_not_duplicate_objects() {
        let db = StoreDb::open_in_memory().unwrap();
        let a = db
            .upsert_object("v1", "/tmp/same.txt", "text/plain", &[], "Inbox")
            .unwrap();
        let b = db
            .upsert_object(
                "v2",
                "/tmp/same.txt",
                "text/plain",
                &["updated".into()],
                "Inbox",
            )
            .unwrap();
        assert_eq!(a.id, b.id);
        assert_eq!(b.title, "v2");
        assert_eq!(db.list_objects(None, 10).unwrap().len(), 1);
    }

    #[test]
    fn touch_object_updates_recency_order() {
        let db = StoreDb::open_in_memory().unwrap();
        let first = db
            .upsert_object("first.txt", "/tmp/first.txt", "text/plain", &[], "Inbox")
            .unwrap();
        let second = db
            .upsert_object("second.txt", "/tmp/second.txt", "text/plain", &[], "Inbox")
            .unwrap();
        db.touch_object_at(first.id, first.last_used_at + 100)
            .unwrap();

        let listed = db.list_objects(None, 10).unwrap();
        assert_eq!(listed[0].id, first.id);
        assert_eq!(listed[1].id, second.id);
    }

    #[test]
    fn active_space_auto_assigns_when_space_empty() {
        let db = StoreDb::open_in_memory().unwrap();
        db.set_active_space("Research").unwrap();
        assert_eq!(db.get_active_space().unwrap(), "Research");

        let obj = db
            .upsert_object("paper.pdf", "/tmp/paper.pdf", "application/pdf", &[], "")
            .unwrap();
        assert_eq!(obj.spaces, vec!["Research"]);
    }

    #[test]
    fn stats_and_doctor_detect_and_repair_fts_drift_and_phantoms() {
        let db = StoreDb::open_in_memory().unwrap();
        let live_path = std::env::temp_dir().join("neuzot-store-doctor-live.tmp");
        std::fs::write(&live_path, "ok").unwrap();
        let live_str = live_path.to_string_lossy().to_string();

        let obj1 = db
            .upsert_object(
                "live.txt",
                &live_str,
                "text/plain",
                &["live".into()],
                "Inbox",
            )
            .unwrap();
        let _obj2 = db
            .upsert_object(
                "phantom.txt",
                "/tmp/neuzot-definitely-missing-999999.txt",
                "text/plain",
                &[],
                "Inbox",
            )
            .unwrap();

        let st = db.stats().unwrap();
        assert_eq!(st.object_count, 2);
        assert_eq!(st.missing_backing_count, 1);

        // Simulate FTS5 desync
        db.conn.execute("DELETE FROM objects_fts", []).unwrap();
        let rep = db.doctor(false).unwrap();
        assert_eq!(rep.missing_paths.len(), 1);
        assert!(rep.fts_desynced);
        assert!(!rep.repaired_fts);

        let fixed = db.doctor(true).unwrap();
        assert_eq!(fixed.removed_missing, 1);
        assert!(fixed.repaired_fts);
        assert_eq!(db.search("live", 10).unwrap()[0].id, obj1.id);

        let clean = db.doctor(false).unwrap();
        assert!(clean.missing_paths.is_empty());
        assert!(!clean.fts_desynced);

        let _ = std::fs::remove_file(&live_path);
    }

    #[test]
    fn export_space_markdown_and_json_render_mirrored_objects() {
        let db = StoreDb::open_in_memory().unwrap();
        db.create_space("Research", "Papers and notes").unwrap();
        let obj = db
            .upsert_object(
                "mercury_notes.md",
                "/tmp/mercury_notes.md",
                "text/markdown",
                &["os".into(), "ui".into()],
                "Research",
            )
            .unwrap();
        db.mirror_object(obj.id, "Inbox").unwrap();

        let md = db.export_space_markdown("Research").unwrap();
        assert!(md.contains("# Space: Research"));
        assert!(md.contains("mercury_notes.md"));
        assert!(md.contains("#os"));
        assert!(md.contains("Inbox"));

        let json = db.export_space_json("Research").unwrap();
        assert!(json.contains("\"mercury_notes.md\""));
        assert!(json.contains("\"Research\""));
    }

    #[test]
    fn flows_crud_and_space_filtering() {
        let db = StoreDb::open_in_memory().unwrap();
        let f1 = db
            .create_flow(
                "Neuzot-Dev",
                "Core Shell Dev",
                "Terminal + Editor for neuzot-shell",
                &["kitty".into(), "zed".into()],
            )
            .unwrap();
        let f2 = db
            .create_flow(
                "Docs",
                "Devlog Writing",
                "Obsidian vault",
                &["obsidian".into()],
            )
            .unwrap();

        assert_eq!(db.list_flows(None).unwrap().len(), 2);
        let dev_flows = db.list_flows(Some("Neuzot-Dev")).unwrap();
        assert_eq!(dev_flows.len(), 1);
        assert_eq!(dev_flows[0].commands, vec!["kitty", "zed"]);

        assert!(db.delete_flow(f1.id).unwrap());
        assert_eq!(db.list_flows(None).unwrap().len(), 1);
        assert_eq!(db.list_flows(None).unwrap()[0].id, f2.id);
    }

    #[test]
    fn pinned_items_do_not_displace_recent_clips() {
        let db = StoreDb::open_in_memory().unwrap();
        let pinned = db.push_clip("pinned").unwrap().unwrap();
        db.toggle_pin_clip(pinned.id).unwrap();
        for i in 0..101 {
            db.push_clip(&i.to_string()).unwrap();
        }
        let clips = db.list_clips().unwrap();
        assert_eq!(clips.len(), 101);
        assert_eq!(clips[0].id, pinned.id);
        assert!(!clips.iter().any(|c| c.content == "0"));
        db.create_snippet("hi", "hello", "world").unwrap();
        assert_eq!(db.list_snippets().unwrap()[0].content, "world");
    }

    #[test]
    fn gc_preserves_changed_parent() {
        let db = StoreDb::open_in_memory().unwrap();
        db.upsert_object(
            "absent",
            "/tmp/nz-missing-parent-test",
            "text/plain",
            &[],
            "Inbox",
        )
        .unwrap();
        db.conn
            .execute("UPDATE object_parents SET inode=-1", [])
            .unwrap();
        assert_eq!(db.gc_missing_objects().unwrap(), 0);
        assert_eq!(db.list_objects(None, 10).unwrap().len(), 1);
    }

    #[test]
    fn gc_removes_phantom_objects_whose_files_disappeared() {
        let db = StoreDb::open_in_memory().unwrap();
        db.upsert_object(
            "ghost.txt",
            "/tmp/definitely-does-not-exist-neuzot-99999.txt",
            "text/plain",
            &[],
            "Inbox",
        )
        .unwrap();
        assert_eq!(db.list_objects(None, 10).unwrap().len(), 1);
        let removed = db.gc_missing_objects().unwrap();
        assert_eq!(removed, 1);
        assert_eq!(db.list_objects(None, 10).unwrap().len(), 0);
    }
}
