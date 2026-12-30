//! The service selects the concrete setup, review plan and execution report.
//! Neither the transport nor its client interprets provider or consent policy.
use neuzot_translation::BrowserContext;
use serde::{Deserialize, Serialize};
use std::os::{fd::AsRawFd, unix::net::UnixStream};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft<Setup> {
    pub source: String,
    pub mode: String,
    pub target: String,
    pub tone: String,
    pub alt: bool,
    pub use_glossary: bool,
    pub wiki_context: String,
    pub browser_context: Option<Box<BrowserContext>>,
    pub setup: Setup,
}

#[derive(Serialize, Deserialize)]
pub enum Frame<Plan, Setup, Report> {
    Ready { plan: Box<Plan>, ticket: u64 },
    Accepted { remembered: Option<Box<Setup>>, deep: bool },
    Chunk(String),
    Done { ok: bool, err: Option<String>, report: Report },
}

#[derive(Serialize, Deserialize)]
pub struct Approve {
    pub ticket: u64,
    pub remember: bool,
}

/// Between frames a peer should be waiting for our next message. EOF, a
/// second decision or any unsolicited data retires this operation only.
pub fn peer_waiting(stream: &UnixStream) -> bool {
    let mut fd = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLIN | libc::POLLRDHUP,
        revents: 0,
    };
    // SAFETY: fd references one live descriptor for this nonblocking poll.
    unsafe { libc::poll(&mut fd, 1, 0) == 0 }
}
