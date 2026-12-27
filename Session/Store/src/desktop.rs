//! In-memory desktop topics have no database dependency. The Store never
//! executes a window/device command, nor does it persist or log these values.
use std::io;
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime};

use neuzot_proto::desktop::{Appearance, DEVICES, Devices, Snapshot, THEME, WORKSPACE, Workspace};
use neuzot_shell_common::{
    config,
    desktop::{FRAME_LIMIT, read_frame},
    paths, theme,
};
use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::watch;
use tokio::time::timeout;
use zbus::{fdo, zvariant::OwnedFd as BusFd};

type Slot<T> = Option<Snapshot<T>>;

fn publish<T: PartialEq>(slot: &watch::Sender<Slot<T>>, value: T) {
    slot.send_if_modified(|old| {
        if old.as_ref().is_some_and(|last| last.value == value) {
            return false;
        }
        let revision = old.as_ref().map_or(1, |last| last.revision + 1);
        *old = Some(Snapshot { revision, value });
        true
    });
}

// Each observer serializes its own read-only probes. A hint arriving during a
// probe stays queued, and a burst of hints requires at most one follow-up.
struct Observer<T> {
    values: Arc<Mutex<watch::Sender<Slot<T>>>>,
    refresh: mpsc::SyncSender<()>,
}

impl<T: PartialEq + Send + Sync + 'static> Observer<T> {
    fn new(interval: Duration, mut probe: impl FnMut(bool) -> Option<T> + Send + 'static) -> Self {
        let values = Arc::new(Mutex::new(watch::channel(None).0));
        let (refresh, hints) = mpsc::sync_channel(1);
        let active = values.clone();
        std::thread::spawn(move || {
            loop {
                let idle = active.lock().unwrap().receiver_count() == 0;
                let forced = if idle {
                    if hints.recv().is_err() {
                        break;
                    }
                    true
                } else {
                    match hints.recv_timeout(interval) {
                        Ok(()) => true,
                        Err(mpsc::RecvTimeoutError::Timeout) => false,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                };
                // Do not hold the lock across either hardware or settings I/O.
                let slot = active.lock().unwrap().clone();
                if slot.receiver_count() > 0
                    && let Some(value) = probe(forced)
                {
                    publish(&slot, value);
                }
            }
        });
        Self { values, refresh }
    }

    fn subscribe(&self) -> watch::Receiver<Slot<T>> {
        let mut active = self.values.lock().unwrap();
        if active.receiver_count() == 0 {
            // Sampling pauses when nobody is listening. Start with an empty
            // slot so a one-shot query cannot see a pre-idle result. A probe
            // still in progress can only publish into the abandoned slot.
            *active = watch::channel(None).0;
        }
        let rx = active.subscribe();
        let _ = self.refresh.try_send(());
        rx
    }
}

// A CSS background edit or a switch to automatic mode can leave the public
// colors unchanged. Advance the revision so the drawer can refresh its local
// palette. File metadata stays in the Store, outside the wire format.
#[derive(PartialEq, Serialize)]
#[serde(transparent)]
struct AppearanceSample {
    value: Appearance,
    #[serde(skip)]
    palette: [Option<SystemTime>; 4],
    #[serde(skip)]
    ui_path: std::path::PathBuf,
}

fn appearance() -> Observer<AppearanceSample> {
    let config = paths::config_home();
    let drawer = paths::drawer_state();
    let colors = theme::colors_css_path();
    let gtk = config.join("gtk-3.0/settings.ini");
    let inputs = [
        config.join("dconf/user"),
        config.join("zed/settings.json"),
        config.join("zed/themes"),
    ];
    let mut last = None;
    let mut checked = Instant::now();
    Observer::new(Duration::from_millis(500), move |forced| {
        let modified =
            |p: &std::path::PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        // Migration can preserve the legacy file's modification time.
        let ui_path = config::ui_config_path();
        let stamp = (
            [&drawer, &ui_path, &colors, &gtk].map(modified),
            inputs.each_ref().map(modified),
            ui_path,
        );
        // Also recover changes from non-file-backed GSettings providers. Do not
        // spawn gsettings on every tick, or run it on the bus dispatch thread.
        if !forced && last.as_ref() == Some(&stamp) && checked.elapsed() < Duration::from_secs(60) {
            return None;
        }
        last = Some(stamp.clone());
        checked = Instant::now();
        Some(AppearanceSample {
            value: theme::observe_appearance(),
            palette: stamp.0,
            ui_path: stamp.2,
        })
    })
}

