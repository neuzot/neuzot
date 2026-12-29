//! Blocking client. Keep the descriptor and its original responder private.
use crate::{
    CONTROL_TIMEOUT, INTERFACE, MAX_FRAME, MAX_PREFERENCE, NAME, PATH, PREPARE_TIMEOUT,
    Preference, REVIEW_TIMEOUT, RUN_TIMEOUT, Reply, Request, framed_stream,
    preferences::Edit, receive, receive_for, send,
    stream::{Approve, Draft, Frame, peer_waiting},
};
use neuzot_translation::mydic;
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io,
    net::Shutdown,
    os::{fd::OwnedFd, unix::net::UnixStream},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

pub fn save_translation<P: Serialize, M: Serialize, E: Serialize>(
    edit: &Edit<P, M, E>,
) -> io::Result<()> {
    save(Preference::Translation, edit)
}

pub fn save_popup(edit: &impl Serialize) -> io::Result<()> {
    save(Preference::Popup, edit)
}

/// A lost acknowledgement is ambiguous. Reload the authoritative values
/// instead of retrying the edit or writing a host-side fallback.
fn save(kind: Preference, edit: &impl Serialize) -> io::Result<()> {
    let mut channel = open()?;
    send(&mut channel.stream, &Request::Preference(kind))?;
    channel.check()?;
    framed_stream::send(&mut channel.stream, edit, CONTROL_TIMEOUT, MAX_PREFERENCE)?;
    let result = receive_for(&mut channel.stream, PREPARE_TIMEOUT, 256)
        .map_err(|_| io::Error::other("Translation setting not confirmed"))?;
    channel.check()?;
    save_result(result)
}

fn save_result(result: Reply) -> io::Result<()> {
    match result {
        Reply::Saved => Ok(()),
        Reply::Busy => Err(neuzot_config::SaveFailure::LockBusy.into()),
        Reply::Conflict => Err(neuzot_config::SaveFailure::Stale.into()),
        _ => Err(io::Error::other("Translation setting not confirmed")),
    }
}

