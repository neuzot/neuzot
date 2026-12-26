//! Local Mouse ↔ PingDial protocol. Only handshake and discovery may block.
//! Fixed-size frames bound both memory and work. Discard the connection after
//! any error, including a partial write: a truncated command never dispatches.
use std::{
    env, fs,
    io::{self, ErrorKind, Read, Write},
    os::{
        fd::{AsFd, BorrowedFd},
        unix::{
            fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::PathBuf,
    time::Duration,
};

use rustix::{
    net::sockopt::socket_peercred,
    process::geteuid,
    time::{ClockId, clock_gettime},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Message {
    Prepare {
        id: u64,
        pressed_at_ns: u128,
    },
    Open {
        id: u64,
        dx: f32,
        dy: f32,
        recognized_ns: u64,
    },
    Move {
        id: u64,
        dx: f32,
        dy: f32,
    },
    Release {
        id: u64,
        before_hold: bool,
    },
    Commit {
        id: u64,
    },
    Abort {
        id: u64,
    },
    Shown {
        id: u64,
    },
    Native {
        id: u64,
    },
    Selected {
        id: u64,
    },
    Cancel {
        id: u64,
    },
}

impl Message {
    pub fn id(self) -> u64 {
        use Message::*;
        match self {
            Prepare { id, .. }
            | Open { id, .. }
            | Move { id, .. }
            | Release { id, .. }
            | Commit { id }
            | Abort { id }
            | Shown { id }
            | Native { id }
            | Selected { id }
            | Cancel { id } => id,
        }
    }
}

pub fn monotonic_ns() -> u64 {
    let t = clock_gettime(ClockId::Monotonic);
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

// Both services use the same private runtime directory and Wayland socket.
// The inode changes when the display is replaced, even if its name is reused.
struct Endpoint {
    path: PathBuf,
    hello: [u8; 24],
}

impl Endpoint {
    fn current() -> io::Result<Self> {
        let runtime = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").ok_or(ErrorKind::NotFound)?);
        let dir = runtime.symlink_metadata()?;
        if !runtime.is_absolute()
            || !dir.is_dir()
            || dir.uid() != geteuid().as_raw()
            || dir.mode() & 0o077 != 0
        {
            return Err(ErrorKind::PermissionDenied.into());
        }
        let display = env::var_os("WAYLAND_DISPLAY").unwrap_or_else(|| "wayland-0".into());
        let meta = runtime.join(&display).metadata()?;
        if !meta.file_type().is_socket() || meta.uid() != geteuid().as_raw() {
            return Err(ErrorKind::PermissionDenied.into());
        }
        let mut hello = [0; 24];
        hello[..8].copy_from_slice(b"NZDIAL01");
        hello[8..16].copy_from_slice(&meta.dev().to_le_bytes());
        hello[16..].copy_from_slice(&meta.ino().to_le_bytes());
        let name = display.to_string_lossy().replace('/', "_");
        Ok(Self {
            path: runtime.join(format!("neuzot-pingdial-{name}.sock")),
            hello,
        })
    }

    fn verify(&self, mut socket: UnixStream, server: bool) -> io::Result<Link> {
        if socket_peercred(&socket)?.uid != geteuid() {
            return Err(ErrorKind::PermissionDenied.into());
        }
        let limit = Some(Duration::from_millis(250));
        socket.set_read_timeout(limit)?;
        socket.set_write_timeout(limit)?;
        if !server {
            socket.write_all(&self.hello)?;
        }
        let mut peer = [0; 24];
        socket.read_exact(&mut peer)?;
        if peer != self.hello {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "different display or dial protocol",
            ));
        }
        if server {
            socket.write_all(&self.hello)?;
        }
        Link::new(socket)
    }
}

pub struct Server {
    endpoint: Endpoint,
    listener: UnixListener,
    _lock: fs::File,
}

impl AsFd for Server {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.listener.as_fd()
    }
}

impl Server {
    pub fn bind() -> io::Result<Self> {
        let endpoint = Endpoint::current()?;
        let lock = fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(endpoint.path.with_extension("lock"))?;
        lock.try_lock()?;
        match endpoint.path.symlink_metadata() {
            Ok(meta) if meta.file_type().is_socket() && meta.uid() == geteuid().as_raw() => {
                fs::remove_file(&endpoint.path)?
            }
            Ok(_) => return Err(ErrorKind::AlreadyExists.into()),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let listener = UnixListener::bind(&endpoint.path)?;
        Ok(Self {
            endpoint,
            listener,
            _lock: lock,
        })
    }

    pub fn accept(&self) -> io::Result<Link> {
        let (socket, _) = self.listener.accept()?;
        self.endpoint.verify(socket, true)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.endpoint.path);
    }
}

const FRAME: usize = 160;
pub struct Link {
    socket: UnixStream,
    frame: [u8; FRAME],
    filled: usize,
}

impl AsFd for Link {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.socket.as_fd()
    }
}

impl Link {
    fn new(socket: UnixStream) -> io::Result<Self> {
        socket.set_nonblocking(true)?;
        Ok(Self {
            socket,
            frame: [0; FRAME],
            filled: 0,
        })
    }

    pub fn pair() -> io::Result<(Self, Self)> {
        let (a, b) = UnixStream::pair()?;
        Ok((Self::new(a)?, Self::new(b)?))
    }

    pub fn connect() -> io::Result<Self> {
        let endpoint = Endpoint::current()?;
        endpoint.verify(UnixStream::connect(&endpoint.path)?, false)
    }

    pub fn send(&mut self, msg: Message) -> io::Result<()> {
        let mut bytes = [b' '; FRAME];
        serde_json::to_writer(&mut bytes[..], &msg)?;
        if self.socket.write(&bytes)? != FRAME {
            return Err(ErrorKind::WriteZero.into());
        }
        Ok(())
    }

    pub fn recv(&mut self) -> io::Result<Option<Message>> {
        while self.filled < FRAME {
            match self.socket.read(&mut self.frame[self.filled..]) {
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.filled += n,
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(None),
                Err(e) => return Err(e),
            }
        }
        self.filled = 0;
        let msg: Message = serde_json::from_slice(&self.frame)?;
        if msg.id() == 0 {
            return Err(ErrorKind::InvalidData.into());
        }
        Ok(Some(msg))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncated_frame_cannot_commit() {
        let (mut a, mut b) = Link::pair().unwrap();
        a.socket.write_all(br#"{"Commit":{"id":1}}"#).unwrap();
        assert_eq!(b.recv().unwrap(), None);
        drop(a);
        assert_eq!(b.recv().unwrap_err().kind(), ErrorKind::UnexpectedEof);
    }

    #[test]
    fn mismatched_display_or_version_is_rejected() {
        for index in [0, 8, 16] {
            let endpoint = Endpoint {
                path: PathBuf::new(),
                hello: [0; 24],
            };
            let (mut a, b) = UnixStream::pair().unwrap();
            let mut hello = endpoint.hello;
            hello[index] = 1;
            a.write_all(&hello).unwrap();
            assert!(
                matches!(endpoint.verify(b, true), Err(e) if e.kind() == ErrorKind::InvalidData)
            );
        }
    }
}
