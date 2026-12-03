//! Read-only FUSE virtual filesystem projecting `neuzot-store` Spaces & mirrored
//! objects into standard POSIX paths (e.g. `/run/user/1000/neuzot-spaces/<Space>/<File>`)
//! with zero symlinks.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{File, Metadata};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fuser::{
    FileAttr, FileType, Filesystem, MountOption, ReplyAttr, ReplyData, ReplyDirectory, ReplyEntry,
    Request,
};

use crate::db::StoreDb;
use crate::model::{Space, StoreObject};

const TTL: Duration = Duration::from_secs(1);
const ROOT_INO: u64 = 1;
const SPACE_INO_BASE: u64 = 1_000;
const OBJECT_INO_BASE: u64 = 1_000_000;

#[inline]
pub fn space_ino(space_id: i64) -> u64 {
    SPACE_INO_BASE + (space_id.max(0) as u64)
}

#[inline]
pub fn object_ino(object_id: i64) -> u64 {
    OBJECT_INO_BASE + (object_id.max(0) as u64)
}

#[inline]
pub fn parse_space_ino(ino: u64) -> Option<i64> {
    if (SPACE_INO_BASE..OBJECT_INO_BASE).contains(&ino) {
        Some((ino - SPACE_INO_BASE) as i64)
    } else {
        None
    }
}

#[inline]
pub fn parse_object_ino(ino: u64) -> Option<i64> {
    if ino >= OBJECT_INO_BASE {
        Some((ino - OBJECT_INO_BASE) as i64)
    } else {
        None
    }
}

/// Sanitizes an object title into a single safe filename component and disambiguates
/// duplicate names inside the same Space using `#<id>`.
pub fn build_space_entries(objects: &[StoreObject]) -> Vec<(u64, String, String)> {
    let mut used = HashSet::new();
    let mut out = Vec::with_capacity(objects.len());
    for obj in objects {
        let base: String = obj
            .title
            .chars()
            .map(|c| if c == '/' || c == '\0' { '_' } else { c })
            .collect();
        let clean = if base.trim().is_empty() || base == "." || base == ".." {
            format!("object_{}", obj.id)
        } else {
            base
        };
        let unique = if used.insert(clean.clone()) {
            clean
        } else {
            let disambig = format!("{}__id{}", clean, obj.id);
            used.insert(disambig.clone());
            disambig
        };
        out.push((object_ino(obj.id), unique, obj.backing_path.clone()));
    }
    out
}

fn dir_attr(ino: u64, uid: u32, gid: u32) -> FileAttr {
    let now = SystemTime::now();
    FileAttr {
        ino,
        size: 0,
        blocks: 0,
        atime: now,
        mtime: now,
        ctime: now,
        crtime: now,
        kind: FileType::Directory,
        perm: 0o555,
        nlink: 2,
        uid,
        gid,
        rdev: 0,
        blksize: 4096,
        flags: 0,
    }
}

fn file_attr(ino: u64, meta: Option<&Metadata>, uid: u32, gid: u32) -> FileAttr {
    let size = meta.map(|m| m.len()).unwrap_or(0);
    let mtime = meta
        .and_then(|m| m.modified().ok())
        .unwrap_or(UNIX_EPOCH);
    let atime = meta
        .and_then(|m| m.accessed().ok())
        .unwrap_or(mtime);
    FileAttr {
        ino,
        size,
        blocks: size.div_ceil(512),
        atime,
        mtime,
        ctime: mtime,
        crtime: mtime,
        kind: FileType::RegularFile,
        perm: 0o444,
        nlink: 1,
        uid,
        gid,
        rdev: 0,
        blksize: 4096,
        flags: 0,
    }
}

pub struct NeuzotSpaceFs {
    db: Mutex<StoreDb>,
    uid: u32,
    gid: u32,
    /// Cache mapping object inode -> backing file path for fast `getattr`/`read`.
    ino_paths: Mutex<HashMap<u64, String>>,
}

