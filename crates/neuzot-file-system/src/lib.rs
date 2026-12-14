//! Filesystem operations for native file browsers. Call from an I/O worker.
//! Keep native paths through every operation. Display names are never reparsed.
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

    /// List one level, including dotfiles so toggling visibility never requires I/O.
    pub fn read(path: &Path) -> Result<(Self, Vec<Entry>), Error> {
        let path = std::path::absolute(path)?;
        let meta = fs::metadata(&path)?;
        let mut entries = Vec::new();
        for row in fs::read_dir(&path)? {
            let row = row?;
            let meta = match row.metadata() {
                Ok(meta) => meta,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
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
            entries.push(Entry {
                path: row.path(),
                stamp: stamp(&meta),
                kind,
                link,
                size: resolved.len(),
                folded: row.file_name().to_string_lossy().to_lowercase(),
            });
        }
        entries.sort_unstable_by(|a, b| {
            (a.kind != Kind::Folder, &a.folded, &a.path).cmp(&(
                b.kind != Kind::Folder,
                &b.folded,
                &b.path,
            ))
        });
        Ok((
            Self {
                path,
                identity: (meta.dev(), meta.ino()),
            },
            entries,
        ))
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
