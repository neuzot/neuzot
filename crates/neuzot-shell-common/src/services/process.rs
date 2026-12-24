use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::{Read, Write};
use std::os::fd::OwnedFd as StdOwnedFd;
use std::os::unix::{fs::OpenOptionsExt, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicU32, Ordering},
    mpsc,
};
use std::thread;

use crate::paths;

/// Launch without blocking the UI. Only collect children that were explicitly
/// handed over, never a PTY or a provider whose caller owns its exit status.
pub fn launch_detached(command: &mut Command) -> std::io::Result<()> {
    launch_detached_with_status(command, |_| {})
}

struct DetachedChild {
    child: Child,
    done: Option<Box<dyn FnOnce(bool) + Send>>,
}

/// Some launchers (including xdg-open) stay alive as long as the application.
/// Report their exit without tying up an I/O worker. The callback runs on the
/// shared collector and must not block.
pub fn launch_detached_with_status(
    command: &mut Command,
    done: impl FnOnce(bool) + Send + 'static,
) -> std::io::Result<()> {
    static REAPER: OnceLock<mpsc::Sender<DetachedChild>> = OnceLock::new();
    let tx = REAPER.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || reap_children(rx));
        tx
    });
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    tx.send(DetachedChild { child, done: Some(Box::new(done)) })
        .map_err(|_| std::io::Error::other("child collector stopped"))
}

fn reap_children(rx: mpsc::Receiver<DetachedChild>) {
    use std::time::Duration;
    let mut pending = Vec::new();
    while let Ok(first) = rx.recv() {
        pending.push(first);
        loop {
            pending.retain_mut(|job| match job.child.try_wait() {
                Ok(None) => true,
                result => {
                    if let Some(done) = job.done.take() {
                        done(matches!(result, Ok(Some(status)) if status.success()));
                    }
                    false
                }
            });
            if pending.is_empty() {
                break;
            }
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(child) => pending.push(child),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    for mut job in pending {
                        let ok = job.child.wait().is_ok_and(|status| status.success());
                        if let Some(done) = job.done {
                            done(ok);
                        }
                    }
                    return;
                }
            }
        }
    }
}

#[test]
fn detached_children_are_reaped_without_consuming_unrelated_exit_status() {
    let (tx, rx) = mpsc::channel();
    let worker = thread::spawn(move || reap_children(rx));
    let mut owned = Command::new("false").spawn().unwrap();
    let mut ids = Vec::new();
    for _ in 0..12 {
        let child = Command::new("true").spawn().unwrap();
        ids.push(child.id());
        tx.send(DetachedChild { child, done: None }).unwrap();
    }
    drop(tx);
    worker.join().unwrap();
    assert_eq!(owned.wait().unwrap().code(), Some(1));
    for id in ids {
        assert!(!Path::new(&format!("/proc/{id}")).exists());
    }
}

#[test]
fn detached_launch_reports_success_and_late_failure() {
    let (tx, rx) = mpsc::channel();
    for (program, expected) in [("false", false), ("true", true)] {
        let tx = tx.clone();
        launch_detached_with_status(&mut Command::new(program), move |ok| {
            let _ = tx.send(ok);
        }).unwrap();
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap(), expected);
    }
}

/// Declarative subprocess invocation built by service providers (`AiBackend`, `TranslateProvider`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
}

/// Environment & config paths injected into service providers (mockable in unit tests).
#[derive(Debug, Clone)]
pub struct ProviderEnv {
    pub secrets_path: Option<PathBuf>,
    pub agy_home: PathBuf,
    pub agy_model: String,
    pub codex_model: Option<String>,
    pub codex_effort: Option<super::ai_backend::AiEffort>,
    pub papago_dir: PathBuf,
    pub node_bin: Option<PathBuf>,
    pub has_trans: bool,
}

impl ProviderEnv {
    pub fn select(&mut self, choice: &super::ai_backend::policy::Selection) {
        match choice.provider.as_str() {
            "codex" => {
                self.codex_model.clone_from(&choice.model);
                self.codex_effort = choice.effort;
            }
            "agy" => self.agy_model = choice.model.clone().unwrap_or_default(),
            _ => {}
        }
    }

