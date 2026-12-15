//! The only link to the desktop-independent clipboard service is its D-Bus API.
use std::{
    collections::VecDeque,
    fs::File,
    io::{self, Read, Seek, Write},
    os::fd::OwnedFd,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::Duration,
};

use neuzot_proto::{BUS_CLIPBOARD, IFACE_CLIPBOARD, PATH_CLIPBOARD};
use smithay::reexports::rustix::{
    event::{eventfd, poll, EventfdFlags, PollFd, PollFlags},
    fs::{memfd_create, MemfdFlags},
};
use tracing::warn;
use zbus::{
    blocking::{connection::Builder, Connection, Proxy},
    zvariant::OwnedFd as BusFd,
};

use super::{
    formats::{is_payload, usable_formats, FormatData, MAX_FORMAT_BYTES, MAX_SELECTION_BYTES},
    transfer::Capture,
    Collected, Request, Source, SourceId,
};

type Metadata = (u64, String, Vec<(String, u64)>);

fn stale_revision(error: &zbus::Error) -> bool {
    matches!(error, zbus::Error::MethodError(name, detail, _) if
        name.as_str() == "org.neuzot.Clipboard.Error.StaleRevision"
        || (name.as_str() == "org.freedesktop.DBus.Error.Failed"
            && detail.as_deref() == Some("StaleRevision")))
}

pub(super) struct Shared {
    pub wake: OwnedFd,
    broker_wake: OwnedFd,
    completed: Mutex<Option<Collected>>,
    archive: Mutex<VecDeque<Collected>>,
    latest: Mutex<Option<Capture>>,
    source: AtomicU64,
    ended: AtomicU64,
    // Last known broker generation at the moment a local offer arrives.
    observed: AtomicU64,
    external: AtomicU64,
    stopped: AtomicBool,
}

impl Shared {
    pub fn new() -> io::Result<Self> {
        Ok(Self {
            wake: eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?,
            broker_wake: eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?,
            completed: Mutex::new(None),
            archive: Mutex::default(),
            latest: Mutex::new(None),
            source: AtomicU64::new(0),
            ended: AtomicU64::new(0),
            observed: AtomicU64::new(0),
            external: AtomicU64::new(0),
            stopped: AtomicBool::new(false),
        })
    }

    fn notify(&self) {
        let _ = smithay::reexports::rustix::io::write(&self.wake, &1u64.to_ne_bytes());
    }

    pub fn drain_wake(&self) {
        let _ = smithay::reexports::rustix::io::read(&self.wake, &mut [0u8; 8]);
    }

    fn notify_broker(&self) {
        let _ = smithay::reexports::rustix::io::write(&self.broker_wake, &1u64.to_ne_bytes());
    }

    fn wait(&self, duration: Duration) {
        let mut fds = [PollFd::new(&self.broker_wake, PollFlags::IN)];
        let _ = poll(&mut fds, Some(&duration.try_into().unwrap()));
        let _ = smithay::reexports::rustix::io::read(&self.broker_wake, &mut [0u8; 8]);
    }

    // Never wait for a D-Bus round trip before draining a client pipe. A
    // blocked sender may otherwise be unable to serve even a direct paste.
    fn collect(&self) {
        while !self.stopped.load(Ordering::Acquire) {
            let job = self.latest.lock().unwrap_or_else(|e| e.into_inner()).take();
            let Some(capture) = job else {
                let mut fds = [PollFd::new(&self.wake, PollFlags::IN)];
                let _ = poll(&mut fds, None);
                self.drain_wake();
                continue;
            };
            let source = capture.source;
            if let Some(formats) = capture.read(self) {
                let ready = Collected {
                    source,
                    formats: Arc::new(formats),
                };
                *self.completed.lock().unwrap_or_else(|e| e.into_inner()) = Some(ready);
            }
        }
    }

