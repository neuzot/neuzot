//! One owner per desktop session. Translation1 keeps drafts and approvals on
//! private streams. The read-only history view has separate leases and FDs.
mod cache;
mod channels;
mod history;
mod mydic;
mod provider;
mod run;
mod session;
mod store;

use channels::Channels;
use neuzot_shell_common::translate_state::preferences;
use neuzot_translation_protocol::{self as ipc, Reply, Request};
use std::{
    io,
    os::{fd::OwnedFd, unix::net::UnixStream},
    sync::Arc,
    time::Duration,
};
use tokio::sync::Semaphore;
use zbus::{Connection, fdo, message::Header, zvariant};

const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const MAINTENANCE_INTERVAL: Duration = Duration::from_secs(30);

struct Translation {
    channels: Arc<Channels>,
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
        neuzot_bus::verify(bus, ipc::NAME).await?;
        let (server, client) = UnixStream::pair()
            .map_err(|_| fdo::Error::Failed("Cannot open translation channel".into()))?;
        let active = self.channels.lease(Some(&server))
            .map_err(|_| fdo::Error::Failed("Translation service stopped".into()))?;
        let sessions = self.sessions.clone();
        let bus = bus.clone();
        tokio::task::spawn_blocking(move || {
            let (_slot, _active) = (slot, active);
            // Never log a failed frame, a document, or provider output.
            let _ = handle(server, &sessions, &bus);
        });
        Ok(OwnedFd::from(client).into())
    }
}

fn preference<T: serde::de::DeserializeOwned>(stream: &mut UnixStream) -> io::Result<T> {
    let edit = ipc::receive_for(stream, ipc::CONTROL_TIMEOUT, ipc::MAX_PREFERENCE)?;
    // Exactly one edit per live request. Discard queued extra messages or
    // an already abandoned request before starting the commit.
    if !ipc::stream::peer_waiting(stream) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(edit)
}

fn verify(bus: &Connection) -> io::Result<()> {
    neuzot_bus::verify_blocking(bus, ipc::NAME).map_err(io::Error::other)
}

fn log_failure(request: &'static str, error: &io::Error) -> neuzot_config::SaveFailure {
    use neuzot_config::SaveFailure;
    let reason = SaveFailure::classify(error);
    eprintln!("Translation1 request={request} failure={reason:?} kind={:?} stage={}",
        error.kind(), SaveFailure::stage(error));
    reason
}

fn handle(mut stream: UnixStream, sessions: &session::Sessions, bus: &Connection) -> io::Result<()> {
    let request = ipc::receive(&mut stream)?;
    verify(bus)?;
    let (operation, reply) = match request {
        Request::Translate => return sessions.translate(&mut stream, bus),
        Request::Catalog(backend) => return ipc::send(&mut stream, &sessions.catalog(&backend)),
        Request::Preference(ipc::Preference::Translation) => {
            let edit: preferences::Edit = preference(&mut stream)?;
            verify(bus)?;
            let result = preferences::commit_if(edit, |backend| sessions.catalog(backend), || verify(bus));
            ("preference/translation", result.map(|()| Reply::Saved))
        }
        Request::Preference(ipc::Preference::Popup) => {
            let edit: neuzot_popup_settings::Edit = preference(&mut stream)?;
            verify(bus)?;
            ("preference/popup", edit.commit().map(|()| Reply::Saved))
        }
        Request::Library(edit) => ("library", store::handle(edit, || verify(bus)).map(Reply::Library)),
        Request::MyDic(action) => ("mydic", mydic::handle(action, || verify(bus)).map(Reply::MyDic)),
    };
    ipc::send(&mut stream, &reply.unwrap_or_else(|error| {
        let reason = log_failure(operation, &error);
        if reason.busy() { Reply::Busy }
        else if reason.conflict() { Reply::Conflict }
        else { Reply::Failed }
    }))
}

#[tokio::main(worker_threads = 2)]
async fn main() -> zbus::Result<()> {
    let sessions = Arc::new(session::Sessions::new());
    let channels = Arc::new(Channels::new());
    let service = Translation {
        channels: channels.clone(),
        slots: Arc::new(Semaphore::new(12)),
        sessions: sessions.clone(),
    };
    // A broken optional view registration must not take down Translation1.
    let views = history::provider(channels.clone()).ok();
    let mut builder = zbus::connection::Builder::session()?
        .method_timeout(ipc::CONTROL_TIMEOUT)
        .serve_at(ipc::PATH, service)?;
    if let Some(provider) = &views {
        builder = builder.serve_at(neuzot_proto::view::PATH, provider.clone())?;
    } else {
        eprintln!("Translation history view disabled: invalid registration");
    }
    let Some(mut owner) = neuzot_bus::claim(builder, ipc::NAME).await? else { return Ok(()) };
    let bus = owner.connection().clone();
    let maintenance = async {
        loop {
            tokio::time::sleep(MAINTENANCE_INTERVAL).await;
            sessions.expire();
            if let Some(provider) = &views
                && (provider.reap(&bus).await.is_err() || !provider.idle_for(IDLE_TIMEOUT).unwrap_or(false))
            {
                continue;
            }
            if channels.retire_if_idle(IDLE_TIMEOUT) { break; }
        }
    };
    tokio::select! {
        biased;
        _ = owner.lost() => channels.retire(),
        _ = maintenance => bus.close().await?,
    }
    Ok(())
}
