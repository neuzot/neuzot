//! D-Bus activates one owner per desktop session. Only the stream descriptor
//! travels over the bus. Text, review and cancellation stay on that stream.
mod cache;
mod mydic;
mod provider;
mod run;
mod session;
mod store;

use neuzot_translation::ipc::{self, Reply, Request};
use std::{
    io,
    os::{fd::OwnedFd, unix::net::UnixStream},
    sync::Arc,
    time::Duration,
};
use tokio::sync::Semaphore;
use zbus::{Connection, fdo, message::Header, zvariant};

struct Translation {
    slots: Arc<Semaphore>,
    sessions: Arc<session::Sessions>,
}

#[zbus::interface(name = "org.neuzot.Translation1")]
impl Translation {
    async fn open(
        &self,
        #[zbus(connection)] bus: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<zvariant::OwnedFd> {
        let slot = self.slots.clone().try_acquire_owned()
            .map_err(|_| fdo::Error::LimitsExceeded("Translation service busy".into()))?;
        let sender = header.sender().ok_or_else(|| fdo::Error::AccessDenied("Missing sender".into()))?;
        let uid = fdo::DBusProxy::new(bus).await?
            .get_connection_unix_user(sender.clone().into()).await?;
        // SAFETY: geteuid takes no arguments and cannot fail.
        if uid != unsafe { libc::geteuid() } {
            return Err(fdo::Error::AccessDenied("Different session user".into()));
        }
        let (server, client) = UnixStream::pair()
            .map_err(|_| fdo::Error::Failed("Cannot open translation channel".into()))?;
        let sessions = self.sessions.clone();
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            // Never log a failed frame, a document, or provider output.
            let _ = handle(server, &sessions);
        });
        Ok(OwnedFd::from(client).into())
    }
}

fn handle(mut stream: UnixStream, sessions: &session::Sessions) -> io::Result<()> {
    let reply = match ipc::receive(&mut stream)? {
        Request::Translate => return sessions.translate(&mut stream),
        Request::Catalog(backend) => return ipc::send(&mut stream, &sessions.catalog(&backend)),
        Request::Library(edit) => store::handle(edit).map(Reply::Library),
        Request::MyDic(action) => mydic::handle(action).map(Reply::MyDic),
    };
    ipc::send(&mut stream, &reply.unwrap_or(Reply::Failed))
}

#[tokio::main(worker_threads = 2)]
async fn main() -> zbus::Result<()> {
    let sessions = Arc::new(session::Sessions::new());
    let service = Translation {
        slots: Arc::new(Semaphore::new(12)),
        sessions: sessions.clone(),
    };
    let bus = zbus::connection::Builder::session()?
        .method_timeout(ipc::CONTROL_TIMEOUT)
        .serve_at(ipc::PATH, service)?
        .name(ipc::NAME)?
        .build().await?;
    loop {
        tokio::select! {
            _ = bus.closed() => break,
            _ = tokio::time::sleep(Duration::from_secs(60)) => sessions.expire(),
        }
    }
    Ok(())
}
