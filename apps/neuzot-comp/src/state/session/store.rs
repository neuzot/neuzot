//! One writer per profile. Keep disk I/O off the compositor's frame loop.
use super::Snapshot;
use smithay::reexports::rustix::{fs::OFlags, process::getuid};
use std::{
    env,
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::Duration,
};
use tracing::warn;

const MAX_BYTES: u64 = 256 * 1024;

struct Store {
    dir: PathBuf,
    _lock: File,
}

fn private_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
        .open(path)
}

impl Store {
    fn open(dir: PathBuf) -> io::Result<Self> {
        DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        let meta = dir.symlink_metadata()?;
        if !meta.is_dir() || meta.uid() != getuid().as_raw() || meta.mode() & 0o077 != 0 {
            return Err(io::Error::other(
                "session directory must be private and owned by this user",
            ));
        }
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
            .open(dir.join("writer.lock"))?;
        lock.try_lock()
            .map_err(|_| io::Error::other("another session owns the checkpoint"))?;
        Ok(Self { dir, _lock: lock })
    }

    fn load(&self) -> io::Result<Option<Snapshot>> {
        let file = match private_file(&self.dir.join("last.json")) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        };
        let meta = file.metadata()?;
        if !meta.is_file() || meta.uid() != getuid().as_raw() || meta.mode() & 0o077 != 0 {
            return Err(io::Error::other("unsafe session checkpoint"));
        }
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "oversized session checkpoint",
            ));
        }
        let snapshot: Snapshot = serde_json::from_slice(&bytes)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        snapshot
            .validate()
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        Ok(Some(snapshot))
    }

    fn recover(&self) -> io::Result<Option<Snapshot>> {
        match self.load() {
            Err(err) if err.kind() == io::ErrorKind::InvalidData => {
                // Keep malformed data for diagnosis. Permission errors, links
                // and read failures instead leave the profile untouched.
                let nonce = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos();
                let name = format!("rejected-{nonce}.json");
                fs::rename(self.dir.join("last.json"), self.dir.join(&name))?;
                warn!(%name, "Invalid session checkpoint preserved, starting fresh");
                Ok(None)
            }
            result => result,
        }
    }

    fn save(&self, snapshot: &Snapshot) -> io::Result<()> {
        snapshot.validate()?;
        let bytes = serde_json::to_vec(snapshot)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(io::Error::other("oversized session checkpoint"));
        }
        // After a crash the scratch file is disposable. Never open it in place.
        let tmp = self.dir.join(".writing");
        match fs::remove_file(&tmp) {
            Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
            _ => {}
        }
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&tmp, self.dir.join("last.json"))?;
        File::open(&self.dir)?.sync_all()
    }
}

pub(super) struct Writer {
    tx: Sender<Snapshot>,
    result: Receiver<bool>,
    writing: bool,
    pub failed: bool,
}

