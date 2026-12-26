//! AI provider keys are separate from searchable Secret Service objects.
//! The private protocol passes only provider IDs, status and socket descriptors.
pub(super) mod personal;
use super::*;
use neuzot_shell_common::{
    config::UiLanguage,
    keyhub::credentials::{self, MAX_KEY},
    services::ai_backend::{backend_display_name, is_supported_backend},
};
use private::PersonalData;
use std::{
    io::{IsTerminal, Read},
    os::fd::OwnedFd,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    time::timeout,
};
use vault::Records;

pub(super) struct Manager<D: Records>(pub(super) Shared<D>);
pub(super) struct System(pub(super) Shared);
pub(super) struct Personal(
    pub(super) Shared<PersonalData>,
    pub(super) Arc<tokio::sync::Notify>,
);

fn selected<D: Records>(state: &State<D>) -> Result<()> {
    state.unlocked()?;
    if D::PERSONAL != credentials::personal_configured()? {
        return Err(Error::AccessDenied);
    }
    Ok(())
}
const MANAGERS: &[&str] = &["neuzot-keyhub"];
const CONSUMERS: &[&str] = &["neuzot-drawer", "neuzot-mouse-popup"];
const TIMEOUT: Duration = Duration::from_secs(2);

async fn caller(conn: &Connection, header: &Header<'_>, allowed: &[&str]) -> Result<u32> {
    let sender = header.sender().ok_or(Error::AccessDenied)?;
    let pid = fdo::DBusProxy::new(conn)
        .await?
        .get_connection_unix_process_id(sender.clone().into())
        .await
        .map_err(|_| Error::AccessDenied)?;
    if !allowed
        .iter()
        .any(|name| credentials::peer_matches(pid, name).unwrap_or(false))
    {
        return Err(Error::AccessDenied);
    }
    Ok(pid)
}

fn channel(pid: u32, fd: zbus::zvariant::OwnedFd) -> Result<UnixStream> {
    use rustix::net::{SocketType, sockopt};
    let fd = OwnedFd::from(fd);
    let peer = sockopt::socket_peercred(&fd).map_err(|_| Error::AccessDenied)?;
    if peer.pid.as_raw_pid() as u32 != pid
        || peer.uid != rustix::process::geteuid()
        || sockopt::socket_type(&fd).ok() != Some(SocketType::STREAM)
    {
        return Err(Error::AccessDenied);
    }
    let stream = std::os::unix::net::UnixStream::from(fd);
    stream.set_nonblocking(true)?;
    Ok(UnixStream::from_std(stream)?)
}

fn provider(id: &str) -> Result<()> {
    is_supported_backend(id)
        .then_some(())
        .ok_or(Error::InvalidArgs)
}

async fn read_value(pid: u32, source: zbus::zvariant::OwnedFd) -> Result<Bytes> {
    let mut stream = channel(pid, source)?.take(MAX_KEY as u64 + 1);
    let mut value = Zeroizing::new(Vec::with_capacity(MAX_KEY + 1));
    timeout(TIMEOUT, stream.read_to_end(&mut value))
        .await
        .map_err(|_| Error::Failed)??;
    Ok(value)
}

#[interface(name = "org.neuzot.KeyHub1")]
impl<D: Records> Manager<D> {
    async fn status(
        &self,
        #[zbus(header)] h: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<(bool, Vec<String>)> {
        caller(
            conn,
            &h,
            &["neuzot-keyhub", "neuzot-drawer", "neuzot-mouse-popup"],
        )
        .await?;
        let state = self.0.lock().await;
        let ids = if state.vault.locked() {
            Vec::new()
        } else {
            state.vault.data().keys().keys().cloned().collect()
        };
        Ok((state.vault.locked(), ids))
    }

    async fn epoch(
        &self,
        #[zbus(header)] h: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<u64> {
        caller(conn, &h, MANAGERS).await?;
        Ok(self.0.lock().await.generation)
    }

