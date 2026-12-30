use super::{current, lost, signals};
use std::{
    io,
    net::Shutdown,
    os::unix::net::UnixStream,
    sync::{Arc, Mutex},
};
use zbus::blocking::Connection;

#[derive(Default)]
struct State {
    lost: bool,
    stream: Option<UnixStream>,
}

impl State {
    fn invalidate(&mut self) {
        self.lost = true;
        if let Some(stream) = self.stream.take() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

/// A reply sender on this bus generation. A change permanently invalidates
/// the request, even if the same service later owns the name again.
pub struct Peer {
    bus: Connection,
    name: String,
    owner: String,
    state: Arc<Mutex<State>>,
    monitor: tokio::task::JoinHandle<()>,
}

impl Peer {
    /// The blocking client calls this on its I/O worker after Open. Subscribe
    /// before comparing the reply sender to avoid missing a handover.
    pub fn watch(bus: &Connection, name: &str, owner: &str) -> zbus::Result<Self> {
        let state = Arc::new(Mutex::new(State::default()));
        let shared = state.clone();
        let conn = bus.inner().clone();
        let monitor = zbus::block_on(async {
            let mut changes = signals(&conn, "NameOwnerChanged", name).await?;
            Ok::<_, zbus::Error>(tokio::spawn(async move {
                lost(&conn, &mut changes).await;
                if let Ok(mut state) = shared.lock() {
                    state.invalidate();
                }
            }))
        })?;
        let peer = Self {
            bus: bus.clone(),
            name: name.into(),
            owner: owner.into(),
            state,
            monitor,
        };
        peer.check()?;
        Ok(peer)
    }

    pub fn is_lost(&self) -> bool {
        self.state.lock().map_or(true, |state| state.lost)
    }

    pub fn check(&self) -> zbus::Result<()> {
        if !self.is_lost()
            && zbus::block_on(current(self.bus.inner(), &self.name))
                .is_ok_and(|owner| owner.as_str() == self.owner)
            && !self.is_lost()
        {
            return Ok(());
        }
        if let Ok(mut state) = self.state.lock() {
            state.invalidate();
        }
        Err(zbus::Error::Failure("Service owner unavailable or changed".into()))
    }

    /// Wake a blocked receive or a pending review even if the former owner
    /// still has its copy of the FD open.
    pub fn close_on_loss(&self, stream: &UnixStream) -> io::Result<()> {
        let mut state = self.state.lock().map_err(|_| io::ErrorKind::Interrupted)?;
        if state.lost {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        state.stream = Some(stream.try_clone()?);
        Ok(())
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.monitor.abort();
    }
}
