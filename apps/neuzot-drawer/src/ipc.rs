use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::paths;
use crate::services::wm_adapter::{AutoWmAdapter, FocusDir, WmAdapter};
use crate::state::drawer::DrawerSide;

#[derive(Debug, Clone)]
pub enum IpcCommand {
    DrawerToggle,
    DrawerSmartToggle,
    DrawerOpen,
    DrawerClose,
    DrawerUnfocus,
    DrawerFocus,
    DrawerToggleSide,
    DrawerSetSide(DrawerSide),
    DrawerSide(mpsc::SyncSender<&'static str>),
    DrawerState(mpsc::SyncSender<&'static str>),
    SmartFocus(FocusDir, mpsc::SyncSender<()>),
    SmartClose(mpsc::SyncSender<bool>),
    SmartWidthCycle(mpsc::SyncSender<bool>),
    SmartWidthAdjust(i32, mpsc::SyncSender<bool>),
    OpenTab(usize),
    OpenSystemKeyboard,
    CycleTab { reverse: bool },
    TranslatePopup,
    TranslatePopupClose,
    CheatsheetToggle,
    LocusToggle,
    LocusOpen,
    LocusClose,
    ControlToggle(Option<usize>),
    ControlOpen(Option<usize>),
    ControlClose,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    WideToggle,
    ThemeToggle,
    ThemeDefault,
    ThemeDark,
    ThemeLight,
    VolumeUp,
    VolumeDown,
    VolumeMute,
    VolumeMicMute,
    VolumeShow,
    Toast(String),
    Quit,
}

/// Pure wire-protocol representation of a single IPC line for unit-testable parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedIpcLine {
    QueryDrawerState,
    QueryDrawerSide,
    QuerySmartFocus(FocusDir),
    QuerySmartClose,
    QuerySmartWidthCycle,
    QuerySmartWidthAdjust(i32),
    DrawerToggle,
    DrawerSmartToggle,
    DrawerOpen,
    DrawerClose,
    DrawerUnfocus,
    DrawerFocus,
    DrawerToggleSide,
    DrawerSetSide(DrawerSide),
    OpenTab(usize),
    OpenSystemKeyboard,
    CycleTab { reverse: bool },
    TranslatePopup,
    TranslatePopupClose,
    CheatsheetToggle,
    LocusToggle,
    LocusOpen,
    LocusClose,
    ControlToggle(Option<usize>),
    ControlOpen(Option<usize>),
    ControlClose,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    WideToggle,
    ThemeToggle,
    ThemeDefault,
    ThemeDark,
    ThemeLight,
    VolumeUp,
    VolumeDown,
    VolumeMute,
    VolumeMicMute,
    VolumeShow,
    Toast(String),
    Quit,
}

pub fn parse_ipc_line(raw: &str) -> Option<ParsedIpcLine> {
    let trimmed = raw.trim();
    let cmd = trimmed.to_ascii_lowercase();
    if cmd == "drawer state" {
        return Some(ParsedIpcLine::QueryDrawerState);
    }
    if cmd == "drawer side" {
        return Some(ParsedIpcLine::QueryDrawerSide);
    }
    if let Some(rest) = cmd.strip_prefix("smart-focus ")
        && let Some(dir) = FocusDir::parse(rest)
    {
        return Some(ParsedIpcLine::QuerySmartFocus(dir));
    }
    if cmd == "smart-close" {
        return Some(ParsedIpcLine::QuerySmartClose);
    }
    if cmd == "smart-width-cycle" {
        return Some(ParsedIpcLine::QuerySmartWidthCycle);
    }
    if let Some(rest) = cmd.strip_prefix("smart-width-adjust ") {
        let delta = rest.trim().parse::<i32>().unwrap_or(0);
        return Some(ParsedIpcLine::QuerySmartWidthAdjust(delta));
    }
    match cmd.as_str() {
        "drawer toggle" | "toggle" => Some(ParsedIpcLine::DrawerToggle),
        "drawer smart-toggle" | "smart-toggle" => Some(ParsedIpcLine::DrawerSmartToggle),
        "drawer open" | "open" => Some(ParsedIpcLine::DrawerOpen),
        "drawer close" | "close" => Some(ParsedIpcLine::DrawerClose),
        "drawer unfocus" | "unfocus" => Some(ParsedIpcLine::DrawerUnfocus),
        "drawer focus" | "focus" => Some(ParsedIpcLine::DrawerFocus),
        "drawer toggle-side" | "drawer side toggle" | "toggle-side" => {
            Some(ParsedIpcLine::DrawerToggleSide)
        }
        "drawer side left" | "drawer left" => Some(ParsedIpcLine::DrawerSetSide(DrawerSide::Left)),
        "drawer side right" | "drawer right" => {
            Some(ParsedIpcLine::DrawerSetSide(DrawerSide::Right))
        }
        "tab ai" | "opentab ai" => Some(ParsedIpcLine::OpenTab(0)),
        "tab translate" | "opentab translate" => Some(ParsedIpcLine::OpenTab(1)),
        "tab apps" | "opentab apps" => Some(ParsedIpcLine::OpenTab(2)),
        "tab term" | "tab terminal" | "opentab term" | "opentab terminal" => {
            Some(ParsedIpcLine::OpenTab(3))
        }
        "tab system" | "tab sys" | "opentab system" | "opentab sys" => {
            Some(ParsedIpcLine::OpenTab(4))
        }
        "tab keyboard" | "tab kbd" | "tab keymap" | "opentab keyboard" | "opentab keymap" => {
            Some(ParsedIpcLine::OpenSystemKeyboard)
        }
        "drawer next-tab" | "tab next" | "next-tab" => {
            Some(ParsedIpcLine::CycleTab { reverse: false })
        }
        "drawer prev-tab" | "tab prev" | "prev-tab" => {
            Some(ParsedIpcLine::CycleTab { reverse: true })
        }
        "translate popup" | "translate cursor" => Some(ParsedIpcLine::TranslatePopup),
        "translate popup-close" => Some(ParsedIpcLine::TranslatePopupClose),
        "cheatsheet toggle" | "cheatsheet" => Some(ParsedIpcLine::CheatsheetToggle),
        "locus toggle" | "locus" => Some(ParsedIpcLine::LocusToggle),
        "locus open" => Some(ParsedIpcLine::LocusOpen),
        "locus close" => Some(ParsedIpcLine::LocusClose),
        "control toggle" | "control" => Some(ParsedIpcLine::ControlToggle(None)),
        "control open" => Some(ParsedIpcLine::ControlOpen(None)),
        "control close" => Some(ParsedIpcLine::ControlClose),
        "control audio" => Some(ParsedIpcLine::ControlOpen(Some(0))),
        "control network" => Some(ParsedIpcLine::ControlOpen(Some(1))),
        "control bluetooth" | "control bt" => Some(ParsedIpcLine::ControlOpen(Some(2))),
        "control display" => Some(ParsedIpcLine::ControlOpen(Some(3))),
        "zoom in" | "zoomin" => Some(ParsedIpcLine::ZoomIn),
        "zoom out" | "zoomout" => Some(ParsedIpcLine::ZoomOut),
        "zoom reset" | "zoomreset" => Some(ParsedIpcLine::ZoomReset),
        "wide toggle" | "toggle wide" => Some(ParsedIpcLine::WideToggle),
        "theme toggle" => Some(ParsedIpcLine::ThemeToggle),
        "theme default" => Some(ParsedIpcLine::ThemeDefault),
        "theme dark" => Some(ParsedIpcLine::ThemeDark),
        "theme light" => Some(ParsedIpcLine::ThemeLight),
        "volume up" | "vol up" => Some(ParsedIpcLine::VolumeUp),
        "volume down" | "vol down" => Some(ParsedIpcLine::VolumeDown),
        "volume mute" | "vol mute" => Some(ParsedIpcLine::VolumeMute),
        "volume mic-mute" | "vol mic-mute" | "volume micmute" => {
            Some(ParsedIpcLine::VolumeMicMute)
        }
        "volume show" | "osd volume" => Some(ParsedIpcLine::VolumeShow),
        "osd copy" | "copy toast" => Some(ParsedIpcLine::Toast("Copied!".to_string())),
        "quit" => Some(ParsedIpcLine::Quit),
        _ if cmd.starts_with("toast ") => {
            let raw_msg = trimmed.get(6..).unwrap_or("Copied!").trim();
            Some(ParsedIpcLine::Toast(raw_msg.to_string()))
        }
        _ => None,
    }
}

pub fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("RICE_SHELL_SOCK").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    paths::runtime_dir().join("rice-shell.sock")
}