    pub fn take_collected(&self) -> Option<Collected> {
        self.completed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    // Never block the seat on a stalled archive. Keep pending work bounded
    // in both item count and bytes, dropping the oldest unsent jobs first.
    pub fn archive(&self, item: Collected) {
        let mut queue = self.archive.lock().unwrap_or_else(|e| e.into_inner());
        queue.push_back(item);
        let size = |c: &Collected| {
            c.formats
                .iter()
                .map(|(_, data)| data.len() as u64)
                .sum::<u64>()
        };
        let mut bytes = queue.iter().map(size).sum::<u64>();
        while queue.len() > 32 || bytes > MAX_SELECTION_BYTES {
            if let Some(old) = queue.pop_front() {
                bytes -= size(&old);
            } else {
                break;
            }
        }
        drop(queue);
        self.notify_broker();
    }

    pub fn cancelled(&self, source: SourceId, base: u64) -> bool {
        self.stopped.load(Ordering::Acquire)
            || self.source.load(Ordering::Acquire) != source.0
            || self.external.load(Ordering::Acquire) > base
    }

    pub fn external(&self) -> u64 {
        self.external.load(Ordering::Acquire)
    }

    pub fn observed(&self) -> u64 {
        self.observed
            .load(Ordering::Acquire)
            .max(self.external.load(Ordering::Acquire))
    }

    pub fn owner_gone(&self, id: SourceId) {
        self.ended.store(id.0, Ordering::Release);
        self.notify();
    }

    pub fn capture_cancelled(&self, source: SourceId, base: u64) -> bool {
        self.cancelled(source, base) || self.ended.load(Ordering::Acquire) == source.0
    }

    pub fn supersede(&self, id: SourceId) {
        self.source.store(id.0, Ordering::Release);
        self.latest.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.notify();
    }

    pub fn submit(&self, capture: Capture) {
        *self.latest.lock().unwrap_or_else(|e| e.into_inner()) = Some(capture);
        self.notify();
    }

    pub fn changed(&self, own: &str, origin: &str, revision: u64) {
        self.observed.fetch_max(revision, Ordering::AcqRel);
        if origin != own && self.external.fetch_max(revision, Ordering::AcqRel) < revision {
            self.notify();
            self.notify_broker();
        }
    }
}

// Owned by the single IPC worker, including across connection failures.
// Keep the original source while a commit or its recovery is in flight.
// The token also identifies a successful write whose reply was lost.
#[derive(Default)]
struct Cursor {
    known: Option<u64>,
    pending: Option<(SourceId, String)>,
}

pub(super) struct Worker {
    pub control: Arc<Shared>,
    pub requests: mpsc::Receiver<Request>,
}

impl Worker {
    pub fn start() -> io::Result<Self> {
        let control = Arc::new(Shared::new()?);
        let shared = control.clone();
        let (tx, requests) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("clipboard-broker".into())
            .spawn(move || {
                let mut cursor = Cursor::default();
                let mut retry = Duration::from_millis(250);
                while !shared.stopped.load(Ordering::Acquire) {
                    if let Err(err) = connect(&shared, &tx, &mut cursor) {
                        warn!(%err, "Clipboard service unavailable, retrying");
                        shared.wait(retry);
                        retry = (retry * 2).min(Duration::from_secs(5));
                    }
                }
            })?;
        let worker = Self { control, requests };
        let reader = worker.control.clone();
        thread::Builder::new()
            .name("clipboard-receive".into())
            .spawn(move || reader.collect())?;
        Ok(worker)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.control.stopped.store(true, Ordering::Release);
        self.control.notify();
        self.control.notify_broker();
    }
}

fn connect(
    shared: &Arc<Shared>,
    tx: &mpsc::SyncSender<Request>,
    cursor: &mut Cursor,
) -> Result<(), String> {
    let connection = Builder::session()
        .map_err(|e| e.to_string())?
        .method_timeout(Duration::from_secs(4))
        .build()
        .map_err(|e| e.to_string())?;
    let result = registered(&connection, shared, tx, cursor);
    // Terminate the signal iterator as well if the service was restarted.
    let _ = connection.close();
    result
}

fn registered(
    connection: &Connection,
    shared: &Arc<Shared>,
    tx: &mpsc::SyncSender<Request>,
    cursor: &mut Cursor,
) -> Result<(), String> {
    let proxy = Proxy::new(connection, BUS_CLIPBOARD, PATH_CLIPBOARD, IFACE_CLIPBOARD)
        .map_err(|e| e.to_string())?;
    let source = SourceId(shared.source.load(Ordering::Acquire));
    let (session, registered): (String, u64) = proxy
        .call("RegisterSessionWithRevision", &())
        .map_err(|e| e.to_string())?;
    // Only the first login establishes a baseline. Later registrations
    // compare against the last processed generation, including downtime.
    cursor.known.get_or_insert(registered);
    shared.observed.fetch_max(registered, Ordering::AcqRel);
    let result = run(&proxy, &session, shared, tx, cursor, source);
    let _ = proxy.call::<_, _, ()>("UnregisterSession", &(session.as_str(),));
    result
}

fn run(
    proxy: &Proxy<'_>,
    session: &str,
    shared: &Arc<Shared>,
    tx: &mpsc::SyncSender<Request>,
    cursor: &mut Cursor,
    registration_source: SourceId,
) -> Result<(), String> {
    let mut initial = Some(registration_source);
    let signals = proxy
        .receive_signal("CurrentChanged")
        .map_err(|e| e.to_string())?;
    let signal_control = shared.clone();
    let own = session.to_owned();
    thread::Builder::new()
        .name("clipboard-changes".into())
        .spawn(move || {
            for message in signals {
                if let Ok((revision, origin, _)) = message.body().deserialize::<Metadata>() {
                    signal_control.changed(&own, &origin, revision);
                }
            }
        })
        .map_err(|e| e.to_string())?;

    while !shared.stopped.load(Ordering::Acquire) {
        let id = cursor
            .pending
            .as_ref()
            .map(|(id, _)| *id)
            .or(initial)
            .unwrap_or_else(|| SourceId(shared.source.load(Ordering::Acquire)));
        let (base, origin, metadata): Metadata = proxy
            .call("GetSnapshot", &(session,))
            .map_err(|e| e.to_string())?;
        shared.observed.fetch_max(base, Ordering::AcqRel);
        let own = origin == session
            || cursor
                .pending
                .as_ref()
                .is_some_and(|(_, token)| token == &origin);
        let foreign = cursor.known.is_some_and(|previous| base > previous) && !own;
        if foreign {
            // The signal might have been lost during a disconnect.
            shared.changed(session, &origin, base);
        }
        // Registered origins archive their own seat. Only application
        // commands (SetCurrent, RestoreHistory, ClearCurrent) have no token.
        if foreign && origin.is_empty() && !shared.cancelled(id, base) {
            let Some(formats) = read_snapshot(proxy, base, metadata)? else {
                continue;
            };
            if !shared.cancelled(id, base) {
                let update = if formats.is_empty() {
                    Request::Clear(id, base)
                } else {
                    Request::Select(id, base, Arc::new(formats))
                };
                if tx.send(update).is_err() {
                    return Ok(());
                }
            }
        }
        cursor.known = Some(base);
        cursor.pending = None;
        initial = None;

        let completed = shared
            .archive
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front();
        if let Some(Collected { source, formats }) = completed {
            let Source { id, expected, .. } = source;
            // Keep the revision from *before* the read, even if we have
            // already seen a newer snapshot while the pipes were busy.
            if shared.external() > expected {
                continue;
            }
            let fds = commit_files(&formats).map_err(|e| e.to_string())?;
            if shared.external() > expected {
                continue;
            }
            // Pin before the RPC. D can appear even before the stale
            // reply for B reaches us. Never stamp the winner C with D's ID.
            cursor.pending = Some((id, session.to_owned()));
            let revision: u64 = match proxy.call("CommitCurrent", &(session, expected, fds)) {
                Ok(revision) => revision,
                // This offer has already been taken out of the queue. Drop
                // it permanently, fetch the winner and keep the registration.
                Err(err) if stale_revision(&err) => continue,
                Err(err) => return Err(format!("CommitCurrent: {err}")),
            };
            cursor.pending = None;
            cursor.known = Some(revision);
            shared.observed.fetch_max(revision, Ordering::AcqRel);
            continue;
        }
        // Signals are the normal path. A low frequency reload also detects a
        // replaced broker and re-registers the connection after a restart.
        shared.wait(Duration::from_secs(1));
    }
    Ok(())
}

fn read_snapshot(
    proxy: &Proxy<'_>,
    revision: u64,
    metadata: Vec<(String, u64)>,
) -> Result<Option<FormatData>, String> {
    let cleared = metadata.is_empty();
    let mut formats = Vec::with_capacity(metadata.len());
    let mut remaining = MAX_SELECTION_BYTES;
    for (mime, size) in metadata {
        if size == 0 || !is_payload(&mime) {
            continue;
        }
        if size > MAX_FORMAT_BYTES || size > remaining {
            return Err("Oversized clipboard snapshot".into());
        }
        let fd: BusFd = match proxy.call("ReadCurrent", &(revision, mime.as_str())) {
            Ok(fd) => fd,
            Err(err) if stale_revision(&err) => return Ok(None),
            Err(err) => return Err(err.to_string()),
        };
        let mut bytes = Vec::new();
        File::from(OwnedFd::from(fd))
            .take(size + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 != size {
            return Err("Incomplete clipboard snapshot".into());
        }
        remaining -= size;
        formats.push((mime, bytes));
    }
    let formats = usable_formats(formats);
    if !cleared && formats.is_empty() {
        return Err("No complete clipboard payload".into());
    }
    Ok(Some(formats))
}

fn commit_files(formats: &FormatData) -> io::Result<Vec<(String, u64, BusFd)>> {
    formats
        .iter()
        .map(|(mime, bytes)| {
            let mut file = File::from(memfd_create("clipboard", MemfdFlags::CLOEXEC)?);
            file.write_all(bytes)?;
            file.rewind()?;
            Ok((mime.clone(), bytes.len() as u64, OwnedFd::from(file).into()))
        })
        .collect()
}

#[cfg(test)]
mod tests;