impl NeuzotSpaceFs {
    pub fn new(db: StoreDb) -> Self {
        let uid = current_uid();
        let gid = current_gid();
        Self {
            db: Mutex::new(db),
            uid,
            gid,
            ino_paths: Mutex::new(HashMap::new()),
        }
    }

    fn list_spaces(&self) -> Vec<Space> {
        let Ok(db) = self.db.lock() else {
            return Vec::new();
        };
        db.list_spaces().unwrap_or_default()
    }

    fn space_name_by_id(&self, space_id: i64) -> Option<String> {
        self.list_spaces()
            .into_iter()
            .find(|s| s.id == space_id)
            .map(|s| s.name)
    }

    fn entries_for_space(&self, space_name: &str) -> Vec<(u64, String, String)> {
        let objects = {
            let Ok(db) = self.db.lock() else {
                return Vec::new();
            };
            db.list_objects(Some(space_name), 2000).unwrap_or_default()
        };
        let entries = build_space_entries(&objects);
        if let Ok(mut cache) = self.ino_paths.lock() {
            for (ino, _, path) in &entries {
                cache.insert(*ino, path.clone());
            }
        }
        entries
    }

    fn path_for_object_ino(&self, ino: u64) -> Option<String> {
        if let Ok(cache) = self.ino_paths.lock()
            && let Some(p) = cache.get(&ino)
        {
            return Some(p.clone());
        }
        let target_id = parse_object_ino(ino)?;
        let Ok(db) = self.db.lock() else {
            return None;
        };
        let objs = db.list_objects(None, 2000).ok()?;
        let found = objs.into_iter().find(|o| o.id == target_id)?;
        if let Ok(mut cache) = self.ino_paths.lock() {
            cache.insert(ino, found.backing_path.clone());
        }
        Some(found.backing_path)
    }
}

impl Filesystem for NeuzotSpaceFs {
    fn lookup(&mut self, _req: &Request<'_>, parent: u64, name: &OsStr, reply: ReplyEntry) {
        let Some(name_str) = name.to_str() else {
            reply.error(libc_enoent());
            return;
        };

        if parent == ROOT_INO {
            if let Some(sp) = self.list_spaces().into_iter().find(|s| s.name == name_str) {
                reply.entry(&TTL, &dir_attr(space_ino(sp.id), self.uid, self.gid), 0);
            } else {
                reply.error(libc_enoent());
            }
            return;
        }

        if let Some(space_id) = parse_space_ino(parent)
            && let Some(space_name) = self.space_name_by_id(space_id)
        {
            for (ino, fname, backing_path) in self.entries_for_space(&space_name) {
                if fname == name_str {
                    let meta = std::fs::metadata(&backing_path).ok();
                    reply.entry(&TTL, &file_attr(ino, meta.as_ref(), self.uid, self.gid), 0);
                    return;
                }
            }
        }

        reply.error(libc_enoent());
    }

    fn getattr(&mut self, _req: &Request<'_>, ino: u64, _fh: Option<u64>, reply: ReplyAttr) {
        if ino == ROOT_INO || parse_space_ino(ino).is_some() {
            reply.attr(&TTL, &dir_attr(ino, self.uid, self.gid));
            return;
        }
        if let Some(path) = self.path_for_object_ino(ino) {
            let meta = std::fs::metadata(&path).ok();
            reply.attr(&TTL, &file_attr(ino, meta.as_ref(), self.uid, self.gid));
            return;
        }
        reply.error(libc_enoent());
    }

    fn readdir(
        &mut self,
        _req: &Request<'_>,
        ino: u64,
        _fh: u64,
        offset: i64,
        mut reply: ReplyDirectory,
    ) {
        let mut items: Vec<(u64, FileType, String)> = Vec::new();
        if ino == ROOT_INO {
            items.push((ROOT_INO, FileType::Directory, ".".into()));
            items.push((ROOT_INO, FileType::Directory, "..".into()));
            for sp in self.list_spaces() {
                items.push((space_ino(sp.id), FileType::Directory, sp.name));
            }
        } else if let Some(space_id) = parse_space_ino(ino)
            && let Some(space_name) = self.space_name_by_id(space_id)
        {
            items.push((ino, FileType::Directory, ".".into()));
            items.push((ROOT_INO, FileType::Directory, "..".into()));
            for (obj_ino, fname, _) in self.entries_for_space(&space_name) {
                items.push((obj_ino, FileType::RegularFile, fname));
            }
        } else {
            reply.error(libc_enoent());
            return;
        }

        for (idx, (entry_ino, kind, name)) in items.into_iter().enumerate().skip(offset.max(0) as usize) {
            let next_off = (idx + 1) as i64;
            if reply.add(entry_ino, next_off, kind, name) {
                break;
            }
        }
        reply.ok();
    }