fn query_ipc<T, F>(tx: &Sender<IpcCommand>, build: F) -> Option<T>
where
    F: FnOnce(mpsc::SyncSender<T>) -> IpcCommand,
{
    let (rtx, rrx) = mpsc::sync_channel(1);
    tx.send(build(rtx)).ok()?;
    rrx.recv_timeout(std::time::Duration::from_secs(2)).ok()
}

pub fn is_daemon_running() -> bool {
    UnixStream::connect(socket_path()).is_ok()
}

fn socket_identity(path: &Path) -> Option<(u64, u64)> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.dev(), meta.ino()))
}

fn peer_is_owner(stream: &UnixStream) -> bool {
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut cred as *mut libc::ucred as *mut libc::c_void,
            &mut len,
        )
    };
    rc == 0
        && len as usize >= std::mem::size_of::<libc::ucred>()
        && cred.uid == unsafe { libc::getuid() }
}

/// Owns the currently bound socket path. Unlinking is identity-checked so a
/// shutting-down daemon cannot remove the socket of its replacement.
pub struct SocketGuard {
    path: PathBuf,
    identity: (u64, u64),
}

impl Drop for SocketGuard {
    fn drop(&mut self) {
        if socket_identity(&self.path) == Some(self.identity) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Requests a clean shutdown and waits for the daemon's acknowledgement.
/// Older daemons that close without replying are treated as successful.
pub fn request_daemon_quit() -> Result<(), String> {
    let sock = socket_path();
    let mut stream = UnixStream::connect(&sock)
        .map_err(|e| format!("Cannot reach rice-shell at {}: {e}", sock.display()))?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    stream
        .write_all(b"quit\n")
        .map_err(|e| format!("Failed to send quit: {e}"))?;
    let mut resp = String::new();
    match BufReader::new(stream).read_line(&mut resp) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => Ok(()),
        Err(e) => Err(format!("Quit handshake failed: {e}")),
    }
}

pub fn wait_for_daemon_exit(timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if !is_daemon_running() {
            return true;
        }
        thread::sleep(Duration::from_millis(25));
    }
    !is_daemon_running()
}

