//! Read-only, per-topic views of the desktop. The first complete frame is the
//! query result. Keeping its stream open also subscribes to subsequent values.
use std::io;
use std::os::fd::OwnedFd;
use std::sync::OnceLock;
use std::time::Duration;

pub use neuzot_proto::desktop::{Appearance, AudioNode, Devices, Workspace};
use neuzot_proto::desktop::{DEVICES, Snapshot, THEME, WORKSPACE};
use neuzot_proto::{BUS_STORE, PATH_STORE};
use serde::de::DeserializeOwned;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::runtime::{Builder, Runtime};
use tokio::time::{sleep, timeout};
use zbus::zvariant::OwnedFd as BusFd;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
pub use neuzot_proto::desktop::FRAME_LIMIT;

pub trait Topic: DeserializeOwned + Send + 'static {
    const NAME: &'static str;
}

impl Topic for Appearance {
    const NAME: &'static str = THEME;
}
impl Topic for Devices {
    const NAME: &'static str = DEVICES;
}
impl Topic for Workspace {
    const NAME: &'static str = WORKSPACE;
}

/// Read bounded JSON lines from the compositor or the Store. A partial final
/// record cannot be used even if its prefix happens to be valid JSON.
pub async fn read_frame<T: DeserializeOwned>(
    reader: &mut (impl AsyncBufRead + Unpin),
) -> io::Result<T> {
    let mut bytes = Vec::new();
    reader
        .take(FRAME_LIMIT as u64)
        .read_until(b'\n', &mut bytes)
        .await?;
    if bytes.last() != Some(&b'\n') {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "incomplete desktop frame",
        ));
    }
    serde_json::from_slice(&bytes).map_err(|_| io::Error::other("invalid desktop frame"))
}

async fn open<T: Topic>() -> io::Result<BufReader<UnixStream>> {
    let connection = zbus::Connection::session()
        .await
        .map_err(io::Error::other)?;
    let mut sources = Vec::<BusFd>::new();
    let store = if T::NAME == WORKSPACE {
        // No compositor traffic while the Store is down. Hand the connected
        // source only to the owner identified for this subscription attempt.
        let bus = zbus::fdo::DBusProxy::new(&connection)
            .await
            .map_err(io::Error::other)?;
        let owner = bus
            .get_name_owner(BUS_STORE.try_into().map_err(io::Error::other)?)
            .await
            .map_err(io::Error::other)?;
        // The Store never resolves a caller-supplied path or ambient display.
        let mut source = UnixStream::connect(crate::comp_ipc::neuzot_comp_socket_path()).await?;
        let display = std::env::var("WAYLAND_DISPLAY").map_err(io::Error::other)?;
        if display.is_empty() || display.contains(char::is_whitespace) {
            return Err(io::Error::other("invalid Wayland display"));
        }
        source
            .write_all(format!("watch-desktop {display}\n").as_bytes())
            .await?;
        sources.push(OwnedFd::from(source.into_std()?).into());
        Some(owner)
    } else {
        None
    };
    let reply = connection
        .call_method(
            Some(store.as_ref().map_or(BUS_STORE, |owner| owner.as_str())),
            PATH_STORE,
            Some(BUS_STORE),
            "SubscribeDesktop",
            &(T::NAME, sources),
        )
        .await
        .map_err(io::Error::other)?;
    let fd = reply
        .body()
        .deserialize::<BusFd>()
        .map_err(io::Error::other)?;
    let stream = std::os::unix::net::UnixStream::from(OwnedFd::from(fd));
    stream.set_nonblocking(true)?;
    Ok(BufReader::new(UnixStream::from_std(stream)?))
}

async fn initial<T: Topic>() -> io::Result<(BufReader<UnixStream>, Snapshot<T>)> {
    timeout(CONNECT_TIMEOUT, async {
        let mut reader = open::<T>().await?;
        let first = read_frame::<Snapshot<T>>(&mut reader).await?;
        Ok((reader, first))
    })
    .await?
}