    async fn revision(
        &self,
        #[zbus(header)] h: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<u64> {
        caller(conn, &h, MANAGERS).await?;
        let state = self.0.lock().await;
        selected(&state)?;
        Ok(state.generation)
    }

    async fn store(
        &self,
        request: &str,
        source: zbus::zvariant::OwnedFd,
        #[zbus(header)] h: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<()> {
        let (revision, id): (u64, &str) =
            serde_json::from_str(request).map_err(|_| Error::InvalidArgs)?;
        provider(id)?;
        let pid = caller(conn, &h, MANAGERS).await?;
        let value = read_value(pid, source).await?;
        if !credentials::valid_key(&value) {
            return Err(Error::InvalidArgs);
        }
        let mut state = self.0.lock().await;
        selected(&state)?;
        if state.generation != revision {
            return Err(Error::AccessDenied);
        }
        state.vault.edit(true, |db, key| {
            let sealed = crypto::seal(key, format!("api-key:{id}").as_bytes(), &value)?;
            db.keys_mut().insert(id.to_owned(), sealed);
            Ok(())
        })?;
        state.generation += 1;
        Ok(())
    }

    async fn remove(
        &self,
        revision: u64,
        id: &str,
        #[zbus(header)] h: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<()> {
        provider(id)?;
        caller(conn, &h, MANAGERS).await?;
        let mut state = self.0.lock().await;
        selected(&state)?;
        if state.generation != revision {
            return Err(Error::AccessDenied);
        }
        state.vault.edit(true, |db, _| {
            db.keys_mut()
                .remove(id)
                .map(drop)
                .ok_or_else(crypto::invalid)
        })?;
        state.generation += 1;
        Ok(())
    }

    async fn provide(
        &self,
        id: &str,
        target: zbus::zvariant::OwnedFd,
        #[zbus(header)] h: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<bool> {
        provider(id)?;
        let pid = caller(conn, &h, CONSUMERS).await?;
        let mut stream = channel(pid, target)?;
        let state = self.0.lock().await;
        selected(&state)?;
        let Some(value) = state.vault.api_key(id)? else {
            return Ok(false);
        };
        timeout(TIMEOUT, stream.write_all(&value))
            .await
            .map_err(|_| Error::Failed)??;
        stream.shutdown().await?;
        Ok(true)
    }
}

#[interface(name = "org.neuzot.KeyHub.System1")]
impl System {
    async fn list_applications(
        &self,
        #[zbus(header)] h: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<Vec<(String, String)>> {
        caller(conn, &h, &["neuzot-drawer"]).await?;
        let state = self.0.lock().await;
        state.unlocked()?;
        Ok(state
            .vault
            .data()
            .collections
            .values()
            .flat_map(|col| {
                col.items
                    .values()
                    .map(|item| (col.label.clone(), item.label.clone()))
            })
            .collect())
    }

    async fn lock_vault(
        &self,
        #[zbus(header)] h: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<()> {
        caller(conn, &h, MANAGERS).await?;
        let mut state = self.0.lock().await;
        state.seal()?;
        session::signal_lock(conn).await;
        service::locked_changed(conn, state.vault.data()).await;
        Ok(())
    }

    async fn unlock_vault(
        &self,
        request: &str,
        fd: zbus::zvariant::OwnedFd,
        #[zbus(header)] h: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<()> {
        let pid = caller(conn, &h, MANAGERS).await?;
        let password = read_value(pid, fd).await?;
        let lease = session::Lease::acquire().await?;
        let mut state = self.0.lock().await;
        if request != state.generation.to_string() || !state.vault.locked() {
            return Err(Error::AccessDenied);
        }
        state.authenticate(&password)?;
        session::arm(conn, &self.0, &mut state, lease);
        service::locked_changed(conn, state.vault.data()).await;
        Ok(())
    }
    async fn create_vault(
        &self,
        mode: &str,
        fd: zbus::zvariant::OwnedFd,
        #[zbus(header)] h: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<()> {
        let pid = caller(conn, &h, MANAGERS).await?;
        let password = read_value(pid, fd).await?;
        let state = self.0.lock().await;
        selected(&state)?;
        if !credentials::system_enabled()?
            || !(mode == "import" || mode == "empty" && state.vault.data().api_keys.is_empty())
        {
            return Err(Error::AccessDenied);
        }
        private::create(&password, Some(&state.vault))?;
        Ok(())
    }
}

