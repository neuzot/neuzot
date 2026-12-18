use std::{
    collections::HashMap,
    io::{self, Write},
    os::{fd::OwnedFd, unix::net::UnixStream},
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

use neuzot_proto::desktop::{FRAME_LIMIT as MAX_FRAME, Workspace};
use smithay::reexports::{
    calloop::{generic::Generic, Interest, Mode, PostAction, RegistrationToken},
    rustix::{
        event::{poll, PollFd, PollFlags, Timespec},
        net::{sockopt::socket_peercred, UCred},
        process::{pidfd_open, PidfdFlags},
    },
};

use crate::state::{ClientState, NeuzotCompState};

const MAX_WATCHERS: usize = 32;

// Only Wayland connections own the process lease. An IPC socket passed on to
// the Store cannot keep the lease alive or inherit a later connection's lease.
#[derive(Default)]
pub(crate) struct ClientLease(Mutex<Option<Arc<OwnedFd>>>);

impl ClientLease {
    pub(crate) fn disconnect(&self) {
        self.0.lock().unwrap().take();
    }
}

fn running(pidfd: &OwnedFd) -> bool {
    let mut fds = [PollFd::new(pidfd, PollFlags::IN)];
    matches!(poll(&mut fds, Some(&Timespec::default())), Ok(0))
}

type Frame = Arc<Vec<u8>>;

#[derive(Default)]
struct JsonLine(Vec<u8>);

impl Write for JsonLine {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() >= MAX_FRAME - self.0.len() {
            return Err(io::Error::other("desktop frame too large"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Desktop {
    clients: HashMap<UCred, Weak<OwnedFd>>,
    watchers: Vec<Watcher>,
    latest: Option<Frame>,
    dirty: bool,
    #[cfg(debug_assertions)]
    pub(super) snapshots: u64,
}

struct Watcher {
    process: Weak<OwnedFd>,
    stream: Arc<UnixStream>,
    token: RegistrationToken,
    output: Output,
}

#[derive(Default)]
struct Output {
    frame: Frame,
    position: usize,
    blocked_since: Option<Instant>,
}

impl Output {
    fn sent(&self, latest: &Frame) -> bool {
        Arc::ptr_eq(&self.frame, latest) && self.position == latest.len()
    }

    // Finish a partially written line before switching to the newest one.
    // Intermediate states never accumulate behind a slow reader.
    fn advance(&mut self, latest: &Frame, mut stream: impl Write) -> bool {
        if self.position == self.frame.len() {
            self.position = 0;
        }
        if self.position == 0 {
            self.frame = latest.clone();
        }
        match stream.write(&self.frame[self.position..]) {
            Ok(0) => false,
            Ok(n) => {
                self.position += n;
                self.blocked_since = None;
                true
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                self.blocked_since
                    .get_or_insert_with(Instant::now)
                    .elapsed()
                    < Duration::from_secs(5)
            }
            Err(e) => e.kind() == io::ErrorKind::Interrupted,
        }
    }
}

impl Desktop {
    pub(crate) fn changed(&mut self) {
        self.dirty = true;
    }

    fn register(&mut self, stream: &UnixStream) -> Option<Arc<OwnedFd>> {
        self.clients.retain(|_, client| client.strong_count() != 0);
        let peer = socket_peercred(stream).ok()?;
        if let Some(process) = self.clients.get(&peer).and_then(Weak::upgrade) {
            if running(&process) {
                return Some(process);
            }
        }
        let process = Arc::new(pidfd_open(peer.pid, PidfdFlags::empty()).ok()?);
        self.clients.insert(peer, Arc::downgrade(&process));
        Some(process)
    }

    fn publish(&mut self, workspace: &Workspace) {
        self.dirty = false;
        let mut line = JsonLine::default();
        if serde_json::to_writer(&mut line, workspace).is_err() {
            self.latest = None;
            return;
        }
        line.0.push(b'\n');
        if self.latest.as_deref() != Some(&line.0) {
            self.latest = Some(Arc::new(line.0));
        }
    }
}

impl NeuzotCompState {
    pub(crate) fn insert_wayland_client(&mut self, stream: UnixStream) -> io::Result<()> {
        // A credential lookup failure disables subscriptions for this client
        // without blocking normal Wayland use.
        let client = ClientState {
            desktop: ClientLease(Mutex::new(self.desktop.register(&stream))),
            ..Default::default()
        };
        self.display_handle
            .insert_client(stream, Arc::new(client))?;
        Ok(())
    }

    pub(super) fn watch_desktop(&mut self, display: &str, stream: &UnixStream) {
        if self.locked || display != self.socket_name || self.desktop.watchers.len() >= MAX_WATCHERS
        {
            return;
        }
        let Ok(peer) = socket_peercred(stream) else {
            return;
        };
        let Some(process) = self.desktop.clients.get(&peer).and_then(Weak::upgrade) else {
            return;
        };
        if !running(&process) {
            return;
        }
        let Ok(stream) = stream.try_clone() else {
            return;
        };
        let stream = Arc::new(stream);
        // This is a one-way stream. Input or EOF ends the subscription.
        let source = Generic::new(stream.clone(), Interest::READ, Mode::Level);
        let Ok(token) = self.loop_handle.insert_source(source, |_, socket, state| {
            state
                .desktop
                .watchers
                .retain(|w| !Arc::ptr_eq(&w.stream, socket));
            Ok(PostAction::Remove)
        }) else {
            return;
        };
        self.desktop.watchers.push(Watcher {
            process: Arc::downgrade(&process),
            stream,
            token,
            output: Output::default(),
        });
    }

    fn desktop_snapshot(&self) -> Workspace {
        let mut clients = Vec::new();
        for (ws, entries) in self.workspaces.iter().enumerate() {
            for entry in entries {
                clients.push(super::open_window(self, ws, entry));
            }
        }
        Workspace {
            workspace: self.active_ws + 1,
            layout: self.layout_mode.as_str().to_owned(),
            clients,
        }
    }

    pub(crate) fn flush_desktop(&mut self) {
        if self.desktop.watchers.is_empty() {
            self.desktop.latest = None;
            return;
        }
        if self.locked {
            self.desktop.latest = None;
        } else if self.desktop.dirty || self.desktop.latest.is_none() {
            #[cfg(debug_assertions)]
            {
                self.desktop.snapshots += 1;
            }
            let snapshot = self.desktop_snapshot();
            self.desktop.publish(&snapshot);
        }
        let latest = self.desktop.latest.as_ref();
        self.desktop.watchers.retain_mut(|watcher| {
            if let (Some(frame), Some(process)) = (latest, watcher.process.upgrade()) {
                let output = &mut watcher.output;
                if output.sent(frame)
                    || (running(&process) && output.advance(frame, watcher.stream.as_ref()))
                {
                    return true;
                }
            }
            self.loop_handle.remove(watcher.token);
            false
        });
    }
}

#[cfg(test)]
mod tests;
