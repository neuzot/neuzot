use std::{
    io::{self, Read, Write},
    net::Shutdown,
    os::{
        fd::{AsFd, BorrowedFd, FromRawFd},
        unix::net::UnixStream,
    },
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};

use neuzot_shell_common::keyhub::credentials;
use rustix::{
    event::{PollFd, PollFlags, poll},
    io::Errno,
    net::{AddressFamily, RecvFlags, SocketType, recv, sockopt},
};
use zeroize::Zeroizing;

use super::protocol::MAX_REQUEST_BYTES;

pub fn verify_peer_socket(
    fd: BorrowedFd<'_>,
    matches_sibling: impl FnOnce(u32) -> io::Result<bool>,
) -> io::Result<()> {
    let domain = sockopt::socket_domain(fd).map_err(|_| io::ErrorKind::PermissionDenied)?;
    if domain != AddressFamily::UNIX {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let kind = sockopt::socket_type(fd).map_err(|_| io::ErrorKind::PermissionDenied)?;
    if kind != SocketType::STREAM {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let peer = sockopt::socket_peercred(fd).map_err(|_| io::ErrorKind::PermissionDenied)?;
    if peer.uid != rustix::process::geteuid() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let pid = peer.pid.as_raw_pid();
    if pid <= 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if !matches_sibling(pid as u32)? {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

/// Reads exactly one LF-terminated line (at most `MAX_REQUEST_BYTES` including
/// LF) without waiting for EOF and without consuming bytes past the LF.
pub fn read_request_line(stream: &mut UnixStream) -> io::Result<Zeroizing<Vec<u8>>> {
    let mut out = Zeroizing::new(Vec::with_capacity(256));
    let mut peek = Zeroizing::new([0u8; 4096]);

    loop {
        let remaining = MAX_REQUEST_BYTES.saturating_sub(out.len());
        if remaining == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let want = remaining.min(peek.len());
        let peeked = match recv(stream.as_fd(), &mut peek[..want], RecvFlags::PEEK) {
            Ok((n, _)) => n,
            Err(Errno::INTR) => continue,
            Err(err) => return Err(io::Error::from_raw_os_error(err.raw_os_error())),
        };
        if peeked == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }

        if let Some(pos) = peek[..peeked].iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            let start = out.len();
            out.resize(start + take, 0);
            stream.read_exact(&mut out[start..])?;
            return Ok(out);
        }

        if out.len() + peeked >= MAX_REQUEST_BYTES {
            return Err(io::ErrorKind::InvalidData.into());
        }

        let start = out.len();
        out.resize(start + peeked, 0);
        stream.read_exact(&mut out[start..])?;
    }
}

pub fn write_response_line(stream: &mut UnixStream, bytes: &[u8]) -> io::Result<()> {
    stream.write_all(bytes)?;
    stream.flush()?;
    let _ = stream.shutdown(Shutdown::Write);
    Ok(())
}

/// Single owner binding the prompt process lifetime to fd 0's connected
/// sibling `neuzot-keyhub` socketpair.
pub struct PeerSession {
    stream: UnixStream,
    watcher: Option<HangupWatcher>,
    peer_closed: Arc<AtomicBool>,
}

impl PeerSession {
    /// Verifies fd 0 against `SO_PEERCRED` and sibling `neuzot-keyhub`
    /// executable identity (no fallback) and takes ownership of the socket.
    pub fn from_verified_stdin() -> io::Result<Self> {
        // SAFETY: fd 0 is validated as AF_UNIX SOCK_STREAM before ownership.
        let borrowed = unsafe { BorrowedFd::borrow_raw(0) };
        verify_peer_socket(borrowed, |pid| {
            credentials::peer_matches(pid, "neuzot-keyhub")
        })?;
        // SAFETY: fd 0 is the exclusive connected IPC socketpair for this binary.
        let stream = unsafe { UnixStream::from_raw_fd(0) };
        Ok(Self::from_stream(stream))
    }

    pub fn from_stream(stream: UnixStream) -> Self {
        Self {
            stream,
            watcher: None,
            peer_closed: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn read_request(&mut self) -> io::Result<Zeroizing<Vec<u8>>> {
        read_request_line(&mut self.stream)
    }

    pub fn start_watching(&mut self, on_hangup: impl FnOnce() + Send + 'static) -> io::Result<()> {
        let watcher = HangupWatcher::spawn(&self.stream, Arc::clone(&self.peer_closed), on_hangup)?;
        self.watcher = Some(watcher);
        Ok(())
    }

    pub fn peer_closed_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.peer_closed)
    }

    pub fn is_peer_closed(&self) -> bool {
        self.peer_closed.load(Ordering::SeqCst)
    }

    pub fn stop_watching(&mut self) {
        self.watcher.take();
    }

    pub fn send_response(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.stop_watching();
        if self.is_peer_closed() {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        write_response_line(&mut self.stream, bytes)
    }
}

struct HangupWatcher {
    stop_tx: Option<UnixStream>,
    handle: Option<JoinHandle<()>>,
}

impl HangupWatcher {
    fn spawn(
        stream: &UnixStream,
        peer_closed: Arc<AtomicBool>,
        on_hangup: impl FnOnce() + Send + 'static,
    ) -> io::Result<Self> {
        let sock = stream.try_clone()?;
        let (stop_tx, stop_rx) = UnixStream::pair()?;

        let handle = thread::Builder::new()
            .name("keyhub-prompt-hangup".into())
            .spawn(move || {
                watch_loop(sock, stop_rx, peer_closed, on_hangup);
            })?;

        Ok(Self {
            stop_tx: Some(stop_tx),
            handle: Some(handle),
        })
    }
}

impl Drop for HangupWatcher {
    fn drop(&mut self) {
        self.stop_tx.take();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn watch_loop(
    sock: UnixStream,
    stop_rx: UnixStream,
    peer_closed: Arc<AtomicBool>,
    on_hangup: impl FnOnce(),
) {
    let mut byte = [0u8; 1];
    loop {
        let mut fds = [
            PollFd::new(
                &sock,
                PollFlags::IN | PollFlags::HUP | PollFlags::ERR | PollFlags::RDHUP,
            ),
            PollFd::new(&stop_rx, PollFlags::IN | PollFlags::HUP | PollFlags::ERR),
        ];
        match poll(&mut fds, None) {
            Ok(_) => {}
            Err(Errno::INTR) => continue,
            Err(_) => {
                peer_closed.store(true, Ordering::SeqCst);
                on_hangup();
                return;
            }
        }
        if !fds[1].revents().is_empty() {
            return;
        }
        let revents = fds[0].revents();
        if revents.contains(PollFlags::HUP)
            || revents.contains(PollFlags::ERR)
            || revents.contains(PollFlags::RDHUP)
        {
            peer_closed.store(true, Ordering::SeqCst);
            on_hangup();
            return;
        }
        if revents.contains(PollFlags::IN) {
            match recv(sock.as_fd(), &mut byte, RecvFlags::PEEK) {
                Ok((0, _)) | Err(_) | Ok((_, _)) => {
                    // Peer either closed write half or sent unexpected data after
                    // the single request line; terminate promptly without spinning.
                    peer_closed.store(true, Ordering::SeqCst);
                    on_hangup();
                    return;
                }
            }
        }
    }
}
