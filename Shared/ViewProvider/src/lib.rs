//! View1 + Transport1 server. The application supplies its installed manifest,
//! a surface factory and its own process lifetime. No toolkit dependency.
mod exchange;
mod session;

pub use exchange::Transport;
pub use session::{Change, Surface};
use neuzot_proto::view::{Cursor, Event, Manifest, Open, Reply, MAX_COMMAND, MAX_FRAME};
use neuzot_proto::transport::sealed;
use session::Session;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use zbus::{Connection, fdo, message::Header, zvariant::OwnedFd};

type Key = (String, u64);
type Factory = dyn Fn(u64, Open) -> fdo::Result<Session> + Send + Sync;
type Lease = Arc<tokio::sync::Mutex<Session>>;

struct Registry {
    next: u64,
    // A reservation counts against both limits while the initial page loads.
    views: HashMap<Key, Option<Lease>>,
    last_use: Instant,
}

#[derive(Clone)]
pub struct Provider {
    registry: Arc<Mutex<Registry>>,
    manifest: Arc<Manifest>,
    create: Arc<Factory>,
}

fn sender(header: &Header<'_>) -> fdo::Result<String> {
    header.sender().map(|n| n.to_string())
        .ok_or_else(|| fdo::Error::AccessDenied("Missing sender".into()))
}

fn decode<T: serde::de::DeserializeOwned>(body: &str) -> fdo::Result<T> {
    if body.len() > MAX_COMMAND {
        return Err(fdo::Error::InvalidArgs("Oversized command".into()));
    }
    serde_json::from_str(body).map_err(|_| fdo::Error::InvalidArgs("Invalid command".into()))
}

fn encode(reply: impl serde::Serialize) -> fdo::Result<String> {
    let json = serde_json::to_string(&reply).map_err(unavailable)?;
    if json.len() > MAX_FRAME { return Err(fdo::Error::Failed("View too large".into())); }
    Ok(json)
}

fn unavailable<T>(_: T) -> fdo::Error {
    fdo::Error::Failed("View unavailable".into())
}

impl Provider {
    pub fn new<S: Surface>(
        manifest: Manifest,
        create: impl Fn(Open) -> fdo::Result<S> + Send + Sync + 'static,
    ) -> Self {
        Self {
            registry: Arc::new(Mutex::new(Registry {
                next: 0, views: HashMap::new(), last_use: Instant::now(),
            })),
            manifest: Arc::new(manifest),
            create: Arc::new(move |id, request| {
                let query = request.query.clone();
                Session::new(Box::new(create(request)?), id, &query)
            }),
        }
    }

