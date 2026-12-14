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

impl Portal {
    async fn token(&self, conn: &Connection, app: &str) -> Result<Bytes> {
        let mut state = self.0.lock().await;
        state.unlocked()?;
        let db = state.vault.data();
        let attrs = Attributes::from([("app_id".into(), app.into())]);
        // Preserve existing portal tokens during migration. Never guess between
        // unrelated records or hand another type of credential to a sandbox.
        let mut candidate = None;
        for (&cid, col) in &db.collections {
            for (&id, item) in &col.items {
                if item.matches(&attrs) && candidate.replace((cid, id, item)).is_some() {
                    return Err(Error::Failed);
                }
            }
        }
        if let Some((cid, id, item)) = candidate {
            if item.mime != "application/octet-stream"
                || !item
                    .attrs
                    .keys()
                    .all(|a| matches!(a.as_str(), "app_id" | "xdg:schema" | "xdg:content-type"))
                || item
                    .attrs
                    .get("xdg:schema")
                    .is_some_and(|v| v != "org.freedesktop.Secret.Generic")
            {
                return Err(Error::Failed);
            }
            let value = state.vault.value(cid, id)?;
            if value.len() != 64 {
                return Err(Error::Failed);
            }
            return Ok(value);
        }
        let cid = db.alias("default").unwrap_or(LOGIN);
        let input = vault::ItemInput {
            label: format!("Secret Portal token for {app}"),
            attrs,
            mime: "application/octet-stream".into(),
            value: crypto::portal_key()?,
        };
        let (id, _) = state
            .vault
            .edit(true, |db, key| db.put(key, cid, input, false))?;
        ItemObject::register(conn, &self.0, cid, id).await?;
        collection::notify(
            conn,
            state.vault.data(),
            cid,
            id,
            collection::Event::Created,
        )
        .await?;
        Ok(state.vault.value(cid, id)?)
    }

    async fn deliver(&self, conn: &Connection, app: &str, fd: OwnedFd, cancelled: &Notify) -> u32 {
        let locked_at = {
            let state = self.0.lock().await;
            state.vault.locked().then_some(state.generation)
        };
        if let Some(generation) = locked_at {
            let input = tokio::select! {
                _ = cancelled.notified() => return 1,
                value = prompt::ask_unlock() => value,
            };
            let Some(password) = input else { return 1 };
            let mut state = self.0.lock().await;
            if state.generation != generation || state.vault.unlock(&password).is_err() {
                return 2;
            }
            service::locked_changed(conn, state.vault.data()).await;
        }
        let Ok(value) = self.token(conn, app).await else {
            return 2;
        };
        tokio::select! {
            biased;
            _ = cancelled.notified() => 1,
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
            || app_id.is_empty()
            || app_id.len() > 255
            || app_id.chars().any(char::is_control)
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