pub async fn query<T: Topic>() -> io::Result<T> {
    Ok(initial::<T>().await?.1.value)
}

#[must_use = "keep this handle for the lifetime of the subscriber"]
pub struct Subscription(tokio::task::JoinHandle<()>);

impl Drop for Subscription {
    fn drop(&mut self) {
        self.0.abort();
    }
}

// One shared I/O worker even in applications without a Tokio runtime (calloop/egui).
fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("desktop-state")
            .enable_all()
            .build()
            .expect("desktop state runtime")
    })
}

/// Enqueue the value onto the application's event loop. Return false if the UI
/// is gone. Reconnects never replay an action or depend on a previous revision.
pub fn subscribe<T: Topic>(mut emit: impl FnMut(T) -> bool + Send + 'static) -> Subscription {
    Subscription(runtime().spawn(async move {
        let mut delay = Duration::from_millis(100);
        loop {
            if let Ok((mut frames, first)) = initial::<T>().await {
                delay = Duration::from_millis(100);
                if !consume(&mut frames, first, &mut emit).await {
                    return;
                }
            }
            sleep(delay).await;
            delay = (delay * 2).min(Duration::from_secs(3));
        }
    }))
}

async fn consume<T: Topic>(
    reader: &mut (impl AsyncBufRead + Unpin),
    first: Snapshot<T>,
    emit: &mut (impl FnMut(T) -> bool + Send),
) -> bool {
    let mut revision = first.revision;
    if !emit(first.value) {
        return false;
    }
    // The cursor belongs to this socket. A gap is safe because every frame is
    // a complete view. EOF, invalid data or a truncated frame starts a new epoch.
    while let Ok(next) = read_frame::<Snapshot<T>>(reader).await {
        if next.revision > revision {
            revision = next.revision;
            if !emit(next.value) {
                return false;
            }
        }
    }
    true
}

/// A best-effort request to *observe* a device change now. No device command,
/// argument or OSD is carried across the bus or saved for a later connection.
pub fn refresh_devices() {
    runtime().spawn(async {
        let _ = timeout(CONNECT_TIMEOUT, async {
            let conn = zbus::Connection::session().await?;
            conn.call_method(
                Some(BUS_STORE),
                PATH_STORE,
                Some(BUS_STORE),
                "RefreshDesktopDevices",
                &(),
            )
            .await
        })
        .await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(revision: u64, intensity: u8) -> Snapshot<Appearance> {
        Snapshot {
            revision,
            value: Appearance {
                light: false,
                accent: [intensity; 3],
            },
        }
    }

    #[tokio::test]
    async fn dropped_duplicate_reordered_and_truncated_frames_then_restart() {
        let mut bytes = Vec::new();
        for (rev, value) in [(4, 4), (4, 99), (2, 98), (5, 5)] {
            serde_json::to_writer(&mut bytes, &sample(rev, value)).unwrap();
            bytes.push(b'\n');
        }
        serde_json::to_writer(&mut bytes, &sample(6, 96)).unwrap(); // EOF before newline
        let mut received = Vec::new();
        let mut emit = |state: Appearance| {
            received.push(state.accent[0]);
            true
        };
        assert!(consume(&mut bytes.as_slice(), sample(1, 1), &mut emit).await);
        assert!(consume(&mut &b""[..], sample(1, 6), &mut emit).await);
        assert_eq!(received, [1, 4, 5, 6]);
    }

    #[tokio::test]
    async fn rejects_unbounded_or_invalid_frames_without_logging_body() {
        let bytes = vec![b'!'; FRAME_LIMIT + 1];
        assert!(
            read_frame::<Workspace>(&mut bytes.as_slice())
                .await
                .is_err()
        );
        let err = read_frame::<Devices>(&mut &b"private-body\n"[..])
            .await
            .unwrap_err();
        assert!(!err.to_string().contains("private-body"));
    }
}
