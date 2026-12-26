use std::future::Future;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use tokio::process::Command;
use tokio::sync::Notify;

#[derive(Debug, Clone)]
pub struct AuthPromptRequest {
    pub action_id: String,
    pub message: String,
    pub username: String,
    pub prompt_text: String,
    pub echo_on: bool,
    pub info_or_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthPromptOutcome {
    Submitted(String),
    Cancelled,
}

/// Strategy trait for Polkit authentication UI backends.
///
/// Supports both `NeuzotUiAuthBackend` (native Wayland Liquid Glass GUI via
/// `neuzot-ui`) and `KittyPromptBackend` (`NEUZOT_POLKIT_UI=tui` fallback).
pub trait AuthUiBackend: Send + Sync {
    fn prompt(
        &self,
        req: AuthPromptRequest,
        cancel: Arc<Notify>,
    ) -> Pin<Box<dyn Future<Output = Result<AuthPromptOutcome, String>> + Send + '_>>;
}

fn create_secret_file() -> Result<PathBuf, String> {
    let pid = std::process::id();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let secret_file = std::env::temp_dir().join(format!("neuzot-polkit-{pid}-{nonce}.sec"));

    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&secret_file)
        .map_err(|e| format!("failed to create secret file: {e}"))?;
    Ok(secret_file)
}

fn append_prompt_cli_args(
    cmd: &mut Command,
    subcommand: &str,
    req: &AuthPromptRequest,
    secret_file: &Path,
) {
    cmd.arg(subcommand)
        .arg("--action")
        .arg(&req.action_id)
        .arg("--message")
        .arg(&req.message)
        .arg("--user")
        .arg(&req.username)
        .arg("--prompt")
        .arg(&req.prompt_text)
        .arg("--out")
        .arg(secret_file);

    if req.echo_on {
        cmd.arg("--echo");
    }
    if let Some(ref notice) = req.info_or_error
        && !notice.is_empty()
    {
        cmd.arg("--notice").arg(notice);
    }
}

async fn wait_and_read_secret(
    mut child: tokio::process::Child,
    secret_file: &Path,
    cancel: Arc<Notify>,
) -> Result<AuthPromptOutcome, String> {
    let status = tokio::select! {
        res = child.wait() => res.map_err(|e| format!("prompt wait failed: {e}"))?,
        _ = cancel.notified() => {
            let _ = child.kill().await;
            wipe_and_remove(secret_file);
            return Ok(AuthPromptOutcome::Cancelled);
        }
    };

    let secret = std::fs::read_to_string(secret_file).ok();
    wipe_and_remove(secret_file);

    if !status.success() {
        return Ok(AuthPromptOutcome::Cancelled);
    }

    let value = secret
        .unwrap_or_default()
        .trim_end_matches(['\r', '\n'])
        .to_string();
    Ok(AuthPromptOutcome::Submitted(value))
}

pub struct NeuzotUiAuthBackend {
    self_exe: PathBuf,
}

impl NeuzotUiAuthBackend {
    pub fn new() -> Self {
        let self_exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("neuzot-polkit"));
        Self { self_exe }
    }
}

impl AuthUiBackend for NeuzotUiAuthBackend {
    fn prompt(
        &self,
        req: AuthPromptRequest,
        cancel: Arc<Notify>,
    ) -> Pin<Box<dyn Future<Output = Result<AuthPromptOutcome, String>> + Send + '_>> {
        Box::pin(async move {
            let secret_file = create_secret_file()?;
            let mut cmd = Command::new(&self.self_exe);
            append_prompt_cli_args(&mut cmd, "gui-prompt", &req, &secret_file);

            let child = match cmd.spawn() {
                Ok(c) => c,
                Err(e) => {
                    wipe_and_remove(&secret_file);
                    return Err(format!("failed to spawn gui-prompt: {e}"));
                }
            };
            wait_and_read_secret(child, &secret_file, cancel).await
        })
    }
}

pub struct KittyPromptBackend {
    self_exe: PathBuf,
    terminal_bin: String,
}

impl KittyPromptBackend {
    pub fn new() -> Self {
        let self_exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("neuzot-polkit"));
        let terminal_bin =
            std::env::var("NEUZOT_POLKIT_TERM").unwrap_or_else(|_| "kitty".to_string());
        Self {
            self_exe,
            terminal_bin,
        }
    }
}

impl AuthUiBackend for KittyPromptBackend {
    fn prompt(
        &self,
        req: AuthPromptRequest,
        cancel: Arc<Notify>,
    ) -> Pin<Box<dyn Future<Output = Result<AuthPromptOutcome, String>> + Send + '_>> {
        Box::pin(async move {
            let secret_file = create_secret_file()?;

            let mut cmd = Command::new(&self.terminal_bin);
            cmd.arg("--class")
                .arg("neuzot-polkit")
                .arg("--title")
                .arg(neuzot_ui::UiLanguage::current().pick("느좃 인증", "Neuzot 0S Authentication"))
                .arg("-e")
                .arg(&self.self_exe);
            append_prompt_cli_args(&mut cmd, "prompt", &req, &secret_file);

            let child = match cmd.spawn() {
                Ok(c) => c,
                Err(e) => {
                    wipe_and_remove(&secret_file);
                    return Err(format!("failed to spawn {}: {e}", self.terminal_bin));
                }
            };
            wait_and_read_secret(child, &secret_file, cancel).await
        })
    }
}

fn wipe_and_remove(path: &Path) {
    if let Ok(meta) = std::fs::metadata(path) {
        let zeros = vec![0u8; meta.len() as usize];
        let _ = std::fs::write(path, zeros);
    }
    let _ = std::fs::remove_file(path);
}
