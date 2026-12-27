//! Filesystem operations for native file browsers. Call from an I/O worker.
//! Keep native paths through every operation. Display names are never reparsed.
pub mod git;
mod watch;

pub use watch::DirectoryWatch;

use rustix::fs::{Mode, OFlags, RenameFlags, mkdirat, openat, renameat_with};
use std::fs::{self, File, Metadata};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directory {
    path: PathBuf,
    identity: (u64, u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Folder,
    File,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    path: PathBuf,
    stamp: (u64, u64, i64, i64),
    kind: Kind,
    link: bool,
    size: u64,
    folded: String,
}

fn stamp(meta: &Metadata) -> (u64, u64, i64, i64) {
    (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
}

impl Entry {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn name(&self) -> std::borrow::Cow<'_, str> {
        self.path.file_name().unwrap_or_default().to_string_lossy()
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    pub fn is_link(&self) -> bool {
        self.link
    }

    pub fn size(&self) -> Option<u64> {
        (self.kind == Kind::File).then_some(self.size)
    }

    pub fn matches(&self, folded_filter: &str, show_hidden: bool) -> bool {
        (show_hidden || !self.folded.starts_with('.')) && self.folded.contains(folded_filter)
    }

    /// Check the link itself, including dangling links, before acting on an old row.
    pub fn check_current(&self) -> Result<(), Error> {
        if stamp(&fs::symlink_metadata(&self.path)?) != self.stamp {
            return Err(Error::Changed);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    NewFile(String),
    NewFolder(String),
    Rename(Entry, String),
    Trash(Entry),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    InvalidName,
    Changed,
    TrashUnavailable,
    Io(io::ErrorKind),
}

impl From<io::Error> for Error {
    fn from(err: io::Error) -> Self {
        Self::Io(err.kind())
    }
}

impl From<rustix::io::Errno> for Error {
    fn from(err: rustix::io::Errno) -> Self {
        Self::from(io::Error::from(err))
    }
}

fn valid_name(name: &str) -> Result<&str, Error> {
    if name.trim().is_empty()
        || matches!(name, "." | "..")
        || name.contains('/')
        || name.chars().any(char::is_control)
    {
        return Err(Error::InvalidName);
    }
    Ok(name)
}

impl Directory {
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn from_metadata(path: &Path, meta: &Metadata) -> Result<Self, Error> {
        if !meta.is_dir() {
            return Err(Error::Io(io::ErrorKind::NotADirectory));
        }
        Ok(Self {
            path: std::path::absolute(path)?,
            identity: (meta.dev(), meta.ino()),
        })
    }

    /// A bounded preview lists an open descriptor but acts on native paths.
    pub fn from_open(path: &Path, dir: &File) -> Result<Self, Error> {
        Self::from_metadata(path, &dir.metadata()?)
    }

    pub fn entry(&self, row: &fs::DirEntry) -> Result<Option<Entry>, Error> {
        let meta = match row.metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let link = meta.is_symlink();
        let target = link.then(|| fs::metadata(row.path()).ok()).flatten();
        let resolved = target.as_ref().unwrap_or(&meta);
        let kind = if resolved.is_dir() {
            Kind::Folder
        } else if resolved.is_file() {
            Kind::File
        } else {
            Kind::Other
        };
        let name = row.file_name();
        Ok(Some(Entry {
            path: self.path.join(&name),
            stamp: stamp(&meta),
            kind,
            link,
            size: resolved.len(),
            folded: name.to_string_lossy().to_lowercase(),
        }))
    }

    pub fn sort_entries(entries: &mut [Entry]) {
        entries.sort_unstable_by(|a, b| {
            (a.kind != Kind::Folder, &a.folded, &a.path).cmp(&(
                b.kind != Kind::Folder,
                &b.folded,
                &b.path,
            ))
        });
    }

    /// List one level, including dotfiles so toggling visibility never requires I/O.
    pub fn read(path: &Path) -> Result<(Self, Vec<Entry>), Error> {
        let dir = Self::from_metadata(path, &fs::metadata(path)?)?;
        let mut entries = Vec::new();
        for row in fs::read_dir(&dir.path)? {
            if let Some(entry) = dir.entry(&row?)? {
                entries.push(entry);
            }
        }
        Self::sort_entries(&mut entries);
        Ok((dir, entries))
    }

    /// Use a checked parent descriptor and kernel-enforced no-replace semantics.
    /// A failed trash request never falls back to unlinking or recursive removal.
    pub fn apply(&self, change: &Change) -> Result<Option<PathBuf>, Error> {
        let parent = File::from(rustix::fs::open(
            &self.path,
            OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::RDONLY,
            Mode::empty(),
        )?);
        let meta = parent.metadata()?;
        if (meta.dev(), meta.ino()) != self.identity {
            return Err(Error::Changed);
        }
        if let Change::Rename(entry, _) | Change::Trash(entry) = change {
            if entry.path.parent() != Some(self.path.as_path()) {
                return Err(Error::Changed);
            }
            entry.check_current()?;
        }
        let name = match change {
            Change::NewFile(name) => {
                let flags = OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::CLOEXEC;
                openat(
                    &parent,
                    valid_name(name)?,
                    flags,
                    Mode::from_raw_mode(0o666),
                )?;
                name
            }
            Change::NewFolder(name) => {
                mkdirat(&parent, valid_name(name)?, Mode::from_raw_mode(0o777))?;
                name
            }
            Change::Rename(entry, name) => {
                let old = entry.path.file_name().ok_or(Error::InvalidName)?;
                let new = valid_name(name)?;
                if old != new {
                    renameat_with(&parent, old, &parent, new, RenameFlags::NOREPLACE)?;
                }
                name
            }
            Change::Trash(entry) => {
                let status = Command::new("gio")
                    .args(["trash", "--"])
                    .arg(&entry.path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
                if !status.is_ok_and(|s| s.success()) {
                    return Err(Error::TrashUnavailable);
                }
                return Ok(None);
            }
        };
        Ok(Some(self.path.join(name)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::os::unix::{ffi::OsStringExt, fs::symlink};
    use tempfile::tempdir;

    #[test]
    fn folders_first_dotfiles_unicode_and_broken_symlinks() {
        let base = tempdir().unwrap();
        let root = base.path();
        fs::create_dir(root.join("폴더")).unwrap();
        fs::write(root.join("Z.txt"), b"hello").unwrap();
        fs::write(root.join(".dot"), []).unwrap();
        symlink("폴더", root.join("a")).unwrap();
        symlink("gone", root.join("broken")).unwrap();
        let (_, rows) = Directory::read(root).unwrap();
        let names: Vec<_> = rows
            .iter()
            .filter(|r| r.matches("", false))
            .map(Entry::name)
            .collect();
        assert_eq!(names, ["a", "폴더", "broken", "Z.txt"]);
        assert!(rows[0].is_link());
        assert!(rows[1].matches("폴", false));
        assert!(rows[2].matches("dot", true));
        assert_eq!(rows[3].kind(), Kind::Other);
        assert!(rows[4].matches("z.t", false));
        assert_eq!(rows[4].size(), Some(5));
    }

    #[test]
    fn create_and_rename_cannot_escape_or_replace_any_entry() {
        let base = tempdir().unwrap();
        let (dir, _) = Directory::read(base.path()).unwrap();
        for bad in [
            "", "  ", ".", "..", "../a", "sub/b", "/abs", "x/", "x\0", "x\n",
        ] {
            assert_eq!(
                dir.apply(&Change::NewFile(bad.into())),
                Err(Error::InvalidName)
            );
        }
        let child = dir
            .apply(&Change::NewFolder("하위".into()))
            .unwrap()
            .unwrap();
        assert!(child.is_dir());
        let src = dir
            .apply(&Change::NewFile(" -test ".into()))
            .unwrap()
            .unwrap();
        fs::write(&src, "unmodified").unwrap();
        assert_eq!(
            dir.apply(&Change::NewFile(" -test ".into())),
            Err(Error::Io(io::ErrorKind::AlreadyExists))
        );
        let (_, entries) = Directory::read(base.path()).unwrap();
        let file = entries.into_iter().find(|e| e.path() == src).unwrap();
        symlink("missing", base.path().join("link")).unwrap();
        assert_eq!(
            dir.apply(&Change::Rename(file.clone(), "link".into())),
            Err(Error::Io(io::ErrorKind::AlreadyExists))
        );
        assert_eq!(
            dir.apply(&Change::Rename(file.clone(), "../escape".into())),
            Err(Error::InvalidName)
        );
        let moved = dir
            .apply(&Change::Rename(file, "새 이름".into()))
            .unwrap()
            .unwrap();
        assert_eq!(fs::read_to_string(moved).unwrap(), "unmodified");
        assert!(!src.exists());
    }

    #[test]
    fn rejects_replaced_selection_or_parent() {
        let base = tempdir().unwrap();
        let folder = base.path().join("docs");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("item"), "first").unwrap();
        let (dir, mut entries) = Directory::read(&folder).unwrap();
        let old = entries.pop().unwrap();
        fs::rename(folder.join("item"), folder.join("saved")).unwrap();
        fs::write(folder.join("item"), "second").unwrap();
        assert_eq!(dir.apply(&Change::Trash(old.clone())), Err(Error::Changed));
        assert_eq!(
            dir.apply(&Change::Rename(old, "new".into())),
            Err(Error::Changed)
        );
        fs::rename(&folder, base.path().join("old")).unwrap();
        fs::create_dir(&folder).unwrap();
        assert_eq!(
            dir.apply(&Change::NewFolder("new".into())),
            Err(Error::Changed)
        );
        assert!(!folder.join("new").exists());
    }

    #[test]
    fn operations_preserve_raw_names_and_rename_the_link_only() {
        let base = tempdir().unwrap();
        let raw = base.path().join(OsString::from_vec(vec![0xff]));
        fs::write(&raw, "original").unwrap();
        symlink(&raw, base.path().join("link")).unwrap();
        let (dir, entries) = Directory::read(base.path()).unwrap();
        for item in entries {
            let new_name = if item.is_link() {
                "moved-link"
            } else {
                "moved-file"
            };
            dir.apply(&Change::Rename(item, new_name.into())).unwrap();
        }
        assert_eq!(fs::read_link(base.path().join("moved-link")).unwrap(), raw);
        assert_eq!(
            fs::read_to_string(base.path().join("moved-file")).unwrap(),
            "original"
        );
    }
}

/// Resolve the configured XDG Downloads directory without evaluating shell
/// expressions. A home-directory value is the XDG "disabled" sentinel.
pub fn download_directory(home: &Path, user_dirs: &str) -> Option<PathBuf> {
    let configured = user_dirs.lines().rev().find_map(|line| {
        let raw = line.trim().strip_prefix("XDG_DOWNLOAD_DIR=")?.trim();
        let raw = raw.strip_prefix('"')?.strip_suffix('"')?;
        let (base, suffix) = match raw {
            "$HOME" => (home, ""),
            _ => match raw.strip_prefix("$HOME/") {
                Some(rest) => (home, rest),
                None => (Path::new("/"), raw.strip_prefix('/')?),
            },
        };
        let mut literal = String::new();
        let mut chars = suffix.chars();
        while let Some(ch) = chars.next() {
            match ch {
                '\\' => match chars.next() {
                    Some(escaped @ ('\\' | '"' | '$' | '`')) => literal.push(escaped),
                    _ => return None,
                },
                '"' | '$' | '`' => return None,
                _ => literal.push(ch),
            }
        }
        // Trim redundant leading separators before join (which otherwise
        // discards its base when given an absolute suffix).
        Some(base.join(literal.trim_start_matches('/')))
    });
    let path = configured.unwrap_or_else(|| home.join("Downloads"));
    (!path.components().eq(home.components())).then_some(path)
}

/// Scan a configured Downloads directory, never HOME or an ancestor of HOME.
pub fn recent_user_download_files(
    home: &Path,
    user_dirs: &str,
    limit: usize,
) -> Result<Vec<PathBuf>, Error> {
    let configured = download_directory(home, user_dirs)
        .ok_or(Error::Io(io::ErrorKind::NotFound))?;
    let actual_root = fs::canonicalize(configured)?;
    let actual_home = fs::canonicalize(home)?;
    if actual_home.starts_with(&actual_root) {
        return Err(Error::Io(io::ErrorKind::NotFound));
    }
    recent_download_files(&actual_root, limit)
}

/// List regular files at the top level of Downloads in descending modification
/// order. The bounded heap retains no more than `limit` native paths.
pub fn recent_download_files(path: &Path, limit: usize) -> Result<Vec<PathBuf>, Error> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;

    if limit == 0 {
        return Ok(Vec::new());
    }
    let mut top = BinaryHeap::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy().to_ascii_lowercase();
        if name.starts_with('.')
            || name.ends_with('~')
            || [".part", ".crdownload", ".download", ".tmp", ".swp"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
        {
            continue;
        }
        let metadata = match entry.metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        if !metadata.is_file() {
            continue;
        }
        let rank = (metadata.modified()?, Reverse(entry.path()));
        top.push(Reverse(rank));
        if top.len() > limit {
            top.pop();
        }
    }
    // Newest first; equal mtimes use native filename order.
    Ok(top.into_sorted_vec().into_iter().map(|Reverse((_, Reverse(path)))| path).collect())
}

#[cfg(test)]
mod recent_download_tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn resolves_downloads_without_executing_user_dirs() {
        let home = Path::new("/home/example");
        assert_eq!(download_directory(home, ""), Some(home.join("Downloads")));
        assert_eq!(download_directory(home, "XDG_DOWNLOAD_DIR=\"$HOME/받은 파일\""), Some(home.join("받은 파일")));
        assert_eq!(download_directory(home, "XDG_DOWNLOAD_DIR=\"/mnt/Shared papers\""), Some("/mnt/Shared papers".into()));
        assert_eq!(download_directory(home, "XDG_DOWNLOAD_DIR=\"$HOME/\""), None);
        assert_eq!(download_directory(home, "XDG_DOWNLOAD_DIR=\"$(touch bad)\""), Some(home.join("Downloads")));
    }

    #[test]
    fn rejects_home_aliases_and_ancestors_without_rejecting_other_directories() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        let downloads = home.join("Downloads");
        let external = temp.path().join("external");
        fs::create_dir_all(&downloads).unwrap();
        fs::create_dir(&external).unwrap();
        let default_file = downloads.join("download.txt");
        let external_file = external.join("external.txt");
        File::create(&default_file).unwrap();
        File::create(&external_file).unwrap();

        for value in ["$HOME", "$HOME/Downloads/..", "$HOME/..", "/"] {
            let config = format!(r#"XDG_DOWNLOAD_DIR="{value}""#);
            assert!(matches!(
                recent_user_download_files(&home, &config, 5),
                Err(Error::Io(io::ErrorKind::NotFound))
            ));
        }
        assert_eq!(recent_user_download_files(&home, "", 5).unwrap(), [default_file]);
        let ext = format!(r#"XDG_DOWNLOAD_DIR="{}""#, external.display());
        assert_eq!(recent_user_download_files(&home, &ext, 5).unwrap(), [external_file]);
        assert!(matches!(
            recent_user_download_files(&home, r#"XDG_DOWNLOAD_DIR="$HOME/missing""#, 5),
            Err(Error::Io(io::ErrorKind::NotFound))
        ));
    }

    #[test]
    fn returns_only_recent_regular_files_with_stable_ties() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        for (name, time) in [
            ("older.txt", 1), ("b.txt", 2), ("a.txt", 2), ("now.txt", 3),
            ("ongoing.PART", 4), ("chrome.crdownload", 4), (".hidden", 4),
        ] {
            File::create(dir.join(name)).unwrap()
                .set_modified(UNIX_EPOCH + Duration::from_secs(time)).unwrap();
        }
        fs::create_dir(dir.join("nested")).unwrap();
        std::os::unix::fs::symlink(dir.join("now.txt"), dir.join("link.txt")).unwrap();
        assert_eq!(recent_download_files(dir, 3).unwrap(), ["now.txt", "a.txt", "b.txt"].map(|p| dir.join(p)));
        assert!(recent_download_files(&dir.join("nested"), 5).unwrap().is_empty());
        assert!(matches!(recent_download_files(&dir.join("missing"), 5), Err(Error::Io(io::ErrorKind::NotFound))));
    }
}
