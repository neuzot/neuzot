use super::*;
use neuzot_shell_common::config::UiLanguage;
use std::{process::Stdio, time::Duration};

pub(super) struct Pending {
    pub owner: String,
    objects: Vec<Path>,
    generation: u64,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

pub(super) struct Prompt(Shared, Path);

pub(super) async fn ask_unlock() -> Option<Bytes> {
    static DIALOG: Mutex<()> = Mutex::const_new(());
    let _guard = DIALOG.try_lock().ok()?;
    let title = UiLanguage::current().pick("키허브 키링 잠금 해제", "Unlock KeyHub keyring");
    password(title).await
}

pub(super) async fn password(title: &str) -> Option<Bytes> {
    let lang = UiLanguage::current();
    let mut cmd = tokio::process::Command::new("/usr/bin/zenity");
    cmd.args([
        "--password",
        "--title",
        title,
        "--ok-label",
        lang.pick("확인", "OK"),
        "--cancel-label",
        lang.pick("취소", "Cancel"),
    ])
    .env_remove("CREDENTIALS_DIRECTORY")
    .env("GTK_USE_PORTAL", "0")
    .stdin(Stdio::null())
    .stderr(Stdio::null())
    .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(120), cmd.output())
        .await
        .ok()?
        .ok()?;
    let mut data = Zeroizing::new(output.stdout);
    if !output.status.success() {
        return None;
    }
    if data.last() == Some(&b'\n') {
        data.pop();
    }
    if data.is_empty() || data.len() > 4096 || data.iter().any(|b| matches!(b, 0 | b'\r' | b'\n')) {
        return None;
    }
    Some(data)
}

impl Prompt {
    pub async fn register(
        conn: &Connection,
        shared: &Shared,
        state: &mut State,
        sender: &str,
        objects: Vec<Path>,
    ) -> Result<Path> {
        if state.prompts.len() >= 32 || state.prompts.values().any(|p| p.owner == sender) {
            return Err(Error::LimitsExceeded);
        }
        let p = state.next("prompt");
        conn.object_server()
            .at(&p, Self(shared.clone(), p.clone()))
            .await?;
        state.prompts.insert(
            p.clone(),
            Pending {
                owner: sender.into(),
                objects,
                generation: state.generation,
                task: None,
            },
        );
        Ok(p)
    }

    async fn complete(conn: &Connection, p: &Path, request: &Pending, success: bool) -> Result<()> {
        let emitter = SignalEmitter::new(conn, p)?.set_destination(
            request
                .owner
                .as_str()
                .try_into()
                .map_err(|_| Error::Failed)?,
        );
        let result = if success {
            request.objects.clone()
        } else {
            Vec::new()
        };
        Self::completed(&emitter, !success, Value::from(result)).await?;
        conn.object_server().remove::<Self, _>(p).await?;
        Ok(())
    }
}

#[interface(name = "org.freedesktop.Secret.Prompt")]
impl Prompt {
    async fn prompt(
        &self,
        _window_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<()> {
        let mut state = self.0.lock().await;
        let request = state.prompts.get_mut(&self.1).ok_or(Error::NoSuchObject)?;
        if request.owner != owner(&header)? {
            return Err(Error::AccessDenied);
        }
        if request.task.is_some() {
            return Err(Error::InvalidArgs);
        }
        let shared = self.0.clone();
        let path = self.1.clone();
        let conn = conn.clone();
        request.task = Some(tokio::spawn(async move {
            let input = ask_unlock().await;
            let mut state = shared.lock().await;
            let Some(mut request) = state.prompts.remove(&path) else {
                return;
            };
            request.task.take();
            let ok = request.generation == state.generation
                && input.is_some_and(|value| state.vault.unlock(&value).is_ok());
            if ok {
                service::locked_changed(&conn, state.vault.data()).await;
            }
            let _ = Self::complete(&conn, &path, &request, ok).await;
        }));
        Ok(())
    }

    async fn dismiss(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> Result<()> {
        let mut state = self.0.lock().await;
        let request = state.prompts.get(&self.1).ok_or(Error::NoSuchObject)?;
        if request.owner != owner(&header)? {
            return Err(Error::AccessDenied);
        }
        let request = state.prompts.remove(&self.1).ok_or(Error::NoSuchObject)?;
        Self::complete(conn, &self.1, &request, false).await
    }

    #[zbus(signal)]
    async fn completed(
        emitter: &SignalEmitter<'_>,
        dismissed: bool,
        result: Value<'_>,
    ) -> zbus::Result<()>;
}
