//! AI provider keys are separate from searchable Secret Service objects.
//! The private protocol passes only provider IDs, status and socket descriptors.
use super::*;
use neuzot_shell_common::{
    config::UiLanguage,
    keyhub::credentials::{self, MAX_KEY},
    services::ai_backend::{backend_display_name, is_supported_backend},
};
use std::{
    io::{IsTerminal, Read},
    os::fd::OwnedFd,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    time::timeout,
};

pub(super) struct Manager(pub(super) Shared);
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

#[interface(name = "org.neuzot.KeyHub1")]
impl Manager {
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
            state.vault.data().api_keys.keys().cloned().collect()
        };
        Ok((state.vault.locked(), ids))
    }

    async fn store(
        &self,
        id: &str,
        source: zbus::zvariant::OwnedFd,
        #[zbus(header)] h: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<()> {
        provider(id)?;
        let pid = caller(conn, &h, MANAGERS).await?;
        let mut stream = channel(pid, source)?.take(MAX_KEY as u64 + 1);
        let mut value = Zeroizing::new(Vec::with_capacity(MAX_KEY + 1));
        timeout(TIMEOUT, stream.read_to_end(&mut value))
            .await
            .map_err(|_| Error::Failed)??;
        if !credentials::valid_key(&value) {
            return Err(Error::InvalidArgs);
        }
        let mut state = self.0.lock().await;
        state.unlocked()?;
        state.vault.edit(true, |db, key| {
            let sealed = crypto::seal(key, format!("api-key:{id}").as_bytes(), &value)?;
            db.api_keys.insert(id.to_owned(), sealed);
            Ok(())
        })?;
        Ok(())
    }

    async fn remove(
        &self,
        id: &str,
        #[zbus(header)] h: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<()> {
        provider(id)?;
        caller(conn, &h, MANAGERS).await?;
        let mut state = self.0.lock().await;
        state.unlocked()?;
        state.vault.edit(true, |db, _| {
            db.api_keys.remove(id).map(drop).ok_or_else(crypto::invalid)
        })?;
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
        let Some(value) = self.0.lock().await.vault.api_key(id)? else {
            return Ok(false);
        };
        timeout(TIMEOUT, stream.write_all(&value))
            .await
            .map_err(|_| Error::Failed)??;
        stream.shutdown().await?;
        Ok(true)
    }
}

fn cancel() -> ! {
    std::process::exit(2)
}

fn prompt_key(name: &str) -> io::Result<Bytes> {
    let title = format!(
        "KeyHub · {name} {}",
        UiLanguage::current().pick("API 키", "API key")
    );
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    Ok(rt
        .block_on(prompt::password(&title))
        .unwrap_or_else(|| cancel()))
}

fn confirm_removal(name: &str) -> io::Result<()> {
    let lang = UiLanguage::current();
    let question = match lang {
        UiLanguage::Ko => format!("{name} API 키를 삭제할까요?"),
        UiLanguage::En => format!("Delete the {name} API key?"),
    };
    let result = Command::new("/usr/bin/zenity")
        .args([
            "--question",
            "--title",
            "KeyHub",
            "--no-markup",
            "--text",
            &question,
            "--timeout=120",
            "--default-cancel",
            "--ok-label",
            lang.pick("삭제", "Delete"),
            "--cancel-label",
            lang.pick("취소", "Cancel"),
        ])
        .env_remove("CREDENTIALS_DIRECTORY")
        .env("GTK_USE_PORTAL", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if !result.success() {
        cancel();
    }
    Ok(())
}

// Use the same owner-bound, expiring prompt as any Secret Service client.
async fn unlock(api: &zbus::Proxy<'_>) -> Result<bool> {
    let conn = api.connection();
    let service = zbus::Proxy::new(conn, api.destination().clone(), ROOT, SERVICE).await?;
    let collection = collection_path(LOGIN);
    let (ready, request): (Vec<Path>, Path) = service.call("Unlock", &(vec![collection],)).await?;
    if request == none() {
        return Ok(!ready.is_empty());
    }
    let dialog = zbus::Proxy::new(
        conn,
        api.destination().clone(),
        &request,
        "org.freedesktop.Secret.Prompt",
    )
    .await?;
    let mut completed = dialog.receive_signal("Completed").await?;
    dialog.call::<_, _, ()>("Prompt", &("",)).await?;
    let message = completed.next().await.ok_or(Error::Failed)?;
    let (dismissed, _): (bool, OwnedValue) = message.body().deserialize()?;
    Ok(!dismissed)
}

pub(super) fn command(args: &[String]) -> io::Result<()> {
    let proxy = credentials::endpoint()?;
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
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        return match rt
            .block_on(async { timeout(Duration::from_secs(130), unlock(proxy.inner())).await })
        {
            Ok(Ok(true)) => Ok(()),
            _ => Err(io::Error::other("Keyring remains locked")),
        };
    }
    let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
    let [op, id, options @ ..] = args else {
        return Err(invalid());
    };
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
                prompt_key(name)?
            } else {
                return Err(invalid());
            };
            if !credentials::valid_key(&key) {
                return Err(invalid());
            }
            credentials::send_value(&proxy, "Store", id, &key)
        }
        "delete" if ids.contains(id) => {
            if options.is_empty() {
                confirm_removal(name)?;
            } else if options != ["--yes"] {
                return Err(invalid());
            }
            proxy
                .call("Remove", &(id,))
                .map_err(|_| io::Error::other("Key removal failed"))
        }
        _ => Err(invalid()),
    }
}