    fn registry(&self) -> fdo::Result<MutexGuard<'_, Registry>> {
        self.registry.lock().map_err(unavailable)
    }

    async fn with_view(
        &self, key: Key, bus: &Connection,
        operation: impl FnOnce(&mut Session) -> fdo::Result<Reply> + Send + 'static,
    ) -> fdo::Result<Reply> {
        // Reserve the lease before queueing work. Even when the blocking
        // pool is full there can only be one outstanding job per surface.
        let mut session = {
            let registry = self.registry()?;
            let Some(Some(view)) = registry.views.get(&key) else { return Ok(Reply::Expired) };
            let Ok(guard) = view.clone().try_lock_owned() else { return Ok(Reply::Busy) };
            guard
        };
        let service = self.clone();
        let bus = bus.clone();
        tokio::task::spawn_blocking(move || {
            // A failed render may have already mutated the app. Retire that
            // lease before releasing the guard, including on a provider panic.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                // Work can outlive the name while queued. The unique address
                // alone does not authorize an old instance to run an action.
                neuzot_bus::verify_blocking(&bus, &service.manifest.bus)?;
                operation(&mut session)
            })).map_err(unavailable).and_then(|result| result);
            if result.is_err() {
                let mut registry = service.registry()?;
                registry.views.remove(&key);
                registry.last_use = Instant::now();
            }
            result
        }).await.map_err(unavailable)?
    }

    /// Poll from the service's lifetime loop. A quiet but connected window
    /// retains its state. A transient bus error is not proof of disconnection.
    pub async fn reap(&self, connection: &Connection) -> fdo::Result<()> {
        let owners: HashSet<_> = self.registry()?.views.keys().map(|(s, _)| s.clone()).collect();
        if owners.is_empty() { return Ok(()); }
        let bus = fdo::DBusProxy::new(connection).await?;
        for unique in owners {
            if let Ok(name) = zbus::names::BusName::try_from(unique.as_str())
                && matches!(bus.name_has_owner(name).await, Ok(false))
            {
                let mut registry = self.registry()?;
                registry.views.retain(|(s, _), _| *s != unique);
                // Allow a disconnected client to recover a recent receipt.
                registry.last_use = Instant::now();
            }
        }
        Ok(())
    }

    pub fn idle_for(&self, duration: Duration) -> fdo::Result<bool> {
        let registry = self.registry()?;
        Ok(registry.views.is_empty() && registry.last_use.elapsed() >= duration)
    }

    fn require_channel(&self, private: bool) -> fdo::Result<()> {
        if self.manifest.private != private {
            return Err(fdo::Error::NotSupported("Unsupported view channel".into()));
        }
        Ok(())
    }

    fn read_command(&self, fd: OwnedFd) -> fdo::Result<String> {
        self.require_channel(true)?;
        sealed::decode(fd.into(), MAX_COMMAND)
            .map_err(|_| fdo::Error::InvalidArgs("Invalid view descriptor".into()))
    }

    async fn open_view(&self, body: &str, bus: &Connection, header: Header<'_>) -> fdo::Result<String> {
        let req: Open = decode(body)?;
        if !self.manifest.accepts(&req) {
            return Err(fdo::Error::InvalidArgs("Unsupported view".into()));
        }
        let owner = header.sender().ok_or_else(|| fdo::Error::AccessDenied("Missing sender".into()))?;
        let uid = fdo::DBusProxy::new(bus).await?.get_connection_unix_user(owner.clone().into()).await?;
        // SAFETY: geteuid has no preconditions.
        if uid != unsafe { libc::geteuid() } {
            return Err(fdo::Error::AccessDenied("Different user".into()));
        }
        neuzot_bus::verify(bus, &self.manifest.bus).await?;
        let owner = owner.to_string();
        let key = {
            let mut registry = self.registry()?;
            if registry.views.len() >= 32 || registry.views.keys().filter(|(s, _)| s == &owner).count() >= 8 {
                return encode(Reply::Busy);
            }
            registry.next = registry.next.checked_add(1).ok_or_else(|| unavailable(()))?;
            let key = (owner, registry.next);
            registry.views.insert(key.clone(), None);
            key
        };
        let create = self.create.clone();
        let id = key.1;
        let result = tokio::task::spawn_blocking(move || {
            let session = create(id, req)?;
            let json = encode(session.snapshot())?;
            Ok((session, json))
        }).await.map_err(unavailable).and_then(|result| result);
        let mut registry = self.registry()?;
        let Some(entry) = registry.views.get_mut(&key) else { return encode(Reply::Expired) };
        match result {
            Ok((session, json)) => {
                *entry = Some(Arc::new(tokio::sync::Mutex::new(session)));
                Ok(json)
            }
            Err(error) => {
                registry.views.remove(&key);
                Err(error)
            }
        }
    }

    async fn apply_event(&self, body: &str, bus: &Connection, header: Header<'_>) -> fdo::Result<String> {
        let request: Event = decode(body)?;
        encode(self.with_view((sender(&header)?, request.view), bus,
            move |view| view.event(request)).await?)
    }

    async fn read_snapshot(&self, body: &str, bus: &Connection, header: Header<'_>) -> fdo::Result<String> {
        let cursor: Cursor = decode(body)?;
        encode(self.with_view((sender(&header)?, cursor.view), bus,
            move |view| view.refresh(cursor)).await?)
    }

    fn release(&self, body: &str, header: Header<'_>) -> fdo::Result<()> {
        let request: Cursor = decode(body)?;
        let mut registry = self.registry()?;
        if registry.views.remove(&(sender(&header)?, request.view)).is_some() {
            registry.last_use = Instant::now();
        }
        Ok(())
    }
}

fn descriptor(json: String) -> fdo::Result<OwnedFd> {
    sealed::encode(&json, MAX_FRAME).map(Into::into).map_err(unavailable)
}

#[zbus::interface(name = "org.neuzot.View1")]
impl Provider {
    async fn open(
        &self, body: &str, #[zbus(connection)] bus: &Connection, #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<String> {
        self.require_channel(false)?;
        self.open_view(body, bus, header).await
    }

    #[zbus(name = "OpenFd")]
    async fn open_fd(
        &self, body: OwnedFd, #[zbus(connection)] bus: &Connection, #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<OwnedFd> {
        descriptor(self.open_view(&self.read_command(body)?, bus, header).await?)
    }

    async fn event(
        &self, body: &str, #[zbus(connection)] bus: &Connection, #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<String> {
        self.require_channel(false)?;
        self.apply_event(body, bus, header).await
    }

    #[zbus(name = "EventFd")]
    async fn event_fd(
        &self, body: OwnedFd, #[zbus(connection)] bus: &Connection, #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<OwnedFd> {
        descriptor(self.apply_event(&self.read_command(body)?, bus, header).await?)
    }

    async fn snapshot(
        &self, body: &str, #[zbus(connection)] bus: &Connection, #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<String> {
        self.require_channel(false)?;
        self.read_snapshot(body, bus, header).await
    }

    #[zbus(name = "SnapshotFd")]
    async fn snapshot_fd(
        &self, body: OwnedFd, #[zbus(connection)] bus: &Connection, #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<OwnedFd> {
        descriptor(self.read_snapshot(&self.read_command(body)?, bus, header).await?)
    }

    fn close(&self, body: &str, #[zbus(header)] header: Header<'_>) -> fdo::Result<String> {
        self.require_channel(false)?;
        self.release(body, header)?;
        Ok("{}".into())
    }

    #[zbus(name = "CloseFd")]
    fn close_fd(&self, body: OwnedFd, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        self.release(&self.read_command(body)?, header)
    }
}
