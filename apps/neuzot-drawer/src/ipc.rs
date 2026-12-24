use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::env;
use neuzot_shell_common::drawer_socket::{endpoint, SocketGuard};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::comp_ipc::send_comp_ipc;
use crate::services::wm_adapter::{FocusDir, NeuzotCompWmAdapter, WmAdapter};
use crate::state::{TabId, drawer::DrawerSide};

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
    GestureTarget(u128, mpsc::SyncSender<&'static str>),
    LocusState(mpsc::SyncSender<&'static str>),
    TextPty(bool, mpsc::SyncSender<String>),
    #[cfg(debug_assertions)]
    LabDesktop(mpsc::SyncSender<String>),
    DrawerState(mpsc::SyncSender<&'static str>),
    SmartFocus(FocusDir, mpsc::SyncSender<bool>),
    SmartClose(mpsc::SyncSender<bool>),
    SmartWidthCycle(mpsc::SyncSender<bool>),
    SmartWidthAdjust(i32, mpsc::SyncSender<bool>),
    OpenTab(TabId),
    OpenDashboard,
    OpenApps,
    OpenSystemKeyboard,
    CycleTab { reverse: bool },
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
    AdjustLevel(crate::osd::LevelAction),
    Toast(String),
    WallpaperFolderPicked {
        dir: String,
        files: Vec<String>,
        first: Option<String>,
    },
    Quit(mpsc::SyncSender<bool>),
}

/// Pure wire-protocol representation of a single IPC line for unit-testable parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedIpcLine {
    QueryGestureTarget(u128),
    QueryTextPty(bool),
    #[cfg(debug_assertions)]
    QueryLabDesktop,
    QueryDrawerState,
    QueryLocusState,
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
    OpenTab(TabId),
    OpenDashboard,
    OpenApps,
    OpenSystemKeyboard,
    CycleTab { reverse: bool },
    TranslatePopup,
    TranslateCursor,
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
    AdjustLevel(crate::osd::LevelAction),
    Toast(String),
    Quit,
}

pub fn parse_ipc_line(raw: &str) -> Option<ParsedIpcLine> {
    use crate::osd::LevelAction;
    use ParsedIpcLine::AdjustLevel;
    let trimmed = raw.trim();
    let cmd = trimmed.to_ascii_lowercase();
    if let Some(at) = cmd.strip_prefix("drawer gesture-target ") {
        return Some(ParsedIpcLine::QueryGestureTarget(at.parse().ok()?));
    }
    if matches!(cmd.as_str(), "text-pty status" | "text-pty read") {
        return Some(ParsedIpcLine::QueryTextPty(cmd.ends_with("read")));
    }
    #[cfg(debug_assertions)]
    if cmd == "lab desktop" && env::var("NEUZOT_LAB").as_deref() == Ok("1") {
        return Some(ParsedIpcLine::QueryLabDesktop);
    }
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
        let delta = rest.trim().parse::<i32>().ok().filter(|d| *d != 0)?;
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
        "tab ai" | "opentab ai" => Some(ParsedIpcLine::OpenTab(TabId::Ai)),
        "tab dashboard" | "opentab dashboard" => Some(ParsedIpcLine::OpenDashboard),
        "tab translate" | "opentab translate" => Some(ParsedIpcLine::OpenTab(TabId::Translate)),
        "tab apps" | "opentab apps" => Some(ParsedIpcLine::OpenApps),
        "tab files" | "opentab files" => Some(ParsedIpcLine::OpenTab(TabId::Files)),
        "tab term" | "tab terminal" | "opentab term" | "opentab terminal" => {
            Some(ParsedIpcLine::OpenTab(TabId::Term))
        }
        "tab system" | "tab sys" | "opentab system" | "opentab sys" => {
            Some(ParsedIpcLine::OpenTab(TabId::System))
        }
        "tab memo" | "opentab memo" => Some(ParsedIpcLine::OpenTab(TabId::Memo)),
        "tab keyboard" | "tab kbd" | "tab keymap" | "opentab keyboard" | "opentab keymap" => {
            Some(ParsedIpcLine::OpenSystemKeyboard)
        }
        "drawer next-tab" | "tab next" | "next-tab" => {
            Some(ParsedIpcLine::CycleTab { reverse: false })
        }
        "drawer prev-tab" | "tab prev" | "prev-tab" => {
            Some(ParsedIpcLine::CycleTab { reverse: true })
        }
        "translate cursor" => Some(ParsedIpcLine::TranslateCursor),
        "translate popup" => Some(ParsedIpcLine::TranslatePopup),
        "translate popup-close" => Some(ParsedIpcLine::TranslatePopupClose),
        "cheatsheet toggle" | "cheatsheet" => Some(ParsedIpcLine::CheatsheetToggle),
        "locus toggle" | "locus" => Some(ParsedIpcLine::LocusToggle),
        "locus state" => Some(ParsedIpcLine::QueryLocusState),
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
        "volume up" | "vol up" => Some(AdjustLevel(LevelAction::VolumeUp)),
        "volume down" | "vol down" => Some(AdjustLevel(LevelAction::VolumeDown)),
        "volume mute" | "vol mute" => Some(AdjustLevel(LevelAction::Mute)),
        "volume mic-mute" | "vol mic-mute" | "volume micmute" | "vol micmute" => {
            Some(AdjustLevel(LevelAction::MicMute))
        }
        "volume show" | "vol show" | "osd volume" => Some(AdjustLevel(LevelAction::VolumeShow)),
        "brightness up" => Some(AdjustLevel(LevelAction::BrightnessUp)),
        "brightness down" => Some(AdjustLevel(LevelAction::BrightnessDown)),
        "brightness show" | "osd brightness" => Some(AdjustLevel(LevelAction::BrightnessShow)),
        "osd copy" | "copy toast" => Some(ParsedIpcLine::Toast("✓".to_string())),
        "quit" => Some(ParsedIpcLine::Quit),
        _ if cmd.starts_with("toast ") => {
            let raw_msg = trimmed.get(6..).unwrap_or("Copied!").trim();
            Some(ParsedIpcLine::Toast(raw_msg.to_string()))
        }
        _ => None,
    }
}


