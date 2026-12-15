//! An authorization is valid for one unlocked interval. Reopening the screen
//! cannot revive a socket the compositor closed, or a cancelled request.
use super::*;
use neuzot_shell_common::{keyhub::credentials, mango_ipc::neuzot_comp_socket_path, paths};
use std::{fs, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    time::timeout,
};
use zbus::zvariant::OwnedFd;

const LOCK_MARKER: &str = "neuzot-keyhub-locked";
const LOGIND: &str = "org.freedesktop.login1";

pub(super) struct Lease {
    screen: Option<UnixStream>,
    sleep: Option<(zbus::proxy::SignalStream<'static>, OwnedFd)>,
}

impl Lease {
    pub(super) async fn acquire() -> Result<Self> {
        timeout(Duration::from_secs(2), async {
            let path = neuzot_comp_socket_path();
            let neuzot = std::env::var("XDG_CURRENT_DESKTOP")
                .is_ok_and(|s| s.split(':').any(|v| v.eq_ignore_ascii_case("neuzot")));
            // Bare, non-desktop private buses have no compositor.
            let screen =
                if neuzot || path.try_exists()? || std::env::var_os("NEUZOT_COMP_SOCK").is_some() {
                    let mut stream = UnixStream::connect(path).await?;
                    let pid = stream.peer_cred()?.pid().ok_or(Error::AccessDenied)?;
                    if !credentials::peer_matches(pid as u32, "neuzot-comp")? {
                        return Err(Error::AccessDenied);
                    }
                    stream.write_all(b"hold-unlocked\n").await?;
                    let mut ready = [0; 3];
                    stream.read_exact(&mut ready).await?;
                    if &ready != b"ok\n" {
                        return Err(Error::IsLocked);
                    }
                    Some(stream)
                } else {
                    None
                };
            let sleep = if std::env::var_os("DBUS_SYSTEM_BUS_ADDRESS").is_some()
                || std::path::Path::new("/run/dbus/system_bus_socket").try_exists()?
            {
                let conn = Connection::system().await?;
                let manager = zbus::Proxy::new(
                    &conn,
                    LOGIND,
                    "/org/freedesktop/login1",
                    "org.freedesktop.login1.Manager",
                )
                .await?;
                let events = manager.receive_signal("PrepareForSleep").await?;
                let inhibitor: OwnedFd = manager
                    .call(
                        "Inhibit",
                        &("sleep", "Neuzot KeyHub", "Lock stored credentials", "delay"),
                    )
                    .await?;
                if manager.get_property::<bool>("PreparingForSleep").await? {
                    return Err(Error::IsLocked);
                }
                Some((events, inhibitor))
            } else {
                None
            };
            Ok(Self { screen, sleep })
        })
        .await
        .map_err(|_| Error::Failed)?
    }

    pub(super) async fn expired(&mut self) {
        tokio::select! {
            _ = async {
                if let Some(screen) = &mut self.screen {
                    let _ = screen.read_u8().await;
                } else { std::future::pending::<()>().await }
            } => (),
            _ = async {
                if let Some((events, _)) = &mut self.sleep {
                    let _ = events.next().await;
                } else { std::future::pending::<()>().await }
            } => (),
        }
    }
}

// Revocation happens before notifying observers, and never depends on their
// availability. A session lock is also sticky across daemon restarts.
impl<D: vault::Records> State<D> {
    pub(super) fn seal(&mut self) -> Result<()> {
        self.generation += 1;
        self.vault.lock();
        self.access.send_replace(false);
        if !D::PERSONAL {
            vault::private_file(&paths::runtime_dir().join(LOCK_MARKER), true)?;
        }
        Ok(())
    }

    pub(super) fn authenticate(&mut self, password: &[u8]) -> Result<()> {
        self.vault.unlock(password)?;
        if !D::PERSONAL {
            let marker = paths::runtime_dir().join(LOCK_MARKER);
            if let Err(e) = fs::remove_file(marker)
                && e.kind() != io::ErrorKind::NotFound
            {
                self.vault.lock();
                return Err(e.into());
            }
        }
        Ok(())
    }
}

pub(super) async fn start<D: vault::Records>(conn: &Connection, shared: &Shared<D>) -> Result<()> {
    if !D::PERSONAL && paths::runtime_dir().join(LOCK_MARKER).try_exists()? {
        shared.lock().await.seal()?;
        return Ok(());
    }
    match Lease::acquire().await {
        Ok(lease) => arm(conn, shared, &mut *shared.lock().await, lease),
        Err(_) if !D::PERSONAL => shared.lock().await.seal()?,
        Err(e) => return Err(e),
    }
    Ok(())
}

pub(super) fn arm<D: vault::Records>(
    conn: &Connection,
    shared: &Shared<D>,
    state: &mut State<D>,
    mut lease: Lease,
) {
    state.access.send_replace(true);
    let mut cancelled = state.access.subscribe();
    let shared = shared.clone();
    let conn = conn.clone();
    tokio::spawn(async move {
        tokio::select! {
            biased;
            _ = cancelled.changed() => return,
            _ = lease.expired() => (),
        }
        let mut state = shared.lock().await;
        if cancelled.has_changed().unwrap_or(true) {
            return;
        }
        let _ = state.seal();
        // Release the sleep inhibitor as soon as the decryption key is gone.
        drop(lease);
        drop(state);
        signal_lock(&conn).await;
    });
}

pub(super) async fn signal_lock(conn: &Connection) {
    let _ = conn
        .emit_signal(
            None::<&str>,
            credentials::OBJECT,
            "org.neuzot.KeyHub1",
            "Locked",
            &(),
        )
        .await;
}
