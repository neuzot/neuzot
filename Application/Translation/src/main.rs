//! One owner per desktop session. Translation1 keeps drafts and approvals on
//! private streams. The read-only history view has separate leases and FDs.
mod cache;
mod history;
mod mydic;
mod provider;
mod run;
mod session;
mod store;

use neuzot_shell_common::translate_state::ipc::{self, Reply, Request};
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

// Translation1 must be able to return every valid library file as one reply.
const _: () = assert!(ipc::MAX_FRAME >= neuzot_translation::store::LIBRARY_LIMIT + 256);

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

fn preference<T: serde::de::DeserializeOwned>(stream: &mut UnixStream) -> io::Result<T> {
    let edit = ipc::receive_for(stream, ipc::CONTROL_TIMEOUT, ipc::MAX_PREFERENCE)?;
    // Exactly one edit per live request. Discard queued extra messages or
    // an already abandoned request before starting the commit.
    if !neuzot_shell_common::translate_state::remote::peer_waiting(stream) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(edit)
}

fn handle(mut stream: UnixStream, sessions: &session::Sessions) -> io::Result<()> {
    let reply = match ipc::receive(&mut stream)? {
        Request::Translate => return sessions.translate(&mut stream),
        Request::Catalog(backend) => return ipc::send(&mut stream, &sessions.catalog(&backend)),
        Request::Preference(kind) => {
            let result = match kind {
                ipc::Preference::Translation => {
                    let edit: neuzot_shell_common::translate_state::preferences::Edit =
                        preference(&mut stream)?;
                    edit.commit(|backend| sessions.catalog(backend))
                }
                ipc::Preference::Popup => {
                    let edit: neuzot_popup_settings::Edit = preference(&mut stream)?;
                    edit.commit()
                }
            };
            match result {
                Ok(()) => Ok(Reply::Saved),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(Reply::Conflict),
                Err(e) => Err(e),
            }
        }
        Request::Library(edit) => match store::handle(edit) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(Reply::Conflict),
            result => result.map(Reply::Library),
        },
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
    // A broken optional view registration must not take down Translation1.
    let views = history::provider().ok();
    let mut builder = zbus::connection::Builder::session()?
        .method_timeout(ipc::CONTROL_TIMEOUT)
        .serve_at(ipc::PATH, service)?;
    if let Some(provider) = &views {
        builder = builder.serve_at(neuzot_proto::view::PATH, provider.clone())?;
    } else {
        eprintln!("Translation history view disabled: invalid registration");
    }
    let bus = builder.name(ipc::NAME)?.build().await?;
    loop {
        tokio::select! {
            _ = bus.closed() => break,
            _ = tokio::time::sleep(Duration::from_secs(60)) => {
                sessions.expire();
                // A transient lookup failure must not interrupt translation.
                if let Some(provider) = &views { let _ = provider.reap(&bus).await; }
            }
        }
    }
    Ok(())
}