const QUERY_TIMEOUT: Duration = Duration::from_secs(2);

fn query_with_timeout<T, F>(
    tx: &Sender<IpcCommand>,
    build: F,
    timeout: Duration,
) -> Result<T, mpsc::RecvTimeoutError>
where
    F: FnOnce(mpsc::SyncSender<T>) -> IpcCommand,
{
    let (rtx, rrx) = mpsc::sync_channel(1);
    tx.send(build(rtx)).map_err(|_| mpsc::RecvTimeoutError::Disconnected)?;
    rrx.recv_timeout(timeout)
}

fn query_ipc<T, F>(tx: &Sender<IpcCommand>, build: F) -> Option<T>
where
    F: FnOnce(mpsc::SyncSender<T>) -> IpcCommand,
{
    query_with_timeout(tx, build, QUERY_TIMEOUT).ok()
}

// "drawer state" replies: closed, open, focused, or busy while a slow frame
// blocks dispatch. Keep reads ordered with actions on the same UI queue.
fn drawer_state_reply(tx: &Sender<IpcCommand>, timeout: Duration) -> Option<&'static str> {
    match query_with_timeout(tx, IpcCommand::DrawerState, timeout) {
        Ok(state) => Some(state),
        Err(mpsc::RecvTimeoutError::Timeout) => Some("busy"),
        Err(mpsc::RecvTimeoutError::Disconnected) => None,
    }
}

