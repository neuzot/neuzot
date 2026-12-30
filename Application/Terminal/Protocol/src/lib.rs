//! Private, versioned terminal transport. No escape sequences or commands are
//! accepted by the desktop's general IPC endpoint.
pub mod input;
pub mod view;

use nanoserde::{DeBin, SerBin};
use std::{
    env,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    os::{fd::AsRawFd, linux::net::SocketAddrExt, unix::net::SocketAddr},
};

pub const MAX_SESSIONS: usize = 5;
pub const MAX_INPUT: usize = 4 * 1024 * 1024;
const MAX_PACKET: usize = 8 * 1024 * 1024;

pub fn address() -> io::Result<SocketAddr> {
    // Abstract sockets disappear with the listener. Keep explicitly isolated
    // Drawer instances out of the user's normal session namespace.
    let mut scope = DefaultHasher::new();
    env::var_os("XDG_SESSION_ID").hash(&mut scope);
    ["NEUZOT_DRAWER_SOCK", "RICE_SHELL_SOCK"].into_iter()
        .filter_map(env::var_os)
        .find(|value| !value.is_empty())
        .hash(&mut scope);
    let uid = unsafe { libc::geteuid() };
    SocketAddr::from_abstract_name(format!("neuzot-terminal-v2-{uid}-{:x}", scope.finish()))
}

pub fn check_peer(socket: &impl AsRawFd) -> io::Result<()> {
    // Abstract sockets have no filesystem permissions. Authenticate both ends
    // before exchanging input, clipboard data or screen contents.
    let mut peer = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the descriptor is borrowed, and peer is a writable ucred.
    let status = unsafe {
        libc::getsockopt(socket.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED,
            (&mut peer as *mut libc::ucred).cast(), &mut len)
    };
    if status < 0 {
        return Err(io::Error::last_os_error());
    }
    if len as usize != size_of::<libc::ucred>() || peer.uid != unsafe { libc::geteuid() } {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

#[derive(SerBin, DeBin)]
pub enum Action {
    Attach,
    New(Vec<u8>), // raw Unix working directory, empty for HOME
    Select,
    Close,
    Restart,
    Resize,
    Input(Vec<u8>),
    Paste(Vec<u8>),
    Scroll(i32),
    Latest,
    Detach,
    /// Query the selected PTY without advancing the view epoch.
    Probe(u64),
}

#[derive(SerBin, DeBin)]
pub struct Request {
    pub epoch: u64,
    pub id: u64,
    pub cols: u16,
    pub rows: u16,
    pub action: Action,
}

#[derive(SerBin, DeBin)]
pub enum Event {
    Reply(u64, bool, Frame),
    Output(u64, Frame),
    Clipboard(u64, u64, String),
    Sensitive(u64, u64, bool), // request epoch, probe nonce, sensitive
}

#[derive(Debug, Clone, PartialEq, Eq, SerBin, DeBin)]
pub struct Tab {
    pub id: u64,
    pub title: String,
    pub alive: bool,
}

#[derive(Default, SerBin, DeBin)]
pub struct Frame {
    pub tabs: Vec<Tab>,
    pub selected: u64,
    pub sensitive: bool,
    pub cols: u16,
    pub rows: u16,
    pub cursor_row: u16,
    pub cursor_col: u16,
    pub cursor_visible: bool,
    pub alt_screen: bool,
    pub app_cursor: bool,
    pub mouse_reporting: bool,
    pub mouse_drag: bool,
    pub scrollback: u32,
    pub lines: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq, Eq, SerBin, DeBin)]
pub struct Row {
    pub runs: Vec<TermCellRun>,
    pub text_span: Option<(u16, u16)>,
    pub wrapped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, SerBin, DeBin)]
pub struct TermCellRun {
    pub text: String,
    pub fg: [u8; 3],
    pub bg: Option<[u8; 3]>,
    pub bold: bool,
    pub is_wide: bool,
    pub start_col: u16,
    pub width_cols: u16,
}

pub fn encode(value: &impl SerBin) -> io::Result<Vec<u8>> {
    let mut packet = vec![0; 4];
    value.ser_bin(&mut packet);
    let len = packet.len() - 4;
    if len > MAX_PACKET {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    packet[..4].copy_from_slice(&(len as u32).to_le_bytes());
    Ok(packet)
}

pub fn payload(header: [u8; 4]) -> io::Result<Vec<u8>> {
    let len = u32::from_le_bytes(header) as usize;
    if !(1..=MAX_PACKET).contains(&len) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(vec![0; len])
}

pub fn decode<T: DeBin>(bytes: &[u8]) -> io::Result<T> {
    T::deserialize_bin(bytes).map_err(|_| io::ErrorKind::InvalidData.into())
}
