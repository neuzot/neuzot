use super::*;
use neuzot_shell_common::config::UiLanguage;
use std::time::Duration;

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

// A background app cannot open a focused password field. Concurrent clients
// wait on the same user-driven unlock from the drawer and keep separate replies.
pub(super) async fn wait_for_unlock(conn: &Connection, shared: &Shared, generation: u64) -> bool {
    let (mut access, first) = {
        let state = shared.lock().await;
        if state.generation != generation {
            return false;
        }
        if !state.vault.locked() {
            return true;
        }
        let first = state.access.receiver_count() == 0;
        (state.access.subscribe(), first)
    };
    if first {
        let lang = UiLanguage::current();
        let body = lang.pick(
            "시스템 → 키허브 → 앱 키링에서 잠금을 해제하세요.",
            "Unlock in System → KeyHub → App keyring.",
        );
        let _ = tokio::time::timeout(
            Duration::from_secs(2),
            conn.call_method(
                Some("org.freedesktop.Notifications"),
                "/org/freedesktop/Notifications",
                Some("org.freedesktop.Notifications"),
                "Notify",
                &(
                    "KeyHub",
                    0u32,
                    "",
                    lang.pick("앱 키링이 잠겨 있습니다", "App keyring locked"),
                    body,
                    Vec::<String>::new(),
                    Props::new(),
                    -1i32,
                ),
            ),
        )
        .await;
    }
    matches!(
        tokio::time::timeout(Duration::from_secs(120), access.changed()).await,
        Ok(Ok(()))
    ) && *access.borrow()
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
        let generation = request.generation;
        if request.task.is_some() {
            return Err(Error::InvalidArgs);
        }
        let shared = self.0.clone();
        let path = self.1.clone();
        let conn = conn.clone();
        request.task = Some(tokio::spawn(async move {
            let opened = wait_for_unlock(&conn, &shared, generation).await;
            let mut state = shared.lock().await;
            let Some(mut request) = state.prompts.remove(&path) else {
                return;
            };
            request.task.take();
            let ok = opened && request.generation == state.generation && state.unlocked().is_ok();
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