const MAX_IPC_LINE_BYTES: u64 = 4096;

pub fn spawn_ipc_server(tx: Sender<IpcCommand>) -> Result<SocketGuard, String> {
    let sock = socket_path();
    if sock.exists() {
        if UnixStream::connect(&sock).is_ok() {
            return Err(format!("rice-shell is already running ({})", sock.display()));
        }
        let _ = fs::remove_file(&sock);
    }

    let listener = UnixListener::bind(&sock)
        .map_err(|e| format!("Failed to bind IPC socket at {}: {e}", sock.display()))?;
    if let Err(e) = fs::set_permissions(&sock, fs::Permissions::from_mode(0o600)) {
        drop(listener);
        let _ = fs::remove_file(&sock);
        return Err(format!("Failed to secure IPC socket {}: {e}", sock.display()));
    }
    let Some(identity) = socket_identity(&sock) else {
        drop(listener);
        let _ = fs::remove_file(&sock);
        return Err(format!("Cannot stat IPC socket {}", sock.display()));
    };
    let guard = SocketGuard {
        path: sock,
        identity,
    };

    thread::spawn(move || {
        for mut accepted in listener.incoming().flatten() {
            if !peer_is_owner(&accepted) {
                let _ = accepted.write_all(b"denied\n");
                continue;
            }
            let Ok(mut stream) = accepted.try_clone() else {
                continue;
            };
            let Ok(reader_stream) = accepted.try_clone() else {
                continue;
            };
            let tx = tx.clone();
            thread::spawn(move || {
                let _ = reader_stream.set_read_timeout(Some(Duration::from_millis(500)));
                let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                let mut reader = BufReader::new(reader_stream).take(MAX_IPC_LINE_BYTES);
                let mut line = String::new();
                if reader.read_line(&mut line).is_ok()
                    && let Some(parsed) = parse_ipc_line(&line)
                {
                    match parsed {
                    ParsedIpcLine::QueryDrawerState => {
                        if let Some(state_str) = query_ipc(&tx, IpcCommand::DrawerState) {
                            let _ = writeln!(stream, "{state_str}");
                        }
                    }
                    ParsedIpcLine::QueryDrawerSide => {
                        if let Some(side_str) = query_ipc(&tx, IpcCommand::DrawerSide) {
                            let _ = writeln!(stream, "{side_str}");
                        }
                    }
                    ParsedIpcLine::QuerySmartFocus(dir) => {
                        if query_ipc(&tx, |rtx| IpcCommand::SmartFocus(dir, rtx)).is_some() {
                            let _ = stream.write_all(b"ok\n");
                        }
                    }
                    ParsedIpcLine::QuerySmartClose => {
                        if let Some(handled) = query_ipc(&tx, IpcCommand::SmartClose) {
                            let resp: &[u8] = if handled { b"closed\n" } else { b"pass\n" };
                            let _ = stream.write_all(resp);
                        }
                    }
                    ParsedIpcLine::QuerySmartWidthCycle => {
                        if let Some(handled) = query_ipc(&tx, IpcCommand::SmartWidthCycle) {
                            let resp: &[u8] = if handled { b"handled\n" } else { b"pass\n" };
                            let _ = stream.write_all(resp);
                        }
                    }
                    ParsedIpcLine::QuerySmartWidthAdjust(delta) => {
                        if let Some(handled) =
                            query_ipc(&tx, |rtx| IpcCommand::SmartWidthAdjust(delta, rtx))
                        {
                            let resp: &[u8] = if handled { b"handled\n" } else { b"pass\n" };
                            let _ = stream.write_all(resp);
                        }
                    }
                    ParsedIpcLine::DrawerToggle => {
                        let _ = tx.send(IpcCommand::DrawerToggle);
                    }
                    ParsedIpcLine::DrawerSmartToggle => {
                        let _ = tx.send(IpcCommand::DrawerSmartToggle);
                    }
                    ParsedIpcLine::DrawerOpen => {
                        let _ = tx.send(IpcCommand::DrawerOpen);
                    }
                    ParsedIpcLine::DrawerClose => {
                        let _ = tx.send(IpcCommand::DrawerClose);
                    }
                    ParsedIpcLine::DrawerUnfocus => {
                        let _ = tx.send(IpcCommand::DrawerUnfocus);
                    }
                    ParsedIpcLine::DrawerFocus => {
                        let _ = tx.send(IpcCommand::DrawerFocus);
                    }
                    ParsedIpcLine::DrawerToggleSide => {
                        let _ = tx.send(IpcCommand::DrawerToggleSide);
                    }
                    ParsedIpcLine::DrawerSetSide(side) => {
                        let _ = tx.send(IpcCommand::DrawerSetSide(side));
                    }
                    ParsedIpcLine::OpenTab(idx) => {
                        let _ = tx.send(IpcCommand::OpenTab(idx));
                    }
                    ParsedIpcLine::OpenSystemKeyboard => {
                        let _ = tx.send(IpcCommand::OpenSystemKeyboard);
                    }
                    ParsedIpcLine::CycleTab { reverse } => {
                        let _ = tx.send(IpcCommand::CycleTab { reverse });
                    }
                    ParsedIpcLine::TranslatePopup => {
                        let _ = tx.send(IpcCommand::TranslatePopup);
                    }
                    ParsedIpcLine::TranslatePopupClose => {
                        let _ = tx.send(IpcCommand::TranslatePopupClose);
                    }
                    ParsedIpcLine::CheatsheetToggle => {
                        let _ = tx.send(IpcCommand::CheatsheetToggle);
                    }
                    ParsedIpcLine::LocusToggle => {
                        let _ = tx.send(IpcCommand::LocusToggle);
                    }
                    ParsedIpcLine::LocusOpen => {
                        let _ = tx.send(IpcCommand::LocusOpen);
                    }
                    ParsedIpcLine::LocusClose => {
                        let _ = tx.send(IpcCommand::LocusClose);
                    }
                    ParsedIpcLine::ControlToggle(sec) => {
                        let _ = tx.send(IpcCommand::ControlToggle(sec));
                    }
                    ParsedIpcLine::ControlOpen(sec) => {
                        let _ = tx.send(IpcCommand::ControlOpen(sec));
                    }
                    ParsedIpcLine::ControlClose => {
                        let _ = tx.send(IpcCommand::ControlClose);
                    }
                    ParsedIpcLine::ZoomIn => {
                        let _ = tx.send(IpcCommand::ZoomIn);
                    }
                    ParsedIpcLine::ZoomOut => {
                        let _ = tx.send(IpcCommand::ZoomOut);
                    }
                    ParsedIpcLine::ZoomReset => {
                        let _ = tx.send(IpcCommand::ZoomReset);
                    }
                    ParsedIpcLine::WideToggle => {
                        let _ = tx.send(IpcCommand::WideToggle);
                    }
                    ParsedIpcLine::ThemeToggle => {
                        let _ = tx.send(IpcCommand::ThemeToggle);
                    }
                    ParsedIpcLine::ThemeDefault => {
                        let _ = tx.send(IpcCommand::ThemeDefault);
                    }
                    ParsedIpcLine::ThemeDark => {
                        let _ = tx.send(IpcCommand::ThemeDark);
                    }
                    ParsedIpcLine::ThemeLight => {
                        let _ = tx.send(IpcCommand::ThemeLight);
                    }
                    ParsedIpcLine::VolumeUp => {
                        let _ = tx.send(IpcCommand::VolumeUp);
                    }
                    ParsedIpcLine::VolumeDown => {
                        let _ = tx.send(IpcCommand::VolumeDown);
                    }
                    ParsedIpcLine::VolumeMute => {
                        let _ = tx.send(IpcCommand::VolumeMute);
                    }
                    ParsedIpcLine::VolumeMicMute => {
                        let _ = tx.send(IpcCommand::VolumeMicMute);
                    }
                    ParsedIpcLine::VolumeShow => {
                        let _ = tx.send(IpcCommand::VolumeShow);
                    }
                    ParsedIpcLine::Toast(msg) => {
                        let _ = tx.send(IpcCommand::Toast(msg));
                    }
                    ParsedIpcLine::Quit => {
                        let _ = tx.send(IpcCommand::Quit);
                        let _ = stream.write_all(b"ok\n");
                    }
                }
            }
            });
        }
    });
    Ok(guard)
}