pub fn is_daemon_running() -> bool {
    endpoint().connect().is_ok()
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

/// Requests a clean shutdown and waits for the daemon's acknowledgement.
/// Older daemons that close without replying are treated as successful.
pub fn request_daemon_quit() -> Result<(), String> {
    let mut stream = endpoint().connect().map_err(|e| format!("Cannot reach neuzot-drawer: {e}"))?;
    let _ = stream.set_read_timeout(Some(QUERY_TIMEOUT + Duration::from_millis(500)));
    stream
        .write_all(b"quit\n")
        .map_err(|e| format!("Failed to send quit: {e}"))?;
    let mut resp = String::new();
    match BufReader::new(stream).read_line(&mut resp) {
        Ok(0) => Ok(()),
        Ok(_) if resp.trim() == "ok" => Ok(()),
        Ok(_) => Err(format!("Drawer did not quit: {}", resp.trim())),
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

fn read_command(input: impl Read) -> Option<ParsedIpcLine> {
    let mut line = String::new();
    BufReader::new(input).take(MAX_IPC_LINE_BYTES).read_line(&mut line).ok()?;
    // Never turn a truncated request into a different, valid action.
    if !line.ends_with('\n') {
        return None;
    }
    parse_ipc_line(&line)
}

pub fn spawn_ipc_server(tx: Sender<IpcCommand>) -> Result<SocketGuard, String> {
    let (listener, guard) = endpoint().bind().map_err(|e| format!("Cannot bind neuzot-drawer IPC socket: {e}"))?;

    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            if !peer_is_owner(&stream) {
                let _ = stream.write_all(b"denied\n");
                continue;
            }
            let tx = tx.clone();
            if let Err(error) = thread::Builder::new().spawn(move || {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                let Some(parsed) = read_command(&stream) else { return };
                match parsed {
                    ParsedIpcLine::TranslatePopup | ParsedIpcLine::TranslateCursor | ParsedIpcLine::TranslatePopupClose => {
                        if let Err(err) = forward_popup(parsed) {
                            eprintln!("popup launch failed: {err}");
                        }
                    }
                    ParsedIpcLine::QueryGestureTarget(at) => {
                        if let Some(target) = query_ipc(&tx, |reply| IpcCommand::GestureTarget(at, reply)) {
                            let _ = writeln!(stream, "{target}");
                        }
                    }
                    ParsedIpcLine::QueryLocusState => {
                        if let Some(status) = query_ipc(&tx, IpcCommand::LocusState) {
                            let _ = writeln!(stream, "{status}");
                        }
                    }
                    ParsedIpcLine::QueryTextPty(read) => {
                        if let Some(result) = query_ipc(&tx, |reply| IpcCommand::TextPty(read, reply)) {
                            let _ = writeln!(stream, "{result}");
                        }
                    }
                    #[cfg(debug_assertions)]
                    ParsedIpcLine::QueryLabDesktop => {
                        if let Some(value) = query_ipc(&tx, IpcCommand::LabDesktop) {
                            let _ = writeln!(stream, "{value}");
                        }
                    }
                    ParsedIpcLine::QueryDrawerState => {
                        if let Some(state_str) = drawer_state_reply(&tx, QUERY_TIMEOUT) {
                            let _ = writeln!(stream, "{state_str}");
                        }
                    }
                    ParsedIpcLine::QueryDrawerSide => {
                        if let Some(side_str) = query_ipc(&tx, IpcCommand::DrawerSide) {
                            let _ = writeln!(stream, "{side_str}");
                        }
                    }
                    ParsedIpcLine::QuerySmartFocus(dir) => {
                        if let Some(confirmed) = query_ipc(&tx, |rtx| IpcCommand::SmartFocus(dir, rtx)) {
                            let reply = if confirmed { "ok" } else { "unconfirmed" };
                            let _ = writeln!(stream, "{reply}");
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
                    ParsedIpcLine::OpenApps => {
                        let _ = tx.send(IpcCommand::OpenApps);
                    }
                    ParsedIpcLine::OpenTab(tab) => {
                        let _ = tx.send(IpcCommand::OpenTab(tab));
                    }
                    ParsedIpcLine::OpenDashboard => {
                        let _ = tx.send(IpcCommand::OpenDashboard);
                    }
                    ParsedIpcLine::OpenSystemKeyboard => {
                        let _ = tx.send(IpcCommand::OpenSystemKeyboard);
                    }
                    ParsedIpcLine::CycleTab { reverse } => {
                        let _ = tx.send(IpcCommand::CycleTab { reverse });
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
                    ParsedIpcLine::AdjustLevel(action) => {
                        let _ = tx.send(IpcCommand::AdjustLevel(action));
                    }
                    ParsedIpcLine::Toast(msg) => {
                        let _ = tx.send(IpcCommand::Toast(msg));
                    }
                    ParsedIpcLine::Quit => {
                        let result = match query_ipc(&tx, IpcCommand::Quit) {
                            Some(true) => "ok",
                            Some(false) => "memo could not be saved",
                            None => "no response",
                        };
                        let _ = writeln!(stream, "{result}");
                    }
                }
            }) {
                eprintln!("Could not start a drawer IPC handler: {error}");
            }
        }
    });
    Ok(guard)
}

fn read_reply(stream: UnixStream) -> Result<String, String> {
    stream.set_read_timeout(Some(Duration::from_millis(2500))).map_err(|e| e.to_string())?;
    let mut reply = String::new();
    BufReader::new(stream).take(256).read_line(&mut reply).map_err(|e| e.to_string())?;
    if !reply.ends_with('\n') || reply.trim().is_empty() {
        return Err("incomplete drawer reply".into());
    }
    Ok(reply.trim().to_owned())
}

// Once connected, a missing reply may mean the drawer already acted.
fn request_reply(line: &str) -> Result<Option<String>, String> {
    let mut stream = match endpoint().connect() {
        Ok(stream) => stream,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    stream.set_write_timeout(Some(Duration::from_millis(500))).map_err(|e| e.to_string())?;
    writeln!(stream, "{line}").map_err(|e| e.to_string())?;
    read_reply(stream).map(Some)
}

// Retry only an explicitly busy read, never a command that may have acted.
// If both attempts are busy, callers can poll without inferring a focus change.
fn request_drawer_state(
    mut request: impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<String, String> {
    let state = match request("drawer state")? {
        None => return Ok("closed".into()),
        Some(state) if state == "busy" => request("drawer state")?
            .ok_or("drawer disconnected during state query")?,
        Some(state) => state,
    };
    match state.as_str() {
        "open" | "closed" | "focused" | "busy" => Ok(state),
        _ => Err("invalid drawer state".into()),
    }
}

fn should_pass(reply: Option<&str>, handled: &str) -> Result<bool, String> {
    match reply {
        None | Some("pass") => Ok(true),
        Some(value) if value == handled => Ok(false),
        _ => Err("unexpected drawer reply".into()),
    }
}

// Keep existing keyboard mappings and direct socket clients working without
// starting the drawer or routing translation through its event loop.
fn forward_popup(cmd: ParsedIpcLine) -> Result<(), String> {
    let action = match cmd {
        ParsedIpcLine::TranslatePopup => "selection",
        ParsedIpcLine::TranslateCursor => "cursor",
        ParsedIpcLine::TranslatePopupClose => "close",
        _ => return Err("invalid popup request".into()),
    };
    let exe = env::current_exe().map_err(|e| e.to_string())?.with_file_name("neuzot-mouse-popup");
    let mut child = Command::new(exe).arg(action).spawn().map_err(|e| e.to_string())?;
    std::thread::spawn(move || { let _ = child.wait(); });
    Ok(())
}

pub fn send_ipc_command(args: &[String]) -> Result<(), String> {
    let msg_body = args.join(" ");
    if msg_body.len() >= MAX_IPC_LINE_BYTES as usize || msg_body.contains('\n') {
        return Err("invalid drawer command length or separator".into());
    }
    let parsed = parse_ipc_line(&msg_body).ok_or("invalid drawer command")?;
    match parsed {
        #[cfg(debug_assertions)]
        ParsedIpcLine::QueryLabDesktop => return Err("socket only".into()),
        ParsedIpcLine::QueryTextPty(_) => return Err("socket only".into()),
        ParsedIpcLine::QueryGestureTarget(_) => {
            println!("{}", request_reply(&msg_body)?.as_deref().unwrap_or("blocked"));
            return Ok(());
        }
        ParsedIpcLine::QueryLocusState => {
            println!("{}", request_reply("locus state")?.as_deref().unwrap_or("closed"));
            return Ok(());
        }
        ParsedIpcLine::QueryDrawerState => {
            println!("{}", request_drawer_state(request_reply)?);
            return Ok(());
        }
        ParsedIpcLine::QueryDrawerSide => {
            println!("{}", request_reply("drawer side")?.as_deref().unwrap_or("right"));
            return Ok(());
        }
        ParsedIpcLine::QuerySmartFocus(dir) => {
            let reply = request_reply(&format!("smart-focus {}", dir.as_str()))?;
            if reply.as_deref() == Some("unconfirmed")
                || (should_pass(reply.as_deref(), "ok")? && !NeuzotCompWmAdapter.focus_dir(dir))
            {
                return Err("Window focus was not confirmed by neuzot-comp".into());
            }
            return Ok(());
        }
        ParsedIpcLine::QuerySmartClose => {
            if should_pass(request_reply("smart-close")?.as_deref(), "closed")?
                && send_comp_ipc("close").as_deref() != Some("ok")
            {
                return Err("Window close was not confirmed by neuzot-comp".into());
            }
            return Ok(());
        }
        ParsedIpcLine::QuerySmartWidthCycle => {
            // Super+A cycles drawer widths only. Full screen has its own binding.
            return match request_reply("smart-width-cycle")?.as_deref() {
                None | Some("handled" | "pass") => Ok(()),
                _ => Err("unexpected drawer reply".into()),
            };
        }
        ParsedIpcLine::QuerySmartWidthAdjust(delta) => {
            if should_pass(request_reply(&format!("smart-width-adjust {delta}"))?.as_deref(), "handled")? {
                let command = format!("resize-focused width {delta}");
                return match send_comp_ipc(&command).as_deref() {
                    Some("ok") => Ok(()),
                    Some(reply) if serde_json::from_str::<serde_json::Value>(reply)
                        .is_ok_and(|value| value["ok"] == false) => Err("Compositor rejected window resize".into()),
                    _ => Err("Window resize was not confirmed by neuzot-comp".into()),
                };
            }
            return Ok(());
        }
        cmd @ (ParsedIpcLine::TranslatePopup | ParsedIpcLine::TranslateCursor | ParsedIpcLine::TranslatePopupClose) => return forward_popup(cmd),
        ParsedIpcLine::Quit => return request_daemon_quit(),
        _ => {}
    }

    let sock = endpoint();
    let mut stream = match sock.connect() {
        Ok(s) => s,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {
            // A running drawer (including an older version) owns the request once
            // connected. Only a missing listener permits direct, headless handling.
            match parsed {
                ParsedIpcLine::Toast(text) => {
                    return crate::osd::toast(&text).map_err(|e| format!("OSD send failed: {e}"));
                }
                ParsedIpcLine::AdjustLevel(action) => {
                    crate::services::volume::standalone(action);
                    return Ok(());
                }
                _ => {}
            }
            let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("neuzot-drawer"));
            Command::new(&exe)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("Failed to launch daemon {}: {e}", exe.display()))?;

            let mut connected = None;
            for _ in 0..40 {
                if let Ok(s) = sock.connect() {
                    connected = Some(s);
                    break;
                }
                thread::sleep(Duration::from_millis(25));
            }
            connected.ok_or_else(|| format!("Timed out waiting for {}", sock.path().display()))?
        }
        Err(e) => return Err(format!("Cannot reach neuzot-drawer: {e}")),
    };
    stream.set_write_timeout(Some(Duration::from_millis(500))).map_err(|e| e.to_string())?;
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
    fn truncated_commands_never_trigger_an_action() {
        assert!(read_command("quit".as_bytes()).is_none());
        let padded = format!("quit{:4092}\n", "");
        assert!(read_command(padded.as_bytes()).is_none());
        assert!(matches!(read_command("quit\n".as_bytes()), Some(ParsedIpcLine::Quit)));
    }

    #[test]
    fn delayed_drawer_state_does_not_consume_the_next_reply() {
        use smithay_client_toolkit::reexports::calloop::channel;
        let (tx, rx) = channel::channel();
        // The UI has not yet dispatched the first read.
        assert_eq!(drawer_state_reply(&tx, Duration::ZERO), Some("busy"));
        let IpcCommand::DrawerState(late) = rx.recv().unwrap() else { panic!() };
        assert!(late.send("closed").is_err());
        let ui = thread::spawn(move || {
            for expected in ["open", "focused"].into_iter().cycle().take(100) {
                let IpcCommand::DrawerState(reply) = rx.recv().unwrap() else { panic!() };
                reply.send(expected).unwrap();
            }
        });
        for expected in ["open", "focused"].into_iter().cycle().take(100) {
            assert_eq!(drawer_state_reply(&tx, QUERY_TIMEOUT), Some(expected));
        }
        ui.join().unwrap();
        assert_eq!(drawer_state_reply(&tx, QUERY_TIMEOUT), None);
    }

    #[test]
    fn only_busy_state_reads_retry_once() {
        for second in [Some("focused"), Some("busy"), None] {
            let mut replies = [Some("busy"), second].into_iter();
            let result = request_drawer_state(|line| {
                assert_eq!(line, "drawer state");
                Ok(replies.next().unwrap().map(str::to_owned))
            });
            assert_eq!(result.ok().as_deref(), second);
            assert!(replies.next().is_none());
        }
        assert_eq!(request_drawer_state(|_| Ok(None)).unwrap(), "closed");
        let mut attempts = 0;
        assert!(request_drawer_state(|_| {
            attempts += 1;
            Err("incomplete drawer reply".into())
        }).is_err());
        assert_eq!(attempts, 1);
        assert!(should_pass(Some("busy"), "closed").is_err());
    }

    #[test]
    fn malformed_state_is_never_accepted_or_retried() {
        for replies in [vec!["foc"], vec!["busy", "ok"]] {
            let mut replies = replies.into_iter();
            let result = request_drawer_state(|_| Ok(Some(replies.next().unwrap().into())));
            assert_eq!(result.unwrap_err(), "invalid drawer state");
            assert!(replies.next().is_none());
        }
    }

    #[test]
    fn incomplete_replies_do_not_trigger_window_actions() {
        for data in ["", "pass", "\n"] {
            let (stream, mut peer) = UnixStream::pair().unwrap();
            peer.write_all(data.as_bytes()).unwrap();
            drop(peer);
            assert!(read_reply(stream).is_err());
        }
        assert!(should_pass(Some("unexpected"), "closed").is_err());
        assert!(should_pass(Some("unconfirmed"), "ok").is_err());
        assert!(!should_pass(Some("ok"), "ok").unwrap());
        assert!(should_pass(None, "ok").unwrap());
        assert!(!should_pass(Some("closed"), "closed").unwrap());
        assert!(should_pass(Some("pass"), "closed").unwrap());
        assert!(parse_ipc_line("smart-width-adjust xyz").is_none());
        assert!(parse_ipc_line("smart-width-adjust 0").is_none());
    }

    #[test]
    fn parse_sync_queries_and_deltas() {
        assert_eq!(parse_ipc_line("drawer gesture-target 42"), Some(ParsedIpcLine::QueryGestureTarget(42)));
        assert!(parse_ipc_line("drawer gesture-target xyz").is_none());
        assert_eq!(parse_ipc_line("locus state\n"), Some(ParsedIpcLine::QueryLocusState));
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
        assert_eq!(parse_ipc_line("tab ai"), Some(ParsedIpcLine::OpenTab(TabId::Ai)));
        assert_eq!(parse_ipc_line("tab dashboard"), Some(ParsedIpcLine::OpenDashboard));
        assert_eq!(parse_ipc_line("tab translate"), Some(ParsedIpcLine::OpenTab(TabId::Translate)));
        assert_eq!(parse_ipc_line("tab apps"), Some(ParsedIpcLine::OpenApps));
        assert_eq!(parse_ipc_line("tab files"), Some(ParsedIpcLine::OpenTab(TabId::Files)));
        assert_eq!(parse_ipc_line("opentab files"), Some(ParsedIpcLine::OpenTab(TabId::Files)));
        assert_eq!(parse_ipc_line("tab system"), Some(ParsedIpcLine::OpenTab(TabId::System)));
        assert_eq!(parse_ipc_line("tab memo"), Some(ParsedIpcLine::OpenTab(TabId::Memo)));
        assert_eq!(parse_ipc_line("opentab terminal"), Some(ParsedIpcLine::OpenTab(TabId::Term)));
        assert_eq!(parse_ipc_line("translate cursor"), Some(ParsedIpcLine::TranslateCursor));
        assert_eq!(parse_ipc_line("translate popup"), Some(ParsedIpcLine::TranslatePopup));
        assert_eq!(parse_ipc_line("translate popup-close"), Some(ParsedIpcLine::TranslatePopupClose));
        assert_eq!(parse_ipc_line("theme dark"), Some(ParsedIpcLine::ThemeDark));
        use crate::osd::LevelAction;
        for (line, action) in [
            ("volume up", LevelAction::VolumeUp),
            ("vol down", LevelAction::VolumeDown),
            ("volume mute", LevelAction::Mute),
            ("vol mic-mute", LevelAction::MicMute),
            ("volume micmute", LevelAction::MicMute),
            ("volume show", LevelAction::VolumeShow),
            ("osd volume", LevelAction::VolumeShow),
            ("brightness up", LevelAction::BrightnessUp),
            ("brightness down", LevelAction::BrightnessDown),
            ("brightness show", LevelAction::BrightnessShow),
            ("osd brightness", LevelAction::BrightnessShow),
        ] {
            assert_eq!(parse_ipc_line(line), Some(ParsedIpcLine::AdjustLevel(action)));
        }
        for line in ["osd copy\n", "copy toast\n", "toast ✓\n"] {
            assert_eq!(read_command(line.as_bytes()), Some(ParsedIpcLine::Toast("✓".into())));
        }
        assert_eq!(
            parse_ipc_line("toast Hello World\n"),
            Some(ParsedIpcLine::Toast("Hello World".to_string()))
        );
        assert_eq!(parse_ipc_line("unknown command"), None);
    }
}

// The mouse asks after crossing the drag threshold, potentially outside the panel.
// Both processes timestamp transitions in Unix nanoseconds on this host.
#[derive(Default)]
pub(crate) struct PointerHistory(std::collections::VecDeque<(u128, bool)>);

impl PointerHistory {
    pub(crate) fn record(&mut self, inside: bool) {
        if self.0.back().is_some_and(|&(_, last)| last == inside) {
            return;
        }
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        if self.0.len() == 32 {
            self.0.pop_front();
        }
        self.0.push_back((at, inside));
    }

    pub(crate) fn target(&self, at: u128, state: &str) -> &'static str {
        let inside = self.0.iter().rev().find(|&&(t, _)| t <= at).is_some_and(|&(_, hit)| hit);
        match (inside, state) {
            (true, "open" | "focused") => "drawer",
            (false, "closed" | "open") => "client",
            _ => "blocked",
        }
    }
}

#[test]
fn gesture_stays_on_press_surface() {
    let history = PointerHistory([(10, true), (20, false)].into());
    assert_eq!(history.target(15, "open"), "drawer");
    assert_eq!(history.target(15, "closed"), "blocked");
    assert_eq!(history.target(25, "focused"), "blocked");
    assert_eq!(history.target(25, "open"), "client");
}