#[interface(name = "org.neuzot.KeyHub.Personal1")]
impl Personal {
    async fn change_passphrase(
        &self,
        revision: u64,
        current: zbus::zvariant::OwnedFd,
        new: zbus::zvariant::OwnedFd,
        #[zbus(header)] h: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<()> {
        let pid = caller(conn, &h, MANAGERS).await?;
        let current = read_value(pid, current).await?;
        let new = read_value(pid, new).await?;
        let mut state = self.0.lock().await;
        selected(&state)?;
        if revision != state.generation || current.len() > MAX_KEY {
            return Err(Error::AccessDenied);
        }
        state.vault.change_passphrase(&current, &new)?;
        state.generation += 1;
        Ok(())
    }

    async fn lock_vault(
        &self,
        #[zbus(header)] h: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<()> {
        caller(conn, &h, MANAGERS).await?;
        let mut state = self.0.lock().await;
        state.seal()?;
        session::signal_lock(conn).await;
        Ok(())
    }

    async fn unlock_vault(
        &self,
        domain: &str,
        fd: zbus::zvariant::OwnedFd,
        #[zbus(header)] h: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<()> {
        let pid = caller(conn, &h, MANAGERS).await?;
        let password = read_value(pid, fd).await?;
        let lease = session::Lease::acquire().await?;
        let mut state = self.0.lock().await;
        if domain != state.generation.to_string() || !state.vault.locked() {
            return Err(Error::AccessDenied);
        }
        state.authenticate(&password)?;
        if let Err(err) = state.vault.purge_expired(vault::now()) {
            state.vault.lock();
            return Err(err.into());
        }
        session::arm(conn, &self.0, &mut state, lease);
        self.1.notify_one();
        Ok(())
    }

    async fn list_personal(
        &self,
        #[zbus(header)] h: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<Vec<credentials::PersonalSummary>> {
        caller(conn, &h, &["neuzot-keyhub", "neuzot-drawer"]).await?;
        let state = self.0.lock().await;
        state.unlocked()?;
        let now = vault::now();
        Ok(state
            .vault
            .data()
            .items
            .values()
            .map(|i| credentials::PersonalSummary {
                entry: i.entry.clone(),
                previous: i
                    .previous
                    .iter()
                    .rev()
                    .filter(|(_, p)| now < p.expires)
                    .map(|(&revision, p)| credentials::PasswordVersion {
                        revision,
                        replaced: p.replaced,
                        expires: p.expires,
                    })
                    .collect(),
            })
            .collect())
    }

    async fn store_personal(
        &self,
        metadata: &str,
        source: zbus::zvariant::OwnedFd,
        #[zbus(header)] h: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<()> {
        let pid = caller(conn, &h, MANAGERS).await?;
        let (revision, entry, days) =
            serde_json::from_str(metadata).map_err(|_| Error::InvalidArgs)?;
        let value = read_value(pid, source).await?;
        if value.is_empty()
            || value.len() > MAX_KEY
            || value.iter().any(|b| matches!(b, 0 | b'\r' | b'\n'))
            || std::str::from_utf8(&value).is_err()
        {
            return Err(Error::InvalidArgs);
        }
        personal::apply(&self.0, revision, entry, Some(value), days).await?;
        self.1.notify_one();
        Ok(())
    }

    async fn remove_personal(
        &self,
        revision: u64,
        entry: personal::Entry,
        #[zbus(header)] h: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<()> {
        caller(conn, &h, MANAGERS).await?;
        personal::apply(&self.0, revision, entry, None, 0).await
    }

