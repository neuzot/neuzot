use std::ffi::{OsStr, OsString};
use std::future::Future;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use tokio::process::Command;
use tokio::sync::Notify;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerMode {
    Open,
    Save,
    Directory,
}

impl PickerMode {
    pub fn accepts(self, paths: &[PathBuf]) -> bool {
        !paths.is_empty()
            && paths.iter().all(|path| match self {
                Self::Open => path.is_file(),
                Self::Directory => path.is_dir(),
                Self::Save => {
                    path.file_name().is_some()
                        && path.parent().is_some_and(Path::is_dir)
                        && (path.is_file()
                            || path.symlink_metadata()
                                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound))
                }
            })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Save => "save",
            Self::Directory => "dir",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "open" => Some(Self::Open),
            "save" => Some(Self::Save),
            "dir" => Some(Self::Directory),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PickerRequest {
    pub mode: PickerMode,
    pub title: String,
    pub start_dir: PathBuf,
    pub multiple: bool,
    pub default_name: Option<OsString>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerOutcome {
    Selected(Vec<PathBuf>),
    Cancelled,
}

/// Strategy trait for FileChooser UI backends.
///
/// Supports both `NeuzotGlassGuiBackend` (native Wayland Liquid Glass GUI via
/// `neuzot-ui`) and `KittyBuiltinBackend` (TUI fallback via `NEUZOT_PORTAL_UI=tui`)
/// without changing the D-Bus portal layer.
pub trait PickerBackend: Send + Sync {
    fn pick(
        &self,
        req: PickerRequest,
        cancel: Arc<Notify>,
    ) -> Pin<Box<dyn Future<Output = Result<PickerOutcome, String>> + Send + '_>>;
}

fn new_temp_out_file() -> PathBuf {
    let pid = std::process::id();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("neuzot-picker-{pid}-{nonce}.out"))
}

fn append_picker_cli_args(cmd: &mut Command, subcommand: &str, req: &PickerRequest, out_file: &Path) {
    cmd.arg(subcommand)
        .arg("--mode")
        .arg(req.mode.as_str())
        .arg("--start-dir")
        .arg(&req.start_dir)
        .arg("--null")
        .arg("--out")
        .arg(out_file);

    if req.multiple {
        cmd.arg("--multiple");
    }
    if !req.title.is_empty() {
        cmd.arg("--title").arg(&req.title);
    }
    if let Some(ref name) = req.default_name
        && !name.is_empty()
    {
        cmd.arg("--default-name").arg(name);
    }
}

async fn wait_and_read_outcome(
    mut child: tokio::process::Child,
    out_file: &Path,
    cancel: Arc<Notify>,
) -> Result<PickerOutcome, String> {
    let status = tokio::select! {
        res = child.wait() => res.map_err(|e| format!("picker wait failed: {e}"))?,
        _ = cancel.notified() => {
            let _ = child.kill().await;
            let _ = std::fs::remove_file(out_file);
            return Ok(PickerOutcome::Cancelled);
        }
    };

    let raw = std::fs::read(out_file).ok();
    let _ = std::fs::remove_file(out_file);

    if !status.success() {
        return Ok(PickerOutcome::Cancelled);
    }

    let paths: Vec<PathBuf> = raw
        .unwrap_or_default()
        .split(|&byte| byte == 0)
        .filter(|bytes| !bytes.is_empty())
        .map(OsStr::from_bytes)
        .map(PathBuf::from)
        .collect();

    if paths.is_empty() {
        Ok(PickerOutcome::Cancelled)
    } else {
        Ok(PickerOutcome::Selected(paths))
    }
}

pub struct NeuzotGlassGuiBackend {
    self_exe: PathBuf,
}

impl NeuzotGlassGuiBackend {
    pub fn new() -> Self {
        let self_exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("neuzot-portal"));
        Self { self_exe }
    }
}

impl PickerBackend for NeuzotGlassGuiBackend {
    fn pick(
        &self,
        req: PickerRequest,
        cancel: Arc<Notify>,
    ) -> Pin<Box<dyn Future<Output = Result<PickerOutcome, String>> + Send + '_>> {
        Box::pin(async move {
            let out_file = new_temp_out_file();
            let mut cmd = Command::new(&self.self_exe);
            append_picker_cli_args(&mut cmd, "gui-picker", &req, &out_file);

            let child = cmd
                .spawn()
                .map_err(|e| format!("failed to spawn gui-picker: {e}"))?;
            wait_and_read_outcome(child, &out_file, cancel).await
        })
    }
}

pub struct KittyBuiltinBackend {
    self_exe: PathBuf,
    terminal_bin: String,
}

impl KittyBuiltinBackend {
    pub fn new() -> Self {
        let self_exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("neuzot-portal"));
        let terminal_bin =
            std::env::var("NEUZOT_PORTAL_TERM").unwrap_or_else(|_| "kitty".to_string());
        Self {
            self_exe,
            terminal_bin,
        }
    }
}

impl PickerBackend for KittyBuiltinBackend {
    fn pick(
        &self,
        req: PickerRequest,
        cancel: Arc<Notify>,
    ) -> Pin<Box<dyn Future<Output = Result<PickerOutcome, String>> + Send + '_>> {
        Box::pin(async move {
            let out_file = new_temp_out_file();

            let mut cmd = Command::new(&self.terminal_bin);
            cmd.arg("--class")
                .arg("neuzot-picker")
                .arg("--title")
                .arg(if req.title.is_empty() {
                    neuzot_ui::UiLanguage::current().pick("느좃 선택기", "Neuzot Picker")
                } else {
                    &req.title
                })
                .arg("-e")
                .arg(&self.self_exe);
            append_picker_cli_args(&mut cmd, "picker", &req, &out_file);

            let child = cmd
                .spawn()
                .map_err(|e| format!("failed to spawn {}: {e}", self.terminal_bin))?;
            wait_and_read_outcome(child, &out_file, cancel).await
        })
    }
}