    fn read(
        &mut self,
        _req: &Request<'_>,
        ino: u64,
        _fh: u64,
        offset: i64,
        size: u32,
        _flags: i32,
        _lock_owner: Option<u64>,
        reply: ReplyData,
    ) {
        let Some(path) = self.path_for_object_ino(ino) else {
            reply.error(libc_enoent());
            return;
        };
        let Ok(mut f) = File::open(&path) else {
            reply.error(libc_enoent());
            return;
        };
        if offset > 0 && f.seek(SeekFrom::Start(offset as u64)).is_err() {
            reply.data(&[]);
            return;
        }
        let mut buf = vec![0u8; size as usize];
        match f.read(&mut buf) {
            Ok(n) => reply.data(&buf[..n]),
            Err(_) => reply.error(5), // EIO
        }
    }
}

#[inline]
fn libc_enoent() -> i32 {
    2 // ENOENT on Linux
}

fn current_uid() -> u32 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("Uid:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse().ok())
        })
        .unwrap_or(1000)
}

fn current_gid() -> u32 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("Gid:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|v| v.parse().ok())
        })
        .unwrap_or(1000)
}

/// Mounts the read-only No-FS virtual Space view at `mountpoint` (blocking until unmounted).
pub fn mount_spaces(db: StoreDb, mountpoint: &Path) -> Result<(), String> {
    std::fs::create_dir_all(mountpoint)
        .map_err(|e| format!("failed to create mountpoint {}: {e}", mountpoint.display()))?;
    let fs = NeuzotSpaceFs::new(db);
    let options = vec![
        MountOption::RO,
        MountOption::FSName("neuzot-spaces".to_string()),
        MountOption::Subtype("neuzotfs".to_string()),
        MountOption::NoDev,
        MountOption::NoSuid,
    ];
    eprintln!(
        "[neuzot-store] mounting No-FS Space view at {} (read-only)",
        mountpoint.display()
    );
    fuser::mount2(fs, mountpoint, &options)
        .map_err(|e| format!("FUSE mount failed at {}: {e}", mountpoint.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inode_roundtrip_and_disambiguation() {
        assert_eq!(parse_space_ino(space_ino(7)), Some(7));
        assert_eq!(parse_object_ino(object_ino(42)), Some(42));
        assert_eq!(parse_space_ino(ROOT_INO), None);
        assert_eq!(parse_object_ino(space_ino(1)), None);

        let objs = vec![
            StoreObject {
                id: 10,
                title: "notes.md".into(),
                backing_path: "/a/notes.md".into(),
                mime_type: "text/markdown".into(),
                tags: vec![],
                spaces: vec!["Docs".into()],
                last_used_at: 0,
            },
            StoreObject {
                id: 11,
                title: "notes.md".into(),
                backing_path: "/b/notes.md".into(),
                mime_type: "text/markdown".into(),
                tags: vec![],
                spaces: vec!["Docs".into()],
                last_used_at: 0,
            },
            StoreObject {
                id: 12,
                title: "bad/name.txt".into(),
                backing_path: "/c/bad.txt".into(),
                mime_type: "text/plain".into(),
                tags: vec![],
                spaces: vec!["Docs".into()],
                last_used_at: 0,
            },
        ];
        let entries = build_space_entries(&objs);
        assert_eq!(entries[0].1, "notes.md");
        assert_eq!(entries[1].1, "notes.md__id11");
        assert_eq!(entries[2].1, "bad_name.txt");
    }
}