impl Writer {
    pub fn open() -> io::Result<(Self, Option<Snapshot>)> {
        let root = env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| {
                env::var_os("HOME")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .map(|p| p.join(".local/state"))
            })
            .ok_or_else(|| io::Error::other("missing session state directory"))?;
        Self::start(Store::open(root.join("neuzot/session"))?)
    }

    fn start(store: Store) -> io::Result<(Self, Option<Snapshot>)> {
        let initial = store.recover()?;
        let mut saved = initial.clone();
        let (tx, rx) = mpsc::channel();
        let (done, result) = mpsc::channel();
        thread::Builder::new()
            .name("session-checkpoint".into())
            .spawn(move || {
                while let Ok(next) = rx.recv() {
                    let ok = if saved.as_ref() == Some(&next) {
                        true
                    } else if let Err(err) = store.save(&next) {
                        warn!(%err, "Could not update session checkpoint");
                        false
                    } else {
                        saved = Some(next);
                        true
                    };
                    if done.send(ok).is_err() {
                        break;
                    }
                }
            })?;
        Ok((
            Self {
                tx,
                result,
                writing: false,
                failed: false,
            },
            initial,
        ))
    }

    // At most one outstanding sample plus the final logout state. Never wait
    // for a slow home directory while dispatching clients or rendering.
    pub fn ready(&mut self) -> bool {
        if self.writing {
            match self.result.try_recv() {
                Ok(ok) => self.failed = !ok,
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(_) => self.failed = true,
            }
            self.writing = false;
        }
        true
    }

    pub fn submit(&mut self, snapshot: Snapshot) {
        self.writing = self.tx.send(snapshot).is_ok();
        if !self.writing {
            self.failed = true;
        }
    }

    pub fn finish(self, snapshot: Snapshot) {
        let count = 1 + usize::from(self.writing);
        if self.tx.send(snapshot).is_err() || !self.confirm_final(count, Duration::from_secs(1)) {
            warn!("Could not confirm the final session checkpoint");
        }
    }

    fn confirm_final(&self, count: usize, timeout: Duration) -> bool {
        let mut confirmed = false;
        for _ in 0..count {
            let Ok(ok) = self.result.recv_timeout(timeout) else {
                return false;
            };
            confirmed = ok;
        }
        confirmed
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{example, PrivateDir};
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn exclusive_atomic_private_writes_and_invalid_replacement() {
        let dir = PrivateDir::new();
        let store = Store::open(dir.0.clone()).unwrap();
        assert!(Store::open(dir.0.clone()).is_err());
        assert!(store.load().unwrap().is_none());
        let mut s = example();
        store.save(&s).unwrap();
        let path = dir.0.join("last.json");
        let old = path.metadata().unwrap();
        assert_eq!(old.mode() & 0o777, 0o600);
        let scratch = dir.0.join(".writing");
        fs::write(&scratch, "{").unwrap();
        assert_eq!(store.load().unwrap(), Some(s.clone()));
        let mut invalid = s.clone();
        invalid.active_workspace = 0;
        assert!(store.save(&invalid).is_err());
        assert_eq!(store.load().unwrap(), Some(s.clone()));
        s.active_workspace = 7;
        store.save(&s).unwrap();
        assert_ne!(old.ino(), path.metadata().unwrap().ino());
        assert_eq!(store.load().unwrap(), Some(s));
        assert!(!scratch.exists());
    }

    #[test]
    fn rejects_corrupt_oversized_shared_or_symlinked_files() {
        let dir = PrivateDir::new();
        let store = Store::open(dir.0.clone()).unwrap();
        let path = dir.0.join("last.json");
        store.save(&example()).unwrap();
        let private = dir.0.join("other");
        fs::rename(&path, &private).unwrap();
        symlink(&private, &path).unwrap();
        assert!(store.load().is_err());
        fs::remove_file(&path).unwrap();
        fs::rename(&private, &path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(store.load().is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&path, "{").unwrap();
        assert!(store.load().is_err());
        File::create(&path).unwrap().set_len(MAX_BYTES + 1).unwrap();
        assert!(store.load().is_err());
        drop(store);
        fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(Store::open(dir.0.clone()).is_err());
    }

    #[test]
    fn corrupt_data_is_preserved_and_future_checkpoints_are_enabled() {
        let dir = PrivateDir::new();
        let store = Store::open(dir.0.clone()).unwrap();
        store.save(&example()).unwrap();
        fs::write(dir.0.join("last.json"), b"{bad").unwrap();
        assert!(store.recover().unwrap().is_none());
        let rejected = fs::read_dir(&dir.0)
            .unwrap()
            .flatten()
            .find(|e| e.file_name().as_encoded_bytes().starts_with(b"rejected-"))
            .unwrap();
        assert_eq!(fs::read(rejected.path()).unwrap(), b"{bad");
        store.save(&example()).unwrap();
        assert_eq!(store.recover().unwrap(), Some(example()));
    }

    #[test]
    fn an_earlier_success_never_confirms_the_final_save() {
        let (done, result) = mpsc::channel();
        let writer = Writer {
            tx: mpsc::channel().0,
            result,
            writing: true,
            failed: false,
        };
        done.send(true).unwrap();
        assert!(!writer.confirm_final(2, Duration::ZERO));
        done.send(true).unwrap();
        done.send(false).unwrap();
        assert!(!writer.confirm_final(2, Duration::ZERO));
        done.send(false).unwrap();
        done.send(true).unwrap();
        assert!(writer.confirm_final(2, Duration::ZERO));
    }

    #[test]
    fn logout_flushes_the_newest_layout_behind_an_inflight_write() {
        let dir = PrivateDir::new();
        let (mut writer, initial) = Writer::start(Store::open(dir.0.clone()).unwrap()).unwrap();
        assert!(initial.is_none());
        let mut s = example();
        writer.submit(s.clone());
        s.active_workspace = 9;
        writer.finish(s.clone());
        let actual: Snapshot =
            serde_json::from_slice(&fs::read(dir.0.join("last.json")).unwrap()).unwrap();
        assert_eq!(actual, s);
    }
}