    /// Use a single snapshot for the popup cache and the command it represents.
    pub fn translation_model(&self, provider: &str) -> Option<&str> {
        match provider {
            "agy" => Some(self.agy_model.as_str()),
            "codex" => self.codex_model.as_deref(),
            _ => None,
        }
        .map(str::trim)
        .filter(|model| !model.is_empty())
    }

    pub fn from_system() -> Self {
        let agy_home = paths::data_home().join("rice-shell/agy-home");
        let _ = fs::create_dir_all(&agy_home);
        let ai = crate::config::load_app_config().ai.profiles().translation;
        Self {
            secrets_path: resolve_config_file("secrets.env"),
            agy_home,
            agy_model: ai.agy_id,
            codex_effort: ai.codex_effort,
            codex_model: ai.codex_model,
            papago_dir: paths::data_home().join("rice-shell/papago"),
            node_bin: find_node_binary(),
            has_trans: command_exists("trans"),
        }
    }
}

/// Resolves a rice-shell config file from `$HOME/.config/rice-shell`.
pub fn resolve_config_file(filename: &str) -> Option<PathBuf> {
    let primary = paths::rice_config_file(filename);
    if primary.is_file() {
        return Some(primary);
    }
    let fallback = paths::home_dir().join(".config/rice-shell").join(filename);
    if fallback != primary && fallback.is_file() {
        return Some(fallback);
    }
    None
}

pub fn command_exists(bin: &str) -> bool {
    let Ok(path_var) = env::var("PATH") else {
        return false;
    };
    env::split_paths(&path_var).any(|dir| dir.join(bin).is_file())
}

