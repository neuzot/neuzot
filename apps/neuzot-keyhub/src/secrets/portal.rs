//! The XDG portal identifies the app. A regular client may not choose another
//! app's ID by calling this backend directly.
use super::*;
use rustix::fs::{FileType, OFlags, fcntl_getfl, fcntl_setfl, fstat};
use std::{os::fd::OwnedFd, time::Duration};
use tokio::sync::Notify;

pub(super) struct Portal(pub Shared);
pub(super) const DESKTOP: &str = "/org/freedesktop/portal/desktop";

struct Request {
    sender: String,
    cancelled: Arc<Notify>,
}

#[interface(name = "org.freedesktop.impl.portal.Request")]
impl Request {
    fn close(&self, #[zbus(header)] header: Header<'_>) -> Result<()> {
        if owner(&header)? != self.sender {
            return Err(Error::AccessDenied);
        }
        self.cancelled.notify_one();
        Ok(())
    }
}

// Only examine the original offline oo7 snapshot or the pre-separation
// format, never reinterpret a record created by a live Secret Service client.
pub(super) fn separate_legacy_tokens(db: &mut Database, key: &crypto::Key) -> io::Result<()> {
    let mut candidates = HashMap::new();
    let mut counts = HashMap::new();
    for (&cid, col) in &db.collections {
        for (&id, item) in &col.items {
            let Some(app) = item.attrs.get("app_id") else {
                continue;
            };
            *counts.entry(app.clone()).or_insert(0usize) += 1;
            // Unknown binary candidates must not silently turn into new tokens.
            if item.mime != "application/octet-stream"
                && !item.label.starts_with("Secret Portal token for ")
            {
                continue;
            }
            if !valid_app(app)
                || item.label != format!("Secret Portal token for {app}")
                || item.mime != "application/octet-stream"
                || !item
                    .attrs
                    .keys()
                    .all(|a| matches!(a.as_str(), "app_id" | "xdg:schema" | "xdg:content-type"))
                || item
                    .attrs
                    .get("xdg:schema")
                    .is_some_and(|v| v != "org.freedesktop.Secret.Generic")
                || item
                    .attrs
                    .get("xdg:content-type")
                    .is_some_and(|v| v != &item.mime)
                || db.portal_keys.contains_key(app)
                || candidates.insert(app.clone(), (cid, id)).is_some()
            {
                return Err(crypto::invalid());
            }
        }
    }
    for (app, (cid, id)) in candidates {
        if counts[&app] != 1 {
            return Err(crypto::invalid());
        }
        let item = db
            .change(cid)?
            .items
            .remove(&id)
            .ok_or_else(crypto::invalid)?;
        let value = item.value(id, key)?;
        if value.len() != 64 {
            return Err(crypto::invalid());
        }
        let context = format!("portal:{app}");
        let sealed = crypto::seal(key, context.as_bytes(), &value)?;
        if !openssl::memcmp::eq(&crypto::open(key, context.as_bytes(), &sealed)?, &value) {
            return Err(crypto::invalid());
        }
        db.portal_keys.insert(app, sealed);
    }
    db.portal_version = 1;
    Ok(())
}

fn valid_app(app: &str) -> bool {
    !app.is_empty() && app.len() <= 255 && !app.chars().any(char::is_control)
}

impl Portal {
    async fn token(&self, app: &str) -> Result<Bytes> {
        let mut state = self.0.lock().await;
        state.unlocked()?;
        if let Some(token) = state.vault.portal_key(app)? {
            return Ok(token);
        }
        // A legacy-looking but unrecognized record needs manual resolution.
        // An app may not seed a portal key by forging searchable attributes.
        if state.vault.data().collections.values().any(|c| {
            c.items
                .values()
                .any(|i| i.attrs.get("app_id").is_some_and(|id| id == app))
        }) {
            return Err(Error::Failed);
        }
        let value = crypto::portal_key()?;
        state.vault.edit(true, |db, key| {
            let token = crypto::seal(key, format!("portal:{app}").as_bytes(), &value)?;
            db.portal_keys.insert(app.into(), token);
            Ok(())
        })?;
        Ok(value)
    }

    async fn deliver(&self, conn: &Connection, app: &str, fd: OwnedFd, cancelled: &Notify) -> u32 {
        let (epoch, locked) = {
            let state = self.0.lock().await;
            (state.generation, state.vault.locked())
        };
        if locked {
            let opened = tokio::select! {
                _ = cancelled.notified() => return 1,
                value = prompt::wait_for_unlock(conn, &self.0, epoch) => value,
            };
            if !opened {
                return 1;
            }
        }
        let mut access = {
            let state = self.0.lock().await;
            if state.generation != epoch || state.unlocked().is_err() {
                return 2;
            }
            state.access.subscribe()
        };
        let Ok(value) = self.token(app).await else {
            return 2;
        };
        tokio::select! {
            biased;
            _ = cancelled.notified() => 1,
            _ = access.changed() => 1,
            sent = tokio::time::timeout(Duration::from_secs(2), send_token(fd, &value)) => {
                if matches!(sent, Ok(Ok(()))) { 0 } else { 2 }
            },
        }
    }
}

#[interface(name = "org.freedesktop.impl.portal.Secret")]
impl Portal {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }

    async fn retrieve_secret(
        &self,
        handle: Path,
        app_id: &str,
        fd: zbus::zvariant::OwnedFd,
        _options: Props,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(u32, Props)> {
        let bus = fdo::DBusProxy::new(conn).await?;
        let name = "org.freedesktop.portal.Desktop"
            .try_into()
            .map_err(|_| Error::Failed)?;
        let peer = bus
            .get_name_owner(name)
            .await
            .map_err(|_| Error::AccessDenied)?;
        if peer.as_str() != owner(&header)? {
            return Err(Error::AccessDenied);
        }
        if !handle
            .as_str()
            .starts_with("/org/freedesktop/portal/desktop/request/")
            || !valid_app(app_id)
        {
            return Err(Error::InvalidArgs);
        }
        let fd: OwnedFd = fd.into();
        let mode = fstat(&fd).map_err(|_| Error::InvalidArgs)?.st_mode;
        if !matches!(
            FileType::from_raw_mode(mode),
            FileType::Fifo | FileType::Socket
        ) {
            return Err(Error::InvalidArgs);
        }
        let cancelled = Arc::new(Notify::new());
        let request = Request {
            sender: peer.to_string(),
            cancelled: cancelled.clone(),
        };
        if !conn.object_server().at(&handle, request).await? {
            return Err(Error::InvalidArgs);
        }
        let result = self.deliver(conn, app_id, fd, &cancelled).await;
        conn.object_server().remove::<Request, _>(&handle).await?;
        Ok((result, Props::new()))
    }
}

async fn send_token(fd: OwnedFd, mut data: &[u8]) -> io::Result<()> {
    if data.is_empty() || data.len() > 4096 {
        return Err(crypto::invalid());
    }
    let flags = fcntl_getfl(&fd)?;
    fcntl_setfl(&fd, flags | OFlags::NONBLOCK)?;
    // SAFETY: AsyncFd has exclusive ownership of this OwnedFd. It cannot be
    // closed or replaced before deregistration.
    let stream = unsafe { tokio::io::unix::AsyncFd::register(fd)? };
    while !data.is_empty() {
        let count = stream
            .async_io(tokio::io::Interest::WRITABLE, |s| {
                rustix::io::write(s, data).map_err(Into::into)
            })
            .await?;
        if count == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        data = &data[count..];
    }
    Ok(())
}