pub fn send_ipc_command(args: &[String]) -> Result<(), String> {
    let msg_body = args.join(" ");
    if msg_body.eq_ignore_ascii_case("drawer state") {
        let sock = socket_path();
        if let Ok(mut stream) = UnixStream::connect(&sock)
            && stream.write_all(b"drawer state\n").is_ok()
        {
            let mut reader = BufReader::new(stream);
            let mut resp = String::new();
            if reader.read_line(&mut resp).is_ok() {
                println!("{}", resp.trim());
                return Ok(());
            }
        }
        println!("closed");
        return Ok(());
    }
    if msg_body.eq_ignore_ascii_case("drawer side") {
        let sock = socket_path();
        if let Ok(mut stream) = UnixStream::connect(&sock)
            && stream.write_all(b"drawer side\n").is_ok()
        {
            let mut reader = BufReader::new(stream);
            let mut resp = String::new();
            if reader.read_line(&mut resp).is_ok() {
                println!("{}", resp.trim());
                return Ok(());
            }
        }
        println!("right");
        return Ok(());
    }
    if let Some(rest) = msg_body
        .to_ascii_lowercase()
        .strip_prefix("smart-focus ")
        && let Some(dir) = FocusDir::parse(rest)
    {
        let sock = socket_path();
        let line = format!("smart-focus {}\n", dir.as_str());
        if let Ok(mut stream) = UnixStream::connect(&sock)
            && stream.write_all(line.as_bytes()).is_ok()
        {
            let mut reader = BufReader::new(stream);
            let mut resp = String::new();
            if reader.read_line(&mut resp).is_ok() && resp.trim() == "ok" {
                return Ok(());
            }
        }
        AutoWmAdapter.focus_dir(dir);
        return Ok(());
    }
    if msg_body.eq_ignore_ascii_case("smart-close") {
        let sock = socket_path();
        if let Ok(mut stream) = UnixStream::connect(&sock)
            && stream.write_all(b"smart-close\n").is_ok()
        {
            let mut reader = BufReader::new(stream);
            let mut resp = String::new();
            if reader.read_line(&mut resp).is_ok() && resp.trim() == "closed" {
                return Ok(());
            }
        }
        crate::mango_ipc::dispatch("killclient");
        return Ok(());
    }
    if msg_body.eq_ignore_ascii_case("smart-width-cycle") {
        let sock = socket_path();
        if let Ok(mut stream) = UnixStream::connect(&sock)
            && stream.write_all(b"smart-width-cycle\n").is_ok()
        {
            let mut reader = BufReader::new(stream);
            let mut resp = String::new();
            if reader.read_line(&mut resp).is_ok() && resp.trim() == "handled" {
                return Ok(());
            }
        }
        let _ = Command::new(paths::bin_tool("smart-fullscreen-or-center")).spawn();
        return Ok(());
    }
    if let Some(rest) = msg_body.strip_prefix("smart-width-adjust ") {
        let delta = rest.trim().parse::<i32>().unwrap_or(0);
        let sock = socket_path();
        let line = format!("smart-width-adjust {delta}\n");
        if let Ok(mut stream) = UnixStream::connect(&sock)
            && stream.write_all(line.as_bytes()).is_ok()
        {
            let mut reader = BufReader::new(stream);
            let mut resp = String::new();
            if reader.read_line(&mut resp).is_ok() && resp.trim() == "handled" {
                return Ok(());
            }
        }
        let dir = if delta < 0 { "left" } else { "right" };
        let _ = Command::new(paths::mango_script("smart_window_adjust.sh"))
            .arg(dir)
            .spawn();
        return Ok(());
    }

    if msg_body.eq_ignore_ascii_case("quit") {
        return request_daemon_quit();
    }

    let sock = socket_path();
    let mut stream = match UnixStream::connect(&sock) {
        Ok(s) => s,
        Err(_) => {
            let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("rice-shell"));
            Command::new(&exe)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("Failed to launch daemon {}: {e}", exe.display()))?;

            let mut connected = None;
            for _ in 0..40 {
                if let Ok(s) = UnixStream::connect(&sock) {
                    connected = Some(s);
                    break;
                }
                thread::sleep(Duration::from_millis(25));
            }
            connected.ok_or_else(|| format!("Timed out waiting for {}", sock.display()))?
        }
    };
    let msg = format!("{msg_body}\n");
    stream
        .write_all(msg.as_bytes())
        .map_err(|e| format!("Failed to send command: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_sync_queries_and_deltas() {
        assert_eq!(parse_ipc_line("drawer state\n"), Some(ParsedIpcLine::QueryDrawerState));
        assert_eq!(
            parse_ipc_line("smart-focus left\n"),
            Some(ParsedIpcLine::QuerySmartFocus(FocusDir::Left))
        );
        assert_eq!(
            parse_ipc_line("SMART-FOCUS RIGHT"),
            Some(ParsedIpcLine::QuerySmartFocus(FocusDir::Right))
        );
        assert_eq!(parse_ipc_line("smart-focus up"), None);
        assert_eq!(parse_ipc_line("SMART-CLOSE"), Some(ParsedIpcLine::QuerySmartClose));
        assert_eq!(parse_ipc_line("smart-width-cycle"), Some(ParsedIpcLine::QuerySmartWidthCycle));
        assert_eq!(
            parse_ipc_line("smart-width-adjust -40\n"),
            Some(ParsedIpcLine::QuerySmartWidthAdjust(-40))
        );
        assert_eq!(
            parse_ipc_line("smart-width-adjust 40"),
            Some(ParsedIpcLine::QuerySmartWidthAdjust(40))
        );
    }

    #[test]
    fn parse_tabs_theme_volume_and_toast_preserving_case() {
        assert_eq!(parse_ipc_line("drawer smart-toggle"), Some(ParsedIpcLine::DrawerSmartToggle));
        assert_eq!(parse_ipc_line("tab ai"), Some(ParsedIpcLine::OpenTab(0)));
        assert_eq!(parse_ipc_line("tab translate"), Some(ParsedIpcLine::OpenTab(1)));
        assert_eq!(parse_ipc_line("tab apps"), Some(ParsedIpcLine::OpenTab(2)));
        assert_eq!(parse_ipc_line("opentab terminal"), Some(ParsedIpcLine::OpenTab(3)));
        assert_eq!(parse_ipc_line("translate popup"), Some(ParsedIpcLine::TranslatePopup));
        assert_eq!(parse_ipc_line("translate popup-close"), Some(ParsedIpcLine::TranslatePopupClose));
        assert_eq!(parse_ipc_line("theme dark"), Some(ParsedIpcLine::ThemeDark));
        assert_eq!(parse_ipc_line("vol mic-mute"), Some(ParsedIpcLine::VolumeMicMute));
        assert_eq!(
            parse_ipc_line("toast Hello World\n"),
            Some(ParsedIpcLine::Toast("Hello World".to_string()))
        );
        assert_eq!(parse_ipc_line("unknown command"), None);
    }
}