    async fn reveal_personal(
        &self,
        request: &str,
        fd: zbus::zvariant::OwnedFd,
        #[zbus(header)] h: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<()> {
        let pid = caller(conn, &h, MANAGERS).await?;
        let (epoch, entry, previous): (u64, personal::Entry, Option<u64>) =
            serde_json::from_str(request).map_err(|_| Error::InvalidArgs)?;
        let mut stream = channel(pid, fd)?;
        let mut password = Zeroizing::new(Vec::with_capacity(MAX_KEY + 1));
        timeout(
            TIMEOUT,
            (&mut stream)
                .take(MAX_KEY as u64 + 1)
                .read_to_end(&mut password),
        )
        .await
        .map_err(|_| Error::Failed)??;
        let state = self.0.lock().await;
        state.unlocked()?;
        if state.generation != epoch
            || state.vault.data().items.get(&entry.id).map(|i| &i.entry) != Some(&entry)
        {
            return Err(Error::AccessDenied);
        }
        state.vault.reauthenticate(&password)?;
        let value = state
            .vault
            .personal_value(entry.id, previous, vault::now())?;
        timeout(TIMEOUT, stream.write_all(&value))
            .await
            .map_err(|_| Error::Failed)??;
        stream.shutdown().await?;
        Ok(())
    }
}

fn confirm_removal(proxy: &zbus::blocking::Proxy<'_>, name: &str) -> io::Result<()> {
    let question = match UiLanguage::current() {
        UiLanguage::Ko => format!("{name} 삭제할까요?"),
        UiLanguage::En => format!("Delete {name}?"),
    };
    dialog::Form::Confirm { title: &question }.open(Some(proxy))?;
    Ok(())
}

pub(super) fn command(args: &[String]) -> io::Result<()> {
    if args == ["unlock"] && credentials::personal_configured()? {
        return private::command(args);
    }
    let proxy = credentials::api_endpoint()?;
    let (locked, ids): (bool, Vec<String>) =
        proxy.call("Status", &()).map_err(|_| crypto::invalid())?;
    if args == ["status"] {
        println!(
            "{}",
            serde_json::json!({"locked": locked, "configured": ids})
        );
        return Ok(());
    }
    if args == ["unlock"] {
        if !locked {
            return Ok(());
        }
        return private::system_command(args);
    }
    let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
    let [op, id, options @ ..] = args else {
        return Err(invalid());
    };
    let revision: u64 = proxy.call("Revision", &()).map_err(|_| crypto::invalid())?;
    if op == "personal" && credentials::personal_configured()? && !locked {
        let personal = credentials::personal_manager(&proxy)?;
        return personal::command(&personal, revision, id, options);
    }
    if !is_supported_backend(id) {
        return Err(invalid());
    }
    if locked {
        return Err(io::Error::other("Unlock the KeyHub keyring first"));
    }
    let name = backend_display_name(id);
    match op.as_str() {
        "set" => {
            let key = if options == ["--stdin"] && !io::stdin().is_terminal() {
                let mut value = Zeroizing::new(Vec::with_capacity(MAX_KEY + 2));
                io::stdin()
                    .take(MAX_KEY as u64 + 2)
                    .read_to_end(&mut value)?;
                if value.last() == Some(&b'\n') {
                    value.pop();
                }
                value
            } else if options.is_empty() {
                let title = format!("{name} {}", UiLanguage::current().pick("API 키", "API key"));
                dialog::Form::Api { title: &title }
                    .open(Some(&proxy))?
                    .secret()?
            } else {
                return Err(invalid());
            };
            if !credentials::valid_key(&key) {
                return Err(invalid());
            }
            credentials::send_value(
                &proxy,
                "Store",
                &serde_json::to_string(&(revision, id))?,
                &key,
            )
        }
        "delete" if ids.contains(id) => {
            if options.is_empty() {
                confirm_removal(
                    &proxy,
                    &format!("{name} {}", UiLanguage::current().pick("API 키", "API key")),
                )?;
            } else if options != ["--yes"] {
                return Err(invalid());
            }
            proxy
                .call("Remove", &(revision, id))
                .map_err(|_| io::Error::other("Key removal failed"))
        }
        _ => Err(invalid()),
    }
}
