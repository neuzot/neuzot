//! Drawer IPC migration. Explicit overrides never contact the desktop socket.
use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::{self, ErrorKind};
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

pub struct Endpoint {
    primary: PathBuf,
    legacy: Option<PathBuf>,
}

pub fn endpoint() -> Endpoint {
    resolve(
        &crate::paths::runtime_dir(),
        env::var_os("NEUZOT_DRAWER_SOCK"),
        env::var_os("RICE_SHELL_SOCK"),
    )
}

fn resolve(dir: &Path, current: Option<OsString>, old: Option<OsString>) -> Endpoint {
    if let Some(path) = [current, old].into_iter().flatten().find(|s| !s.is_empty()) {
        return Endpoint {
            primary: path.into(),
            legacy: None,
        };
    }
    Endpoint {
        primary: dir.join("neuzot-drawer.sock"),
        legacy: Some(dir.join("rice-shell.sock")),
    }
}

impl Endpoint {
    pub fn path(&self) -> &Path {
        &self.primary
    }

    pub fn connect(&self) -> io::Result<UnixStream> {
        match UnixStream::connect(&self.primary) {
            Err(e)
                if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused)
                    && let Some(old) = &self.legacy =>
            {
                UnixStream::connect(old)
            }
            result => result,
        }
    }

    pub fn bind(self) -> io::Result<(UnixListener, SocketGuard)> {
        for path in std::iter::once(&self.primary).chain(self.legacy.iter()) {
            match fs::symlink_metadata(path) {
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
                Ok(meta)
                    if !meta.file_type().is_socket()
                        || meta.uid() != unsafe { libc::geteuid() } =>
                {
                    return Err(io::Error::new(
                        ErrorKind::AlreadyExists,
                        path.display().to_string(),
                    ));
                }
                Ok(_) => {}
            }
            match UnixStream::connect(path) {
                Err(e) if e.kind() == ErrorKind::ConnectionRefused => fs::remove_file(path)?,
                Err(e) => return Err(e),
                Ok(_) => {
                    return Err(io::Error::new(
                        ErrorKind::AddrInUse,
                        path.display().to_string(),
                    ));
                }
            }
        }
        let listener = UnixListener::bind(&self.primary)?;
        let guard = SocketGuard {
            id: identity(&self.primary)?,
            endpoint: self,
        };
        let path = &guard.endpoint.primary;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        // Both names address the same listener during rolling upgrades.
        if let Some(old) = &guard.endpoint.legacy {
            fs::hard_link(path, old)?;
        }
        Ok((listener, guard))
    }
}

fn identity(path: &Path) -> io::Result<(u64, u64)> {
    let meta = fs::symlink_metadata(path)?;
    Ok((meta.dev(), meta.ino()))
}

pub struct SocketGuard {
    endpoint: Endpoint,
    id: (u64, u64),
}

impl Drop for SocketGuard {
    fn drop(&mut self) {
        for path in self
            .endpoint
            .legacy
            .iter()
            .chain(std::iter::once(&self.endpoint.primary))
        {
            if identity(path).ok() == Some(self.id) {
                let _ = fs::remove_file(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_are_isolated() {
        let dir = Path::new("/run/example");
        for (new, old, expected) in [("new", "old", "new"), ("", "old", "old")] {
            let ep = resolve(dir, Some(new.into()), Some(old.into()));
            assert_eq!(ep.path(), Path::new(expected));
            assert!(ep.legacy.is_none());
        }
        let ep = resolve(dir, None, None);
        assert_eq!(ep.path(), dir.join("neuzot-drawer.sock"));
        assert_eq!(ep.legacy, Some(dir.join("rice-shell.sock")));
    }

    #[test]
    fn rolling_upgrade_and_replacement() -> io::Result<()> {
        let dir = env::temp_dir().join(format!("nz-drawer-test-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let ep = || resolve(&dir, None, None);
        let old = dir.join("rice-shell.sock");
        let new = dir.join("neuzot-drawer.sock");
        let previous = UnixListener::bind(&old)?;
        ep().connect()?;
        assert!(matches!(ep().bind(), Err(e) if e.kind() == ErrorKind::AddrInUse));
        drop(previous);
        let (_listener, guard) = ep().bind()?;
        assert_eq!(identity(&new)?, identity(&old)?);
        assert_eq!(fs::metadata(&new)?.mode() & 0o777, 0o600);
        UnixStream::connect(&old)?;
        ep().connect()?;
        fs::remove_file(&new)?;
        let replacement = UnixListener::bind(&new)?;
        drop(guard);
        assert!(!old.exists());
        UnixStream::connect(&new)?;
        drop(replacement);
        fs::remove_file(&new)?;
        fs::write(&new, b"keep")?;
        assert!(ep().bind().is_err());
        assert_eq!(fs::read(&new)?, b"keep");
        fs::remove_file(new)?;
        fs::remove_dir(dir)
    }
}
