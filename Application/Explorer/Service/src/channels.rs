//! Session-bus activation, sender credentials and FD handoff. A decoder and
//! a confirmed edit must be able to make progress independently.
use neuzot_explorer::{files::{operations, watch}, preview};
use neuzot_explorer_protocol::FILES_VERSION;
use std::{
    os::{fd::OwnedFd, unix::net::UnixStream},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use zbus::{Connection, fdo, message::Header, zvariant::OwnedFd as BusFd};

struct Registry {
    channels: usize,
    retired: bool,
    last_use: Instant,
}

fn unavailable<T>(_: T) -> fdo::Error {
    fdo::Error::Failed("Explorer channel unavailable".into())
}

#[derive(Clone)]
pub struct Channels(Arc<Mutex<Registry>>);

pub(super) struct Lease(Arc<Mutex<Registry>>);

impl Drop for Lease {
    fn drop(&mut self) {
        if let Ok(mut registry) = self.0.lock() {
            registry.channels -= 1;
            registry.last_use = Instant::now();
        }
    }
}

impl Channels {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(Registry { channels: 0, retired: false, last_use: Instant::now() })))
    }

    pub fn retire_if_idle(&self, duration: Duration) -> fdo::Result<bool> {
        let mut registry = self.0.lock().map_err(unavailable)?;
        if registry.channels != 0 || registry.last_use.elapsed() < duration {
            return Ok(false);
        }
        registry.retired = true;
        Ok(true)
    }

    // The provider reserves a view before invoking its factory. A factory
    // racing the last idle check must either renew the owner or fail closed.
    pub fn admit_view(&self) -> fdo::Result<()> {
        let mut registry = self.0.lock().map_err(unavailable)?;
        if registry.retired { return Err(fdo::Error::Disconnected("Explorer stopping".into())); }
        registry.last_use = Instant::now();
        Ok(())
    }

    pub(super) async fn authorize(&self, version: u32, expected: u32, bus: &Connection,
        header: &Header<'_>) -> fdo::Result<Lease> {
        if version != expected {
            return Err(fdo::Error::NotSupported("Incompatible Explorer client".into()));
        }
        let sender = header.sender().ok_or_else(|| fdo::Error::AccessDenied("Missing sender".into()))?;
        let dbus = fdo::DBusProxy::new(bus).await.map_err(unavailable)?;
        let uid = dbus.get_connection_unix_user(sender.clone().into()).await?;
        // SAFETY: geteuid has no preconditions or output parameters.
        if uid != unsafe { libc::geteuid() } {
            return Err(fdo::Error::AccessDenied("Different user".into()));
        }
        neuzot_bus::verify(bus, neuzot_explorer::BUS).await?;
        let mut registry = self.0.lock().map_err(unavailable)?;
        if registry.retired { return Err(fdo::Error::Disconnected("Explorer stopping".into())); }
        if registry.channels >= 16 {
            return Err(fdo::Error::LimitsExceeded("Explorer busy".into()));
        }
        registry.channels += 1;
        Ok(Lease(self.0.clone()))
    }
}

fn start(lease: Lease, run: impl FnOnce(UnixStream) + Send + 'static) -> fdo::Result<BusFd> {
    let (server, client) = UnixStream::pair().map_err(unavailable)?;
    server.set_write_timeout(Some(Duration::from_secs(10))).map_err(unavailable)?;
    std::thread::Builder::new().name("explorer-ipc".into()).spawn(move || {
        let _lease = lease;
        run(server);
    }).map_err(unavailable)?;
    Ok(BusFd::from(OwnedFd::from(client)))
}

#[zbus::interface(name = "org.neuzot.Explorer.Files2")]
impl Channels {
    async fn open_files(&self, version: u32, #[zbus(connection)] bus: &Connection,
        #[zbus(header)] header: Header<'_>) -> fdo::Result<BusFd> {
        let lease = self.authorize(version, FILES_VERSION, bus, &header).await?;
        let bus = bus.clone();
        let runtime = tokio::runtime::Handle::current();
        start(lease, move |stream| operations::serve(stream, || {
            runtime.block_on(neuzot_bus::verify(&bus, neuzot_explorer::BUS)).is_ok()
        }))
    }

    async fn open_preview(&self, version: u32, #[zbus(connection)] bus: &Connection,
        #[zbus(header)] header: Header<'_>) -> fdo::Result<BusFd> {
        let lease = self.authorize(version, FILES_VERSION, bus, &header).await?;
        start(lease, |stream| { let _ = preview::serve(stream); })
    }

    async fn open_watch(&self, version: u32, path: Vec<u8>, #[zbus(connection)] bus: &Connection,
        #[zbus(header)] header: Header<'_>) -> fdo::Result<BusFd> {
        let lease = self.authorize(version, FILES_VERSION, bus, &header).await?;
        tokio::task::spawn_blocking(move || {
            let _lease = lease;
            watch::subscribe(path).map(BusFd::from).map_err(unavailable)
        }).await.map_err(unavailable)?
    }
}