pub fn find_node_binary() -> Option<PathBuf> {
    if let Ok(path_var) = env::var("PATH") {
        for dir in env::split_paths(&path_var) {
            let p = dir.join("node");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let fnm_dir = paths::data_home().join("fnm");
    if let Ok(entries) = fs::read_dir(&fnm_dir) {
        for entry in entries.flatten() {
            let candidate = entry.path().join("installation/bin/node");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let legacy_fnm = paths::home_dir().join(".local/share/fnm/node-versions");
    if let Ok(entries) = fs::read_dir(legacy_fnm) {
        for entry in entries.flatten() {
            let candidate = entry.path().join("installation/bin/node");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

pub fn parse_secrets_env(raw: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let body = trimmed.strip_prefix("export ").unwrap_or(trimmed).trim();
        if let Some((k, v)) = body.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            let unquoted = val
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .or_else(|| val.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
                .unwrap_or(val);
            if !key.is_empty() {
                pairs.push((key.to_string(), unquoted.to_string()));
            }
        }
    }
    pairs
}

fn apply_secrets_env(cmd: &mut Command, secrets_path: Option<&Path>) {
    let Some(path) = secrets_path else {
        return;
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return;
    };
    for (k, v) in parse_secrets_env(&raw) {
        cmd.env(k, v);
    }
}

/// Parses the `starttime` field (22nd, index 19 after `)`) from `/proc/<pid>/stat`.
/// `comm` may contain spaces and parentheses, so split after its final `)`.
fn start_time_from_stat(stat: &str) -> Option<u64> {
    let fields = stat.rsplit_once(')')?.1.trim_start();
    fields.split_whitespace().nth(19)?.parse().ok()
}

fn process_start_time(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    start_time_from_stat(&stat)
}

/// Identity of children spawned by this process, keyed by PID. A PID alone is
/// not enough: it can be recycled after the child exits.
fn process_registry() -> &'static Mutex<HashMap<u32, u64>> {
    static REGISTRY: OnceLock<Mutex<HashMap<u32, u64>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn register_child(pid: u32) {
    if let Some(start_time) = process_start_time(pid)
        && let Ok(mut registry) = process_registry().lock()
    {
        registry.insert(pid, start_time);
    }
}

fn unregister_child(pid: u32) {
    if let Ok(mut registry) = process_registry().lock() {
        registry.remove(&pid);
    }
}

fn child_identity_matches(pid: u32) -> bool {
    let Some(start_time) = process_start_time(pid) else {
        return false;
    };
    process_registry()
        .lock()
        .is_ok_and(|registry| registry.get(&pid) == Some(&start_time))
}

// Linux PIDs fit below bit 31. Reserve a unique pending ticket before the
// background thread starts, so an old worker cannot claim a newer request.
const PENDING: u32 = 1 << 31;
static NEXT_TICKET: AtomicU32 = AtomicU32::new(1);

/// Terminates only a process this shell spawned and whose PID still denotes
/// that same process. Never spawns an external `kill` helper.
pub fn kill_pid(pid_slot: &Arc<AtomicU32>) {
    let pid = pid_slot.swap(0, Ordering::SeqCst);
    if pid == 0 || pid & PENDING != 0 {
        return;
    }
    if child_identity_matches(pid) {
        unsafe {
            // The CLI and any subprocesses share a dedicated process group.
            libc::kill(-(pid as libc::pid_t), libc::SIGTERM);
        }
    }
    unregister_child(pid);
}

pub fn read_clipboard(primary: bool) -> String {
    let args: &[&str] = if primary {
        &["--primary", "--no-newline"]
    } else {
        &["--no-newline"]
    };
    if let Ok(out) = Command::new("wl-paste").args(args).output()
        && out.status.success()
    {
        return String::from_utf8_lossy(&out.stdout).to_string();
    }
    if !primary {
        return read_neuzot_clipboard().unwrap_or_default();
    }
    String::new()
}

const WL_COPY_TEXT_ARGS: [&str; 2] = ["--type", "text/plain;charset=utf-8"];

/// Copies text via `wl-copy` on a detached worker. `wl-copy` can outlive the
/// call while it owns the selection, so never block the Wayland event loop on
/// it. Errors are intentionally ignored (best effort, same as before).
pub fn copy_to_clipboard(text: &str) {
    copy_to_clipboard_with_status(text.to_string(), |_| {});
}

/// Report successful publication to Wayland. An internal clipboard entry
/// alone does not make the selection available to other applications.
pub fn copy_to_clipboard_with_status(text: String, done: impl FnOnce(bool) + Send + 'static) {
    thread::spawn(move || {
        // Keep Neuzot's internal clipboard in sync, but always publish through
        // the Wayland clipboard so external apps (for example Firefox) see it.
        let _ = set_neuzot_clipboard(&text);
        let Ok(mut child) = Command::new("wl-copy")
            .args(WL_COPY_TEXT_ARGS)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn() else {
            done(false);
            return;
        };
        let wrote = child.stdin.take().is_some_and(|mut stdin| stdin.write_all(text.as_bytes()).is_ok());
        let exited = child.wait().is_ok_and(|status| status.success());
        done(wrote && exited);
    });
}

fn clipboard_proxy<'a>(
    connection: &'a zbus::blocking::Connection,
) -> Option<zbus::blocking::Proxy<'a>> {
    zbus::blocking::Proxy::new(
        connection,
        neuzot_proto::BUS_CLIPBOARD,
        neuzot_proto::PATH_CLIPBOARD,
        neuzot_proto::IFACE_CLIPBOARD,
    )
    .ok()
}

fn read_neuzot_clipboard() -> Option<String> {
    let connection = zbus::blocking::Connection::session().ok()?;
    let proxy = clipboard_proxy(&connection)?;
    let (revision, formats): (u64, Vec<(String, u64)>) = proxy.call("GetCurrent", &()).ok()?;
    let preferred = formats
        .iter()
        .find(|(mime, _)| mime == "text/plain;charset=utf-8")
        .or_else(|| formats.iter().find(|(mime, _)| mime == "text/plain"))
        .or_else(|| formats.iter().find(|(mime, _)| mime.starts_with("text/")))?;
    let fd: zbus::zvariant::OwnedFd = proxy
        .call("ReadCurrent", &(revision, preferred.0.as_str()))
        .ok()?;
    let std_fd: StdOwnedFd = fd.into();
    let mut file = std::fs::File::from(std_fd);
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    String::from_utf8(bytes).ok()
}

fn set_neuzot_clipboard(text: &str) -> Result<(), String> {
    static NEXT_FD_FILE: AtomicU32 = AtomicU32::new(1);
    let path = std::env::temp_dir().join(format!(
        "neuzot-drawer-clipboard-{}-{}",
        std::process::id(),
        NEXT_FD_FILE.fetch_add(1, Ordering::Relaxed),
    ));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true).mode(0o600);
    let mut writer = options.open(&path).map_err(|e| e.to_string())?;
    writer
        .write_all(text.as_bytes())
        .map_err(|e| e.to_string())?;
    drop(writer);
    let reader = std::fs::File::open(&path).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&path);
    let fd: StdOwnedFd = reader.into();
    let formats = vec![(
        "text/plain;charset=utf-8".to_string(),
        zbus::zvariant::OwnedFd::from(fd),
    )];
    let connection = zbus::blocking::Connection::session().map_err(|e| e.to_string())?;
    let proxy = clipboard_proxy(&connection).ok_or("clipboard D-Bus service unavailable")?;
    proxy
        .call::<_, _, u64>("SetCurrent", &formats)
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn read_stream_utf8_chunks<R, F>(mut reader: R, key: Option<&[u8]>, mut on_chunk: F) -> String
where
    R: Read,
    F: FnMut(String),
{
    let mut all = String::new();
    let mut buf = [0u8; 4096];
    let mut pending = Vec::new();
    // CLIs can echo a key in an error. Hold only a possible partial match at
    // a chunk boundary so ordinary interactive output stays responsive.
    let key = key.and_then(|value| std::str::from_utf8(value).ok()).filter(|s| !s.is_empty());
    let mut tail = zeroize::Zeroizing::new(String::new());
    let mut emit = |text: String, last: bool| {
        let safe = if let Some(key) = key {
            tail.push_str(&text);
            let rest = tail.rsplit(key).next().unwrap_or_default();
            let keep = if last {
                0
            } else {
                (1..=rest.len().min(key.len() - 1))
                    .rev()
                    .find(|&n| key.is_char_boundary(n) && rest.ends_with(&key[..n]))
                    .unwrap_or_default()
            };
            let end = tail.len() - keep;
            let safe = tail[..end].replace(key, "[redacted]");
            tail.drain(..end);
            safe
        } else { text };
        if !safe.is_empty() {
            all.push_str(&safe);
            on_chunk(safe);
        }
    };
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                pending.extend_from_slice(&buf[..n]);
                let valid_len = match std::str::from_utf8(&pending) {
                    Ok(s) => s.len(),
                    Err(e) => {
                        if e.error_len().is_none() {
                            e.valid_up_to()
                        } else {
                            let lossy = String::from_utf8_lossy(&pending).into_owned();
                            pending.clear();
                            emit(lossy, false);
                            continue;
                        }
                    }
                };
                if valid_len > 0 {
                    let chunk = String::from_utf8_lossy(&pending[..valid_len]).into_owned();
                    pending.drain(..valid_len);
                    emit(chunk, false);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    emit(String::from_utf8_lossy(&pending).into_owned(), true);
    all
}

/// Shared background streaming subprocess runner with optional live `stdin` channel and `stderr` streaming.
#[allow(clippy::too_many_arguments)]
pub fn spawn_streaming_command_with_io<FOut, FErr, FDone>(
    spec: CommandSpec,
    secrets_path: Option<PathBuf>,
    provider: Option<&'static str>,
    label: &'static str,
    pid_slot: Arc<AtomicU32>,
    stdin_rx: Option<mpsc::Receiver<String>>,
    on_stdout: FOut,
    on_stderr: Option<FErr>,
    on_done: FDone,
) where
    FOut: FnMut(String) + Send + 'static,
    FErr: FnMut(String) + Send + 'static,
    FDone: FnOnce(bool, Option<String>) + Send + 'static,
{
    spawn_tracked_command(
        spec,
        secrets_path,
        provider,
        label,
        pid_slot,
        stdin_rx,
        on_stdout,
        on_stderr,
        move |ok, err, _| on_done(ok, err),
    );
}

/// Retry only a transient local refusal before a process exists. Once a
/// child starts even a broken pipe can mean the request has been accepted.
fn start_once_or_retry<T>(
    mut current: impl FnMut() -> bool,
    mut spawn: impl FnMut() -> std::io::Result<T>,
) -> Option<(std::io::Result<T>, u8)> {
    if !current() {
        return None;
    }
    let first = spawn();
    if first.as_ref().is_err_and(|e| {
        matches!(
            e.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
        )
    }) {
        thread::sleep(std::time::Duration::from_millis(35));
        return current().then(|| (spawn(), 1));
    }
    Some((first, 0))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_tracked_command<FOut, FErr, FDone>(
    spec: CommandSpec,
    secrets_path: Option<PathBuf>,
    provider: Option<&'static str>,
    label: &'static str,
    pid_slot: Arc<AtomicU32>,
    stdin_rx: Option<mpsc::Receiver<String>>,
    mut on_stdout: FOut,
    mut on_stderr: Option<FErr>,
    on_done: FDone,
) where
    FOut: FnMut(String) + Send + 'static,
    FErr: FnMut(String) + Send + 'static,
    FDone: FnOnce(bool, Option<String>, u8) + Send + 'static,
{
    let ticket = PENDING | NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
    kill_pid(&pid_slot);
    pid_slot.store(ticket, Ordering::SeqCst);
    thread::spawn(move || {
        let current = || pid_slot.load(Ordering::SeqCst) == ticket;
        let release = || {
            pid_slot
                .compare_exchange(ticket, 0, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
        };
        if !current() {
            return;
        }
        let mut cmd = Command::new(&spec.program);
        cmd.args(&spec.args);
        if let Some(ref cwd) = spec.cwd {
            cmd.current_dir(cwd);
        }
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        let key = match provider.map(|id| crate::keyhub::credentials::apply(&mut cmd, id)).transpose() {
            Ok(Some(Some(value))) => Some(Arc::new(value)),
            Ok(_) => {
                apply_secrets_env(&mut cmd, secrets_path.as_deref());
                None
            }
            Err(_) => {
                if !release() {
                    return;
                }
                let lang = crate::config::UiLanguage::current();
                on_done(false, Some(lang.pick(
                    "키허브에서 API 키를 가져올 수 없습니다. 키링 상태와 잠금을 확인하세요.",
                    "KeyHub could not provide the API key. Check the keyring and unlock it."
                ).into()), 0);
                return;
            }
        };
        cmd.process_group(0)
            .env("NO_COLOR", "1")
            .env("TERM", "dumb")
            .stdin(if stdin_rx.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let Some((started, retries)) = start_once_or_retry(current, || cmd.spawn()) else {
            return;
        };
        let mut child = match started {
            Ok(child) => child,
            Err(e) => {
                if release() {
                    on_done(
                        false,
                        Some(format!("Failed to spawn {label} process ({e})")),
                        retries,
                    );
                }
                return;
            }
        };
        drop(cmd);
        let child_pid = child.id();
        register_child(child_pid);
        if pid_slot
            .compare_exchange(ticket, child_pid, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            // We still own the unreaped process and the group we created.
            unsafe {
                libc::kill(-(child_pid as libc::pid_t), libc::SIGKILL);
            }
            let _ = child.wait();
            unregister_child(child_pid);
            return;
        }

        let stdin_handle = stdin_rx.zip(child.stdin.take()).map(|(rx, mut stdin)| {
            let owner = Arc::clone(&pid_slot);
            thread::spawn(move || -> std::io::Result<()> {
                loop {
                    // A one-shot prompt is already queued. An interactive sender
                    // may stay open past process exit (OAuth challenge).
                    match rx.recv_timeout(std::time::Duration::from_millis(25)) {
                        Ok(line) => {
                            stdin.write_all(line.as_bytes())?;
                            stdin.flush()?;
                        }
                        Err(mpsc::RecvTimeoutError::Timeout)
                            if owner.load(Ordering::SeqCst) == child_pid =>
                        {
                            continue;
                        }
                        Err(_) => return Ok(()),
                    }
                }
            })
        });

        let stderr_handle = child.stderr.take().map(|stderr| {
            let key = key.clone();
            thread::spawn(move || {
                read_stream_utf8_chunks(stderr, key.as_ref().map(|k| k.as_slice()), |chunk| {
                    if let Some(ref mut cb) = on_stderr {
                        cb(chunk);
                    }
                })
            })
        });

        if let Some(stdout) = child.stdout.take() {
            read_stream_utf8_chunks(stdout, key.as_ref().map(|k| k.as_slice()), |chunk| {
                if pid_slot.load(Ordering::SeqCst) == child_pid {
                    on_stdout(chunk);
                }
            });
        }

        let status = child.wait();
        let owned = pid_slot
            .compare_exchange(child_pid, 0, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok();
        unregister_child(child_pid);

        let stderr_text = stderr_handle
            .and_then(|h| h.join().ok())
            .unwrap_or_default();

        let sent = stdin_handle.is_none_or(|writer| matches!(writer.join(), Ok(Ok(()))));
        if !owned {
            return;
        }
        let mut err_msg = None;
        let ok = match status {
            Ok(s) if s.success() && !sent => {
                err_msg = Some(
                    crate::config::UiLanguage::current()
                        .pick(
                            "입력 전송이 중단됐습니다. 결과를 확인하고 다시 시도하세요.",
                            "Input stream interrupted. Check the result before retrying.",
                        )
                        .into(),
                );
                false
            }
            Ok(s) if s.success() => true,
            Ok(s) => {
                if !stderr_text.trim().is_empty() {
                    err_msg = Some(stderr_text.trim().to_string());
                } else {
                    err_msg = Some(format!("{label} exited with status {s}"));
                }
                false
            }
            Err(e) => {
                err_msg = Some(e.to_string());
                false
            }
        };

        on_done(ok, err_msg, retries);
    });
}

/// Shared background streaming subprocess runner used by translation and non-interactive services.
pub fn spawn_streaming_command<FChunk, FDone>(
    spec: CommandSpec,
    secrets_path: Option<PathBuf>,
    label: &'static str,
    pid_slot: Arc<AtomicU32>,
    on_chunk: FChunk,
    on_done: FDone,
) where
    FChunk: FnMut(String) + Send + 'static,
    FDone: FnOnce(bool, Option<String>) + Send + 'static,
{
    spawn_streaming_command_with_io(
        spec,
        secrets_path,
        None,
        label,
        pid_slot,
        None,
        on_chunk,
        None::<fn(String)>,
        on_done,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyed_stream_masks_plaintext_even_when_split() {
        let mut input = "x".repeat(4092);
        input.push_str("synthetic-key!synthetic-key한글synt");
        let mut actual = String::new();
        let all = read_stream_utf8_chunks(input.as_bytes(), Some(b"synthetic-key"), |s| actual.push_str(&s));
        assert_eq!(all, actual);
        assert!(actual.ends_with("[redacted]![redacted]한글synt"));
        assert!(!actual.contains("synthetic-key"));
    }

    #[test]
    fn proc_stat_start_time_survives_comm_with_spaces() {
        // Typical /proc/<pid>/stat: pid (comm) state ppid ... itrealvalue starttime ...
        let stat =
            "123 (my weird (comm)) S 1 2 3 4 -1 4194304 10 0 2 0 5 3 0 0 20 0 1 0 987654 0 0";
        assert_eq!(start_time_from_stat(stat), Some(987654));
        assert_eq!(start_time_from_stat("123 (comm) S 1 2"), None);
    }

    #[test]
    fn parse_secrets_env_handles_export_quotes_and_comments() {
        let raw = r#"
            # comment
            export API_KEY="secret-123"
            OTHER='val=with=eq'
            PLAIN=42
            INVALID_LINE
        "#;
        let pairs = parse_secrets_env(raw);
        assert_eq!(
            pairs,
            vec![
                ("API_KEY".into(), "secret-123".into()),
                ("OTHER".into(), "val=with=eq".into()),
                ("PLAIN".into(), "42".into()),
            ]
        );
    }

    #[test]
    fn only_transient_pre_spawn_rejections_retry_and_cancellation_wins() {
        use std::io::{Error, ErrorKind};
        for kind in [
            ErrorKind::WouldBlock,
            ErrorKind::Interrupted,
            ErrorKind::PermissionDenied,
            ErrorKind::TimedOut,
        ] {
            let mut count = 0;
            let (result, retries) = start_once_or_retry(
                || true,
                || {
                    count += 1;
                    Err::<(), _>(Error::from(kind))
                },
            )
            .unwrap();
            assert!(result.is_err());
            assert_eq!(
                retries,
                u8::from(matches!(
                    kind,
                    ErrorKind::WouldBlock | ErrorKind::Interrupted
                ))
            );
            assert_eq!(count, 1 + retries);
        }
        let mut calls = 0;
        let mut checks = 0;
        let cancelled = start_once_or_retry(
            || {
                checks += 1;
                checks == 1
            },
            || {
                calls += 1;
                Err::<(), _>(Error::from(ErrorKind::WouldBlock))
            },
        );
        assert!(cancelled.is_none());
        assert_eq!(calls, 1);
        let mut first = true;
        let (result, retries) = start_once_or_retry(
            || true,
            || {
                if std::mem::take(&mut first) {
                    Err(Error::from(ErrorKind::Interrupted))
                } else {
                    Ok(42)
                }
            },
        )
        .unwrap();
        assert_eq!((result.unwrap(), retries), (42, 1));
    }

    #[test]
    fn repeated_multibyte_secrets_are_redacted_across_chunk_boundaries() {
        let key = "비밀-key";
        let data = format!("{}{}{}끝", ".".repeat(4093), key, key);
        let out = read_stream_utf8_chunks(data.as_bytes(), Some(key.as_bytes()), |_| {});
        assert!(out.ends_with("[redacted][redacted]끝"));
    }

    #[test]
    fn streaming_command_with_io_injects_stdin_and_streams_stderr() {
        let (stdin_tx, stdin_rx) = mpsc::channel();
        let (ev_tx, ev_rx) = mpsc::channel::<(&'static str, String)>();
        let pid_slot = Arc::new(AtomicU32::new(0));

        let spec = CommandSpec {
            program: PathBuf::from("sh"),
            args: vec![
                "-c".into(),
                "printf 'Please visit https://accounts.google.com/o/oauth2/auth\\nEnter authorization code: ' >&2; read code; printf 'AUTH_OK:%s\\n' \"$code\"".into(),
            ],
            cwd: None,
            env: Vec::new(),
        };

        let tx_out = ev_tx.clone();
        let tx_err = ev_tx.clone();
        spawn_streaming_command_with_io(
            spec,
            None,
            None,
            "TestCLI",
            Arc::clone(&pid_slot),
            Some(stdin_rx),
            move |chunk| {
                let _ = tx_out.send(("stdout", chunk));
            },
            Some(move |chunk| {
                let _ = tx_err.send(("stderr", chunk));
            }),
            move |ok, err| {
                let _ = ev_tx.send(("done", format!("{ok}:{err:?}")));
            },
        );

        let mut stderr_seen = String::new();
        let mut stdout_seen = String::new();
        let mut injected = false;
        let mut done_status = None;

        for _ in 0..20 {
            let Ok((kind, data)) = ev_rx.recv_timeout(std::time::Duration::from_secs(3)) else {
                break;
            };
            match kind {
                "stderr" => {
                    stderr_seen.push_str(&data);
                    if !injected && stderr_seen.contains("Enter authorization code:") {
                        stdin_tx.send("4/0A-test-oauth-code\n".to_string()).unwrap();
                        injected = true;
                    }
                }
                "stdout" => stdout_seen.push_str(&data),
                "done" => {
                    done_status = Some(data);
                    break;
                }
                _ => {}
            }
        }

        assert!(
            injected,
            "stderr prompt was not received before EOF: {stderr_seen:?}"
        );
        assert!(
            stdout_seen.contains("AUTH_OK:4/0A-test-oauth-code"),
            "stdout={stdout_seen:?}"
        );
        assert_eq!(done_status.as_deref(), Some("true:None"));
        assert_eq!(pid_slot.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn copy_to_clipboard_forces_utf8_text_mime_type() {
        assert_eq!(WL_COPY_TEXT_ARGS, ["--type", "text/plain;charset=utf-8"]);
    }
}