pub struct Desktop {
    appearance: Observer<AppearanceSample>,
    devices: Observer<Devices>,
}

impl Desktop {
    pub fn new() -> Self {
        Self {
            appearance: appearance(),
            devices: Observer::new(Duration::from_secs(2), |_| {
                Some(neuzot_device_controls::observe())
            }),
        }
    }
}

#[zbus::interface(name = "org.neuzot.Store")]
impl Desktop {
    fn refresh_desktop_devices(&self) {
        let _ = self.devices.refresh.try_send(());
    }

    fn subscribe_desktop(&self, topic: &str, mut sources: Vec<BusFd>) -> fdo::Result<BusFd> {
        let failed = |err: io::Error| fdo::Error::Failed(err.to_string());
        let (writer, client) = UnixStream::pair().map_err(failed)?;
        match (topic, sources.len()) {
            (THEME, 0) => {
                tokio::spawn(serve(writer, self.appearance.subscribe()));
            }
            (DEVICES, 0) => {
                tokio::spawn(serve(writer, self.devices.subscribe()));
            }
            (WORKSPACE, 1) => {
                // A fresh private slot, never a lookup by caller-provided session ID.
                let source =
                    std::os::unix::net::UnixStream::from(OwnedFd::from(sources.pop().unwrap()));
                source.peer_addr().map_err(failed)?;
                source.set_nonblocking(true).map_err(failed)?;
                let source = UnixStream::from_std(source).map_err(failed)?;
                tokio::spawn(workspace(source, writer));
            }
            _ => {
                return Err(fdo::Error::InvalidArgs(
                    "invalid desktop topic or source".into(),
                ));
            }
        }
        Ok(OwnedFd::from(client.into_std().map_err(failed)?).into())
    }
}

async fn workspace(source: UnixStream, writer: UnixStream) {
    let (slot, rx) = watch::channel(None);
    let mut reader = BufReader::new(source);
    // Either endpoint closing tears down this entire session subscription.
    tokio::select! {
        _ = serve(writer, rx) => {}
        _ = async {
            while let Ok(mut view) = read_frame::<Workspace>(&mut reader).await {
                if !(1..=9).contains(&view.workspace) || view.layout.is_empty() { break; }
                view.clients.sort_by_key(|w| (!w.is_visible, w.workspace));
                publish(&slot, view);
            }
        } => {}
    }
}