pub fn dictionary(request: mydic::Request) -> io::Result<mydic::Reply> {
    match call(&Request::MyDic(request))? {
        Reply::MyDic(reply) => Ok(reply),
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

/// One Open, one bus connection and one operation. Keep the original
/// responder pinned for the full lifetime of the descriptor, including review.
struct Channel {
    stream: UnixStream,
    peer: neuzot_bus::Peer,
}

impl Channel {
    fn check(&self) -> io::Result<()> {
        self.peer.check().map_err(io::Error::other)
    }

    /// Buffered data may remain readable even after shutdown.
    fn is_lost(&self) -> bool {
        self.peer.is_lost()
    }
}

/// Only call from an I/O worker, never from a Wayland callback.
fn open() -> io::Result<Channel> {
    let bus = zbus::blocking::connection::Builder::session()
        .map_err(io::Error::other)?
        .method_timeout(CONTROL_TIMEOUT)
        .build()
        .map_err(io::Error::other)?;
    let reply = bus.call_method(Some(NAME), PATH, Some(INTERFACE), "Open", &())
        .map_err(io::Error::other)?;
    let header = reply.header();
    let owner = header.sender().ok_or(io::ErrorKind::InvalidData)?;
    let peer = neuzot_bus::Peer::watch(&bus, NAME, owner.as_str()).map_err(io::Error::other)?;
    let fd: zbus::zvariant::OwnedFd = reply.body().deserialize().map_err(io::Error::other)?;
    let stream = UnixStream::from(OwnedFd::from(fd));
    peer.close_on_loss(&stream)?;
    Ok(Channel { stream, peer })
}

pub fn call(request: &Request) -> io::Result<Reply> {
    let mut channel = open()?;
    channel.check()?;
    send(&mut channel.stream, request)?;
    let reply = receive(&mut channel.stream)?;
    channel.check()?;
    match reply {
        Reply::Failed => Err(io::Error::other("Translation data unavailable")),
        reply => Ok(reply),
    }
}

/// Only for display. The service resolves the selected model again.
pub fn catalog<M: DeserializeOwned>(backend: &str) -> io::Result<Vec<M>> {
    let mut channel = open()?;
    send(&mut channel.stream, &Request::Catalog(backend.into()))?;
    let models = receive_for(&mut channel.stream, PREPARE_TIMEOUT, MAX_FRAME)?;
    channel.check()?;
    Ok(models)
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Failure {
    Busy,
    Disconnected,
    /// Approval may already have reached the service. Do not replay it.
    OutcomeUnknown,
}

pub enum Event<S, P, R> {
    Ready { draft: Box<Draft<S>>, plan: Box<P> },
    Accepted { remembered: Option<Box<S>>, deep: bool },
    Chunk(String),
    Done { ok: bool, err: Option<String>, report: R },
    Failed(Failure),
}

#[derive(Default)]
struct Connection {
    stopped: bool,
    stream: Option<UnixStream>,
}

#[derive(Default)]
pub struct Job {
    connection: Option<Arc<Mutex<Connection>>>,
    decision: Option<mpsc::Sender<bool>>,
}

impl Job {
    pub fn cancel(&mut self) {
        self.decision = None;
        if let Some(shared) = self.connection.take()
            && let Ok(mut active) = shared.lock()
        {
            active.stopped = true;
            if let Some(stream) = active.stream.take() {
                let _ = stream.shutdown(Shutdown::Both);
            }
        }
    }

    /// The caller owns review UI and policy. One job holds one cancellable
    /// stream and accepts at most one approval for the pending ticket.
    pub fn prepare<S, P, R>(
        &mut self,
        draft: Box<Draft<S>>,
        notify: impl Fn(Event<S, P, R>) -> io::Result<()> + Send + 'static,
    )
    where
        S: Serialize + DeserializeOwned + Send + 'static,
        P: DeserializeOwned,
        R: DeserializeOwned,
    {
        self.cancel();
        // Until Open returns there is no descriptor to shut down. A burst
        // of superseded lookups must not start unbounded bus connections.
        static WORKERS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);
        let Ok(slot) = WORKERS.try_acquire() else {
            let _ = notify(Event::Failed(Failure::Busy));
            return;
        };
        let shared = Arc::new(Mutex::new(Connection::default()));
        let (decision, rx) = mpsc::channel();
        self.connection = Some(shared.clone());
        self.decision = Some(decision);
        std::thread::spawn(move || {
            let _slot = slot;
            let result = exchange(draft, &shared, rx, &notify);
            {
                let Ok(mut active) = shared.lock() else { return };
                active.stream = None;
                if active.stopped { return; }
            }
            let _ = notify(result.unwrap_or(Event::Failed(Failure::Disconnected)));
        });
    }

    /// Both values approve the transfer. The flag controls persistence only.
    pub fn approve(&mut self, remember: bool) -> bool {
        self.decision.take().is_some_and(|decision| decision.send(remember).is_ok())
    }
}

impl Drop for Job {
    fn drop(&mut self) { self.cancel(); }
}

fn exchange<S: Serialize + DeserializeOwned, P: DeserializeOwned, R: DeserializeOwned>(
    draft: Box<Draft<S>>,
    shared: &Mutex<Connection>,
    decision: mpsc::Receiver<bool>,
    notify: &impl Fn(Event<S, P, R>) -> io::Result<()>,
) -> io::Result<Event<S, P, R>> {
    let mut channel = open()?;
    {
        let mut active = shared.lock().map_err(|_| io::ErrorKind::Interrupted)?;
        if active.stopped { return Err(io::ErrorKind::Interrupted.into()); }
        active.stream = Some(channel.stream.try_clone()?);
    }
    channel.check()?;
    send(&mut channel.stream, &Request::Translate)?;
    send(&mut channel.stream, &draft)?;
    let frame: Frame<P, S, R> = receive_for(&mut channel.stream, PREPARE_TIMEOUT, MAX_FRAME)?;
    channel.check()?;
    let (plan, ticket) = match frame {
        Frame::Done { ok: false, err, report } => return Ok(Event::Done { ok: false, err, report }),
        Frame::Ready { plan, ticket } => (plan, ticket),
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    notify(Event::Ready { draft, plan })?;
    let deadline = Instant::now() + REVIEW_TIMEOUT;
    let remember = loop {
        if channel.is_lost() || !peer_waiting(&channel.stream) || Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        match decision.recv_timeout(Duration::from_millis(250)) {
            Ok(value) => break value,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(io::ErrorKind::Interrupted.into()),
        }
    };
    // User input and owner loss can arrive in either order. Validate the
    // original responder again before releasing this generation's ticket.
    channel.check()?;
    if !peer_waiting(&channel.stream) || Instant::now() >= deadline {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(transfer(channel, Approve { ticket, remember }, notify)
        .unwrap_or(Event::Failed(Failure::OutcomeUnknown)))
}

fn transfer<S: DeserializeOwned, P: DeserializeOwned, R: DeserializeOwned>(
    mut channel: Channel,
    approval: Approve,
    notify: &impl Fn(Event<S, P, R>) -> io::Result<()>,
) -> io::Result<Event<S, P, R>> {
    send(&mut channel.stream, &approval)?;
    let frame: Frame<P, S, R> = receive_for(&mut channel.stream, PREPARE_TIMEOUT, MAX_FRAME)?;
    channel.check()?;
    match frame {
        Frame::Done { ok: false, err, report } => return Ok(Event::Done { ok: false, err, report }),
        Frame::Accepted { remembered, deep } => {
            notify(Event::Accepted { remembered, deep })?;
        }
        _ => return Err(io::ErrorKind::InvalidData.into()),
    }
    let deadline = Instant::now() + RUN_TIMEOUT + CONTROL_TIMEOUT;
    let mut remaining = neuzot_translation::document::MAX_RESULT;
    loop {
        let timeout = deadline.saturating_duration_since(Instant::now());
        let frame: Frame<P, S, R> = receive_for(&mut channel.stream, timeout, MAX_FRAME)?;
        if channel.is_lost() { return Err(io::ErrorKind::ConnectionAborted.into()); }
        match frame {
            Frame::Chunk(text) => {
                remaining = remaining.checked_sub(text.len()).ok_or(io::ErrorKind::InvalidData)?;
                notify(Event::Chunk(text))?;
            }
            Frame::Done { ok, err, report } => {
                channel.check()?;
                return Ok(Event::Done { ok, err, report });
            }
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
    }
}

#[cfg(test)]
mod tests;
