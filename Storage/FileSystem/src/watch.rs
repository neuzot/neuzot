use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

/// A hint to re-read the visible directory, never a second list of files.
/// Dropping the descriptor also discards events from the previous location.
#[derive(Debug, Default)]
pub struct DirectoryWatch {
    path: PathBuf,
    fd: Option<OwnedFd>,
}

impl DirectoryWatch {
    pub fn sync(&mut self, dir: &Path) {
        if self.path != dir {
            self.arm(dir);
        }
    }

    /// Re-arm before a scan even at the same path. The directory itself may
    /// have been replaced. Manual refresh remains usable without inotify.
    pub fn arm(&mut self, dir: &Path) {
        self.path = dir.to_owned();
        self.fd = Self::open(dir).ok();
    }

    fn open(dir: &Path) -> rustix::io::Result<OwnedFd> {
        let fd = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
        let flags = WatchFlags::ONLYDIR
            | WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::MOVE
            | WatchFlags::DELETE_SELF
            | WatchFlags::MOVE_SELF;
        inotify::add_watch(&fd, dir, flags)?;
        Ok(fd)
    }

    pub fn as_fd(&self) -> Option<BorrowedFd<'_>> {
        self.fd.as_ref().map(AsFd::as_fd)
    }

    pub fn take_changed(&self) -> bool {
        let Some(fd) = self.as_fd() else { return false };
        // One event (including overflow) invalidates the whole listing.
        let mut events = [0u8; 512];
        matches!(rustix::io::read(fd, &mut events[..]), Ok(n) if n != 0)
    }
}