async fn serve<T: Serialize>(
    mut socket: UnixStream,
    mut values: watch::Receiver<Slot<T>>,
) -> io::Result<()> {
    let mut byte = [0];
    loop {
        // Mark precisely the serialized value as seen. A concurrent publish
        // (including one during the initial write) makes changed() ready.
        let next = values
            .borrow_and_update()
            .as_ref()
            .map(serde_json::to_vec)
            .transpose()?;
        if let Some(mut bytes) = next {
            if bytes.len() >= FRAME_LIMIT {
                return Ok(());
            }
            bytes.push(b'\n');
            timeout(Duration::from_secs(2), socket.write_all(&bytes)).await??;
        }
        tokio::select! {
            _ = socket.read(&mut byte) => return Ok(()),
            changed = values.changed() => if changed.is_err() { return Ok(()); },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_only_change_advances_revision_without_exposing_file_metadata() {
        let (values, rx) = watch::channel(None);
        let value = Appearance {
            light: false,
            accent: [0x17, 0xba, 0x81],
        };
        for (stamp, path) in [
            (None, "legacy"),
            (Some(SystemTime::UNIX_EPOCH), "legacy"),
            (Some(SystemTime::UNIX_EPOCH), "user"),
            (Some(SystemTime::UNIX_EPOCH), "user"),
        ] {
            publish(
                &values,
                AppearanceSample {
                    value,
                    palette: [stamp; 4],
                    ui_path: path.into(),
                },
            );
        }
        let current = rx.borrow();
        let current = current.as_ref().unwrap();
        assert_eq!(current.revision, 3);
        assert_eq!(
            serde_json::to_value(&current.value).unwrap(),
            serde_json::to_value(value).unwrap()
        );
    }

    #[tokio::test]
    async fn subscribe_before_first_read_and_coalesce_without_losing_last_change() {
        let (values, rx) = watch::channel(None);
        let (writer, reader) = UnixStream::pair().unwrap();
        let mut reader = BufReader::new(reader);
        // A change lands after registration and before the first query.
        publish(&values, 1);
        publish(&values, 2);
        let server = tokio::spawn(serve(writer, rx));
        let first: Snapshot<i32> = read_frame(&mut reader).await.unwrap();
        assert_eq!((first.revision, first.value), (2, 2));
        publish(&values, 2);
        publish(&values, 3);
        publish(&values, 4);
        let last: Snapshot<i32> = read_frame(&mut reader).await.unwrap();
        assert_eq!((last.revision, last.value), (4, 4));
        drop(reader);
        timeout(Duration::from_secs(1), server)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(values.receiver_count(), 0);
    }

    #[tokio::test]
    async fn update_while_the_initial_frame_is_in_flight_is_delivered() {
        let (values, rx) = watch::channel(None);
        let (writer, reader) = UnixStream::pair().unwrap();
        let mut reader = BufReader::new(reader);
        publish(&values, "a".repeat(1024 * 1024));
        let server = tokio::spawn(serve(writer, rx));
        // Observe the first byte without consuming it. The subscriber is
        // registered, but it has not yet read the initial snapshot.
        use tokio::io::AsyncBufReadExt;
        timeout(Duration::from_secs(2), async {
            assert!(!reader.fill_buf().await.unwrap().is_empty());
            publish(&values, String::from("latest"));
            let first: Snapshot<String> = read_frame(&mut reader).await.unwrap();
            let second: Snapshot<String> = read_frame(&mut reader).await.unwrap();
            assert_eq!(first.revision, 1);
            assert_eq!(second.value, "latest");
            drop(reader);
            server.await.unwrap().unwrap();
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn first_query_after_an_idle_period_cannot_return_an_abandoned_sample() {
        let mut count = 0;
        let observer = Observer::new(Duration::from_secs(60), move |_| {
            count += 1;
            Some(count)
        });
        for expected in [1, 2] {
            let mut rx = observer.subscribe();
            timeout(Duration::from_secs(2), rx.changed())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(rx.borrow_and_update().as_ref().unwrap().value, expected);
        }
    }

    #[tokio::test]
    async fn workspace_requires_its_own_source() {
        let desktop = Desktop::new();
        assert!(desktop.subscribe_desktop(WORKSPACE, vec![]).is_err());
        let (source, _other) = std::os::unix::net::UnixStream::pair().unwrap();
        assert!(
            desktop
                .subscribe_desktop(THEME, vec![OwnedFd::from(source).into()])
                .is_err()
        );
    }

    #[tokio::test]
    async fn desktop_query_matches_the_first_subscribed_value() {
        use neuzot_proto::{BUS_STORE, PATH_STORE};
        use neuzot_shell_common::desktop::{self, Appearance};

        // Give the public session client its own bus without modifying the
        // environment of other tests or inheriting any user settings.
        const CHILD: &str = "NEUZOT_PRIVATE_VIEW_TEST";
        if std::env::var_os(CHILD).is_none() {
            let run = std::process::Command::new("dbus-run-session")
                .arg("--")
                .arg(std::env::current_exe().unwrap())
                .arg("--exact")
                .arg(std::thread::current().name().unwrap())
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("HOME", "/dev/null")
                .env("GSETTINGS_BACKEND", "memory")
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(run.success());
            return;
        }
        assert_eq!(std::env::var("HOME").as_deref(), Ok("/dev/null"));
        let _server = zbus::connection::Builder::session()
            .unwrap()
            .name(BUS_STORE)
            .unwrap()
            .serve_at(PATH_STORE, Desktop::new())
            .unwrap()
            .build()
            .await
            .unwrap();
        let queried = desktop::query::<Appearance>().await.unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let _view = desktop::subscribe(move |value: Appearance| tx.try_send(value).is_ok());
        let received = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap();
        assert_eq!(received, Some(queried));
    }
}
