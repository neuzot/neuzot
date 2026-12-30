//! A single admission gate covers both private streams and history surfaces.
//! Closing the gate is irreversible for this owner of the bus name.
use std::{
    io,
    net::Shutdown,
    os::unix::net::UnixStream,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

pub(super) struct Channels(Mutex<Option<Registry>>);

struct Registry {
    active: usize,
    last_use: Instant,
    streams: Vec<Weak<UnixStream>>,
}

pub(super) struct Lease {
    channels: Arc<Channels>,
    _socket: Option<Arc<UnixStream>>,
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut current = self.channels.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(registry) = current.as_mut() {
            registry.active -= 1;
            registry.last_use = Instant::now();
        }
    }
}

impl Channels {
    pub(super) fn new() -> Self {
        Self(Mutex::new(Some(Registry {
            active: 0,
            last_use: Instant::now(),
            streams: Vec::new(),
        })))
    }

    pub(super) fn lease(self: &Arc<Self>, stream: Option<&UnixStream>) -> io::Result<Lease> {
        let socket = stream.map(UnixStream::try_clone).transpose()?.map(Arc::new);
        let mut current = self.0.lock().map_err(|_| io::ErrorKind::Interrupted)?;
        let registry = current.as_mut().ok_or(io::ErrorKind::ConnectionAborted)?;
        if let Some(socket) = &socket {
            registry.streams.retain(|entry| entry.strong_count() > 0);
            registry.streams.push(Arc::downgrade(socket));
        }
        registry.active += 1;
        Ok(Lease {
            channels: self.clone(),
            _socket: socket,
        })
    }

    pub(super) fn retire_if_idle(&self, idle: Duration) -> bool {
        let Ok(mut current) = self.0.lock() else {
            return false;
        };
        current
            .take_if(|r| r.active == 0 && r.last_use.elapsed() >= idle)
            .is_some()
    }

    // NameLost must also wake reads blocked on an unapproved draft.
    pub(super) fn retire(&self) {
        let current = self.0.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(registry) = current {
            for socket in registry
                .streams
                .into_iter()
                .filter_map(|entry| entry.upgrade())
            {
                let _ = socket.shutdown(Shutdown::Both);
            }
        }
    }
}

#[cfg(test)]
mod tests;
