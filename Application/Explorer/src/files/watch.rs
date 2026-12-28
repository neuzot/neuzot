//! Explorer registers the watch. Clients only drain an opaque, nonblocking
//! invalidation FD and discard it together with the corresponding listing.
#[cfg(feature = "service")]
use super::DirectoryWatch;
#[cfg(feature = "service")]
use std::{ffi::OsString, io, os::{fd::OwnedFd, unix::ffi::OsStringExt}};
use std::{
    fs::File,
    io::Read,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

#[cfg(feature = "service")]
pub fn subscribe(path: Vec<u8>) -> io::Result<OwnedFd> {
    if path.first() != Some(&b'/') || path.len() > 4096 || path.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut watch = DirectoryWatch::default();
    watch.arm(&PathBuf::from(OsString::from_vec(path)));
    watch.as_fd().ok_or(io::ErrorKind::Unsupported)?.try_clone_to_owned()
}

pub struct Subscription {
    pub path: PathBuf,
    events: Option<File>,
}

impl Subscription {
    pub fn request(path: &Path) -> Self {
        let events = crate::transport::watch(path.as_os_str().as_bytes().to_vec()).ok().map(File::from);
        Self { path: path.to_owned(), events }
    }

    pub fn changed(&mut self) -> bool {
        self.events.as_mut().is_some_and(|fd| matches!(fd.read(&mut [0; 512]), Ok(n) if n > 0))
    }
}
