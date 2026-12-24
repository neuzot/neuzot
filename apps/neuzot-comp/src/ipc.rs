use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{
        fs::{FileTypeExt, MetadataExt},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
};

use tracing::warn;

use crate::{
    layout::{FocusDirection, LayoutMode},
    state::{ManagedWindow, NeuzotCompState, ResizeAxis},
};

mod desktop;
pub(crate) use desktop::{ClientLease, Desktop};

pub fn default_ipc_socket_path() -> PathBuf {
    if let Ok(p) = std::env::var("NEUZOT_COMP_SOCK") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") {
        if !runtime.is_empty() {
            return PathBuf::from(runtime).join("neuzot-comp.sock");
        }
    }
    PathBuf::from("/tmp/neuzot-comp.sock")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcCommand {
    Status,
    SessionStart,
    SessionStatus,
    Monitors,
    Clients,
    Focused,
    DialTarget(u128),
    DialFocus(u64),
    Browser(Option<u64>, neuzot_proto::browser::BrowserCommand),
    Cursor,
    TextTarget(bool),
    SwitchWorkspace(usize),
    RelativeWorkspace {
        step: isize,
        occupied: bool,
        carry: bool,
    },
    MoveTile(FocusDirection),
    ResizeFocused(ResizeAxis, i32),
    MoveToWorkspace(usize),
    MoveFocusedId(u64, usize),
    MapDrop(u64, usize, Option<u64>),
    SetLayout(LayoutMode),
    CycleLayout,
    FocusDelta(isize),
    FocusDir(FocusDirection),
    Overview,
    FocusId(u64),
    ToggleFloating,
    ToggleMaximized,
    ToggleFullscreen,
    CloseFocused,
    SpawnTerminal,
    Spawn(String),
    Reload,
    Quit,
}

pub fn parse_ipc_command(line: &str) -> Result<IpcCommand, String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Err("empty ipc command".to_string());
    }

    // Handle `spawn <cmd...>` before splitting whitespace so inner arguments/quotes stay intact.
    if let Some(rest) = trimmed.strip_prefix("spawn") {
        if rest.is_empty() {
            return Err("spawn requires a command".to_string());
        }
        if rest.starts_with(char::is_whitespace) {
            let cmd = rest.trim();
            if cmd.is_empty() {
                return Err("spawn requires a command".to_string());
            }
            return Ok(IpcCommand::Spawn(cmd.to_string()));
        }
    }

    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    match parts.as_slice() {
        ["status"] => Ok(IpcCommand::Status),
        ["session-start"] => Ok(IpcCommand::SessionStart),
        ["session-status"] => Ok(IpcCommand::SessionStatus),
        ["monitors"] => Ok(IpcCommand::Monitors),
        ["clients"] => Ok(IpcCommand::Clients),
        ["browser", target, action] => {
            let id = match *target {
                "focused" => None,
                value => Some(value.parse().map_err(|_| "invalid window id")?),
            };
            let cmd = neuzot_proto::browser::BrowserCommand::parse(action)
                .ok_or("unknown browser action")?;
            Ok(IpcCommand::Browser(id, cmd))
        }
        ["dial-target", at] => at
            .parse()
            .map(IpcCommand::DialTarget)
            .map_err(|_| "invalid timestamp".into()),
        ["dial-focus", id] => id
            .parse()
            .map(IpcCommand::DialFocus)
            .map_err(|_| "invalid id".into()),
        ["focused"] => Ok(IpcCommand::Focused),
        ["text-target", "selection"] => Ok(IpcCommand::TextTarget(true)),
        ["text-target", "pointer"] => Ok(IpcCommand::TextTarget(false)),
        ["cursor"] => Ok(IpcCommand::Cursor),
        ["resize-focused", axis, step] => {
            let axis = match *axis {
                "width" => ResizeAxis::Width,
                "height" => ResizeAxis::Height,
                _ => return Err("expected width or height".into()),
            };
            let step = step.parse::<i32>().ok()
                .filter(|v| (1..=4096).contains(&v.unsigned_abs()))
                .ok_or("expected a nonzero resize step within 4096 pixels")?;
            Ok(IpcCommand::ResizeFocused(axis, step))
        }
        ["move-tile", dir] => FocusDirection::from_arg(dir)
            .map(IpcCommand::MoveTile)
            .ok_or_else(|| format!("invalid direction: {dir}")),
        [op @ ("ws" | "move-ws"), dir @ ("next" | "prev")]
        | [op @ "ws", dir @ ("next-used" | "prev-used")] => Ok(IpcCommand::RelativeWorkspace {
            step: if dir.starts_with("next") { 1 } else { -1 },
            occupied: dir.ends_with("-used"),
            carry: *op == "move-ws",
        }),
        ["ws", n] => parse_ws(n).map(IpcCommand::SwitchWorkspace),
        ["map-drop", id, n, anchor] => Ok(IpcCommand::MapDrop(
            id.parse().map_err(|_| "invalid window id")?,
            parse_ws(n)?,
            if *anchor == "end" { None } else { Some(anchor.parse().map_err(|_| "invalid target")?) },
        )),
        ["move-id", id, n] => Ok(IpcCommand::MoveFocusedId(
            id.parse().map_err(|_| "invalid window id")?,
            parse_ws(n)?,
        )),
        ["move-ws", n] => parse_ws(n).map(IpcCommand::MoveToWorkspace),
        ["layout", "next"] => Ok(IpcCommand::CycleLayout),
        ["layout", mode] => LayoutMode::from_arg(mode)
            .map(IpcCommand::SetLayout)
            .ok_or_else(|| format!("unknown layout: {mode}")),
        ["focus", "next"] => Ok(IpcCommand::FocusDelta(1)),
        ["focus", "prev"] => Ok(IpcCommand::FocusDelta(-1)),
        ["focus-dir", dir] => FocusDirection::from_arg(dir)
            .map(IpcCommand::FocusDir)
            .ok_or_else(|| format!("unknown focus direction: {dir}")),
        ["overview"] => Ok(IpcCommand::Overview),
        ["focus-id", id] => id
            .parse::<u64>()
            .map(IpcCommand::FocusId)
            .map_err(|_| format!("invalid window id: {id}")),
        ["toggle-floating"] => Ok(IpcCommand::ToggleFloating),
        ["toggle-maximized"] => Ok(IpcCommand::ToggleMaximized),
        ["toggle-fullscreen"] => Ok(IpcCommand::ToggleFullscreen),
        ["close"] => Ok(IpcCommand::CloseFocused),
        ["spawn-terminal"] => Ok(IpcCommand::SpawnTerminal),
        ["reload"] => Ok(IpcCommand::Reload),
        ["quit"] => Ok(IpcCommand::Quit),
        _ => Err(format!("unknown ipc command: {trimmed}")),
    }
}

fn parse_ws(s: &str) -> Result<usize, String> {
    let n: usize = s.parse().map_err(|_| format!("invalid workspace: {s}"))?;
    if (1..=9).contains(&n) {
        Ok(n - 1)
    } else {
        Err(format!("workspace out of range (1..=9): {n}"))
    }
}

pub struct IpcServer {
    path: PathBuf,
    listener: UnixListener,
    identity: (u64, u64),
    pending: Vec<Pending>,
}

impl IpcServer {
    pub fn bind(path: PathBuf) -> std::io::Result<Self> {
        let listener = match UnixListener::bind(&path) {
            Ok(listener) => listener,
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
                let old = fs::symlink_metadata(&path)?;
                if !old.file_type().is_socket()
                    || !UnixStream::connect(&path)
                        .is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionRefused)
                {
                    return Err(error);
                }
                let current = fs::symlink_metadata(&path)?;
                if (old.dev(), old.ino()) != (current.dev(), current.ino()) {
                    return Err(error);
                }
                fs::remove_file(&path)?;
                UnixListener::bind(&path)?
            }
            Err(e) => return Err(e),
        };
        let meta = fs::symlink_metadata(&path)?;
        let identity = (meta.dev(), meta.ino());
        listener.set_nonblocking(true)?;
        Ok(Self {
            path,
            listener,
            identity,
            pending: Vec::new(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn poll(&mut self, state: &mut NeuzotCompState) {
        for _ in 0..8 {
            if self.pending.len() >= 32 {
                break;
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Ok(peer) = Pending::new(stream) {
                        self.pending.push(peer);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) => {
                    warn!(%e,"IPC accept error");
                    break;
                }
            }
        }
        self.pending.retain_mut(|peer| {
            peer.advance(|line, stream| {
                if line == "hold-unlocked" {
                    state.lock_watchers.subscribe(stream, state.locked);
                    return None;
                }
                if let Some(display) = line.strip_prefix("watch-desktop ") {
                    state.watch_desktop(display, stream);
                    return None;
                }
                Some(match parse_ipc_command(line) {
                    Ok(cmd) => execute_ipc_command(cmd, state),
                    Err(err) => serde_json::json!({"ok":false,"error":err}).to_string(),
                })
            })
        });
    }
}

/// The socket itself represents one unlocked interval. Closing it revokes
/// every outstanding holder. Unlocking never revives an old connection.
#[derive(Default)]
pub struct LockWatchers(Vec<UnixStream>);

impl LockWatchers {
    fn subscribe(&mut self, socket: &UnixStream, locked: bool) {
        if locked { return; }
        self.0.retain_mut(|s| {
            s.read(&mut [0]).is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
        });
        if self.0.len() >= 32 { return; }
        let Ok(mut stream) = socket.try_clone() else { return };
        if stream.write_all(b"ok\n").is_ok() {
            self.0.push(stream);
        }
    }

    pub fn revoke(&mut self) {
        self.0.clear();
    }
}

#[test]
fn unlocked_connections_expire_permanently_at_lock() {
    let mut watchers = LockWatchers::default();
    let mut connect = |locked| {
        let (client, server) = UnixStream::pair().unwrap();
        server.set_nonblocking(true).unwrap();
        watchers.subscribe(&server, locked);
        client.set_nonblocking(true).unwrap();
        client
    };
    let mut client = connect(false);
    let mut bytes = [0; 3];
    client.read_exact(&mut bytes).unwrap();
    assert_eq!(&bytes, b"ok\n");
    for _ in 0..64 {
        connect(false).read_exact(&mut bytes).unwrap();
    }
    assert_eq!(connect(true).read(&mut bytes).unwrap(), 0);
    watchers.revoke();
    assert_eq!(client.read(&mut bytes).unwrap(), 0);
}

struct Pending {
    stream: UnixStream,
    input: Vec<u8>,
    output: Option<(Vec<u8>, usize)>,
    started: std::time::Instant,
}
impl Pending {
    fn new(stream: UnixStream) -> std::io::Result<Self> {
        stream.set_nonblocking(true)?;
        Ok(Self {
            stream,
            input: Vec::new(),
            output: None,
            started: std::time::Instant::now(),
        })
    }

    // At most one read and one write per peer per compositor tick.
    fn advance(&mut self, execute: impl FnOnce(&str, &UnixStream) -> Option<String>) -> bool {
        if self.started.elapsed() > std::time::Duration::from_secs(5) {
            return false;
        }
        if self.output.is_none() {
            let mut buf = [0; 4096];
            let n = match self.stream.read(&mut buf) {
                Ok(n) => n,
                Err(e) => return e.kind() == std::io::ErrorKind::WouldBlock,
            };
            let end = buf[..n].iter().position(|b| *b == b'\n');
            self.input.extend_from_slice(&buf[..end.unwrap_or(n)]);
            if self.input.len() > 65536 {
                return false;
            }
            if n > 0 && end.is_none() {
                return true;
            }
            let Ok(line) = std::str::from_utf8(&self.input) else {
                return false;
            };
            let Some(reply) = execute(line, &self.stream) else { return false };
            let mut bytes = reply.into_bytes();
            bytes.push(b'\n');
            self.output = Some((bytes, 0));
        }
        let Some((bytes, pos)) = &mut self.output else {
            return false;
        };
        match self.stream.write(&bytes[*pos..]) {
            Ok(0) => false,
            Ok(n) => {
                *pos += n;
                *pos < bytes.len()
            }
            Err(e) => e.kind() == std::io::ErrorKind::WouldBlock,
        }
    }
}

#[test]
fn fragmented_command_runs_once() {
    let (mut client, server) = UnixStream::pair().unwrap();
    let mut peer = Pending::new(server).unwrap();
    client.write_all(b"sta").unwrap();
    assert!(peer.advance(|_, _| panic!()));
    assert!(peer.advance(|_, _| panic!()));
    client.write_all(b"tus\n").unwrap();
    assert!(!peer.advance(|s, _| {
        assert_eq!(s, "status");
        Some("ok".into())
    }));
    let mut buf = [0; 3];
    client.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"ok\n");
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        if fs::symlink_metadata(&self.path).is_ok_and(|m| (m.dev(), m.ino()) == self.identity) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn relative_workspace(
    start: usize,
    step: isize,
    count: usize,
    eligible: impl Fn(usize) -> bool,
) -> usize {
    (1..count)
        .map(|d| (start as isize + step * d as isize).rem_euclid(count as isize) as usize)
        .find(|&i| eligible(i))
        .unwrap_or(start)
}

#[test]
fn workspace_wrap_and_skip_empty() {
    assert_eq!(relative_workspace(0, -1, 9, |_| true), 8);
    assert_eq!(relative_workspace(8, 1, 9, |i| i == 3), 3);
    assert_eq!(relative_workspace(4, -1, 9, |_| false), 4);
    for s in ["ws next", "ws prev-used", "move-ws prev", "move-tile up"] {
        assert!(parse_ipc_command(s).is_ok());
    }
    assert!(parse_ipc_command("move-tile bogus").is_err());
}

#[cfg(debug_assertions)]
static CLIENTS_REQUESTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(debug_assertions)]
static CONTROL_REQUESTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn execute_ipc_command(cmd: IpcCommand, state: &mut NeuzotCompState) -> String {
    #[cfg(debug_assertions)]
    if !matches!(
        cmd,
        IpcCommand::Status | IpcCommand::SessionStatus | IpcCommand::Monitors
            | IpcCommand::Clients | IpcCommand::Focused | IpcCommand::DialTarget(_)
            | IpcCommand::Cursor | IpcCommand::TextTarget(_)
    ) {
        CONTROL_REQUESTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    match cmd {
        IpcCommand::Status => format_status_json(state),
        IpcCommand::SessionStart => match state.start_session() {
            Ok(()) => state.session_status().to_string(),
            Err(err) => serde_json::json!({"ok": false, "error": err.to_string()}).to_string(),
        },
        IpcCommand::SessionStatus => state.session_status().to_string(),
        IpcCommand::Monitors => format_monitors_json(state),
        IpcCommand::Clients => {
            #[cfg(debug_assertions)]
            CLIENTS_REQUESTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            format_clients_json(state)
        }
        IpcCommand::DialTarget(at) => match state.dial_target(at) {
            Ok(Some(entry)) => client_json(state, state.active_ws, entry).to_string(),
            Ok(None) => "null".into(),
            Err(kind) => serde_json::json!(kind).to_string(),
        },
        IpcCommand::Browser(id, cmd) => state.browser_action(id, cmd).into(),
        IpcCommand::DialFocus(id) => state.dial_focus(id).into(),
        IpcCommand::Focused => format_focused_json(state),
        IpcCommand::TextTarget(selection) => text_target(state, selection),
        IpcCommand::Cursor => format_cursor_json(state),
        IpcCommand::ResizeFocused(axis, step) => {
            if state.resize_focused(axis, step) {
                "ok".into()
            } else {
                serde_json::json!({"ok": false, "error": "Focused window size unchanged"}).to_string()
            }
        }
        IpcCommand::MoveTile(dir) => {
            state.move_tile(dir);
            "ok".into()
        }
        IpcCommand::RelativeWorkspace {
            step,
            occupied,
            carry,
        } => {
            let target = relative_workspace(state.active_ws, step, state.workspaces.len(), |i| {
                !occupied || !state.workspaces[i].is_empty()
            });
            if !carry || state.focused_entry().is_some() {
                if carry {
                    state.move_focused_to_workspace(target);
                }
                state.switch_workspace(target);
            }
            "ok".into()
        }
        IpcCommand::SwitchWorkspace(ws) => {
            state.switch_workspace(ws);
            "ok".to_string()
        }
        IpcCommand::MapDrop(id, ws, anchor) => {
            if state.map_drop(id, ws, anchor) { "ok".into() } else { "error: stale map target".into() }
        }
        IpcCommand::MoveFocusedId(id, ws) => {
            // Validate and move in one event loop turn, even if focus changed since rendering.
            if state.focused_entry().map(|entry| entry.id) != Some(id) || ws == state.active_ws {
                return "error: focus or destination changed".into();
            }
            state.move_focused_to_workspace(ws);
            "ok".into()
        }
        IpcCommand::MoveToWorkspace(ws) => {
            state.move_focused_to_workspace(ws);
            "ok".to_string()
        }
        IpcCommand::SetLayout(mode) => {
            state.set_layout(mode);
            "ok".to_string()
        }
        IpcCommand::CycleLayout => {
            state.cycle_layout();
            "ok".to_string()
        }
        IpcCommand::FocusDelta(d) => {
            state.focus_delta(d);
            "ok".to_string()
        }
        IpcCommand::FocusDir(dir) => {
            state.focus_direction(dir);
            "ok".to_string()
        }
        IpcCommand::Overview => {
            state.overview = !state.locked && !state.overview && state.workspaces.iter().any(|ws| !ws.is_empty());
            if state.overview {
                state.end_interactive_grab();
            }
            "ok".into()
        }
        IpcCommand::FocusId(id) => {
            state.focus_by_id(id);
            "ok".to_string()
        }
        IpcCommand::ToggleFloating => {
            state.toggle_floating();
            "ok".to_string()
        }
        IpcCommand::ToggleMaximized => {
            state.toggle_maximized();
            "ok".into()
        }
        IpcCommand::ToggleFullscreen => {
            state.toggle_fullscreen();
            "ok".to_string()
        }
        IpcCommand::CloseFocused => {
            state.close_focused();
            "ok".to_string()
        }
        IpcCommand::SpawnTerminal => {
            state.spawn_terminal();
            "ok".to_string()
        }
        IpcCommand::Spawn(cmdline) => {
            state.spawn_command(&cmdline);
            "ok".to_string()
        }
        IpcCommand::Reload => {
            state.reload_settings();
            "ok".to_string()
        }
        IpcCommand::Quit => {
            state.should_exit = true;
            "ok".to_string()
        }
    }
}

pub fn format_status_json(state: &NeuzotCompState) -> String {
    let zone = state.non_exclusive_zone();
    let x11 = state.x11_display.map(|d| format!(":{d}"));
    let status = serde_json::json!({
        "ok": true,
        "socket": state.socket_name,
        "workspace": state.active_ws + 1,
        "layout": state.layout_mode.as_str(),
        "workarea": [zone.loc.x, zone.loc.y, zone.size.w, zone.size.h],
        "client_keyboard_focus": state.has_client_keyboard_focus(),
        "locked": state.locked,
        "lock_surface": state.lock_surface.is_some(),
        "windows": state.active_windows().len(),
        "focused_id": state.focused_entry().map(|e| e.id),
        "x11_display": x11,
        "xwayland_display": x11,
        "native_wallpaper": true,
        "native_drawer_focus": true,
        "pointer_capabilities": state.pointer_capabilities,
    });
    #[cfg(debug_assertions)]
    if std::env::var("NEUZOT_LAB").as_deref() == Ok("1") {
        let mut status = status;
        use std::sync::atomic::Ordering::Relaxed;
        status["lab_clients_requests"] = CLIENTS_REQUESTS.load(Relaxed).into();
        status["lab_control_requests"] = CONTROL_REQUESTS.load(Relaxed).into();
        status["lab_desktop_snapshots"] = state.desktop.snapshots.into();
        return status.to_string();
    }
    status.to_string()
}

fn format_output_json(
    out: &smithay::output::Output,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    active: bool,
) -> serde_json::Value {
    let current = out.current_mode();
    let preferred = out.preferred_mode();
    let mut modes = out.modes();
    if modes.is_empty() {
        if let Some(cur) = current {
            modes.push(cur);
        }
    }
    let modes_json: Vec<serde_json::Value> = modes
        .into_iter()
        .map(|m| {
            serde_json::json!({
                "width": m.size.w,
                "height": m.size.h,
                "refresh_mhz": m.refresh,
                "current": current == Some(m),
                "preferred": preferred == Some(m),
            })
        })
        .collect();
    serde_json::json!({
        "name": out.name(),
        "model": out.physical_properties().model,
        "enabled": true,
        "x": x,
        "y": y,
        "width": width,
        "height": height,
        "scale": out.current_scale().fractional_scale(),
        "active": active,
        "modes": modes_json,
    })
}

pub fn format_monitors_json(state: &NeuzotCompState) -> String {
    let mut monitors: Vec<serde_json::Value> = state
        .space
        .outputs()
        .map(|out| {
            let geo = state.space.output_geometry(out);
            let (x, y, width, height) = if let Some(g) = geo {
                (g.loc.x, g.loc.y, g.size.w, g.size.h)
            } else {
                (0, 0, state.output_size.w, state.output_size.h)
            };
            format_output_json(out, x, y, width, height, out == &state.output)
        })
        .collect();

    if monitors.is_empty() {
        monitors.push(format_output_json(
            &state.output,
            0,
            0,
            state.output_size.w,
            state.output_size.h,
            true,
        ));
    }

    serde_json::json!({ "monitors": monitors }).to_string()
}

fn open_window(
    state: &NeuzotCompState,
    ws_idx: usize,
    entry: &ManagedWindow,
) -> neuzot_proto::desktop::OpenWindow {
    let (app_id, title) = state.window_app_id_and_title(&entry.window);
    let geo = state
        .space
        .element_geometry(&entry.window)
        .filter(|r| r.size.w > 0 && r.size.h > 0)
        .unwrap_or(entry.last_geo);
    neuzot_proto::desktop::OpenWindow {
        id: entry.id,
        app_id,
        title,
        x: geo.loc.x,
        y: geo.loc.y,
        width: geo.size.w,
        height: geo.size.h,
        workspace: ws_idx + 1,
        is_focused: state.focused_entry().is_some_and(|w| w.id == entry.id),
        is_visible: ws_idx == state.active_ws,
    }
}

fn client_json(state: &NeuzotCompState, ws_idx: usize, entry: &ManagedWindow) -> serde_json::Value {
    let mut client = serde_json::json!(open_window(state, ws_idx, entry));
    client["monitor"] = state.output.name().into();
    client["is_minimized"] = false.into();
    client["is_floating"] = entry.floating.into();
    client["is_fullscreen"] = entry.fullscreen.into();
    client["is_maximized"] = entry.maximized.into();
    client
}

pub fn format_clients_json(state: &NeuzotCompState) -> String {
    let mut clients = Vec::new();
    for (ws_idx, ws) in state.workspaces.iter().enumerate() {
        for entry in ws {
            clients.push(client_json(state, ws_idx, entry));
        }
    }
    serde_json::json!({
        "clients": clients,
        "workspace": state.active_ws + 1,
        "layout": state.layout_mode.as_str(),
    }).to_string()
}

pub fn format_focused_json(state: &NeuzotCompState) -> String {
    match state.focused_entry() {
        Some(entry) => client_json(state, state.active_ws, entry).to_string(),
        None => "null".to_string(),
    }
}

fn text_target(state: &NeuzotCompState, selection: bool) -> String {
    use smithay::{reexports::wayland_server::Resource, wayland::seat::WaylandFocus};
    use serde_json::json;
    if state.locked { return json!({"error":"forbidden"}).to_string(); }
    let resolve = || {
        let (entry, target) = if selection {
            let serial = state.primary_activity.current()?;
            let owner = state.primary_activity.owner.as_ref()?;
            let mut entries = state.workspaces.iter().flatten().filter(|e| {
                e.window.wl_surface().and_then(|s| s.client()).is_some_and(|c| c.id() == *owner)
            });
            let entry = entries.next()?;
            if entries.next().is_some() { return None; }
            (entry, json!({"selection":{"owner":entry.id.to_string(), "serial":serial}}))
        } else {
            let pos = state.pointer_location;
            let (surface, origin) = state.surface_under(pos)?;
            let id = state.find_window_id_by_surface(&surface)?;
            let entry = state.active_windows().iter().find(|e| e.id == id)?;
            let output = state.space.output_under(pos).next()?;
            let scale = output.current_scale().fractional_scale();
            let local = pos - origin;
            (entry, json!({"pointer":{"global":{"x":pos.x,"y":pos.y},
                "local":{"x":local.x,"y":local.y},"scale":scale}}))
        };
        let (app_id, _) = state.window_app_id_and_title(&entry.window);
        let client = entry.window.wl_surface()?.client()?;
        let pid = client.get_credentials(&state.display_handle).ok()?.pid;
        Some(json!({"identity":{"window_id":entry.id.to_string(),"app_id":app_id,"pid":pid},
            "target":target,"sensitive":false}))
    };
    resolve().unwrap_or(serde_json::Value::Null).to_string()
}

pub fn format_cursor_json(state: &NeuzotCompState) -> String {
    serde_json::json!({
        "text_target_version": 1,
        "primary_revision": state.primary_activity.current().filter(|_| !state.locked),
        "x": state.pointer_location.x.round() as i32,
        "y": state.pointer_location.y.round() as i32,
    })
    .to_string()
}

/// Client helper used by `neuzot-comp ipc <command...>`.
pub fn send_ipc_command(args: &[String]) -> Result<String, Box<dyn std::error::Error>> {
    if args.is_empty() {
        return Err("missing ipc command (e.g. `neuzot-comp ipc status`)".into());
    }
    let path = default_ipc_socket_path();
    let mut stream = UnixStream::connect(&path)?;
    let timeout = Some(std::time::Duration::from_secs(4));
    stream.set_read_timeout(timeout)?;
    stream.set_write_timeout(timeout)?;
    writeln!(stream, "{}", args.join(" "))?;
    stream.flush()?;
    let mut reader = BufReader::new(stream);
    let mut resp = String::new();
    if reader.read_line(&mut resp)? == 0 {
        return Err("compositor closed IPC without a response".into());
    }
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(&resp) {
        if value["ok"] == false {
            return Err(value["error"]
                .as_str()
                .unwrap_or("IPC command failed")
                .to_owned()
                .into());
        }
    }
    Ok(resp.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_start_keeps_live_compositor_reachable() {
        let dir = std::env::temp_dir().join(format!("nz-ipc-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("session.sock");
        let live = IpcServer::bind(path.clone()).unwrap();
        assert!(IpcServer::bind(path.clone()).is_err());
        assert!(UnixStream::connect(&path).is_ok());
        fs::remove_file(&path).unwrap();
        let replacement = UnixListener::bind(&path).unwrap();
        drop(live);
        assert!(path.exists());
        drop(replacement);
        drop(IpcServer::bind(path.clone()).unwrap());
        assert!(!path.exists());
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn parses_valid_and_rejects_invalid_commands() {
        use neuzot_proto::browser::BrowserCommand;
        assert_eq!(
            parse_ipc_command("browser focused next-tab").unwrap(),
            IpcCommand::Browser(None, BrowserCommand::Next)
        );
        assert_eq!(
            parse_ipc_command("browser 42 open-tab").unwrap(),
            IpcCommand::Browser(Some(42), BrowserCommand::OpenTab)
        );
        assert!(parse_ipc_command("browser 42 paste").is_err());
        assert_eq!(parse_ipc_command("status").unwrap(), IpcCommand::Status);
        assert_eq!(parse_ipc_command("monitors").unwrap(), IpcCommand::Monitors);
        assert_eq!(parse_ipc_command("clients").unwrap(), IpcCommand::Clients);
        assert_eq!(
            parse_ipc_command("resize-focused width -40").unwrap(),
            IpcCommand::ResizeFocused(ResizeAxis::Width, -40)
        );
        for bad in ["width 0", "height 4097", "height -2147483648", "depth 10", "width"] {
            assert!(parse_ipc_command(&format!("resize-focused {bad}")).is_err());
        }
        assert_eq!(
            parse_ipc_command("dial-target 123").unwrap(),
            IpcCommand::DialTarget(123)
        );
        assert_eq!(
            parse_ipc_command("dial-focus 42").unwrap(),
            IpcCommand::DialFocus(42)
        );
        assert!(parse_ipc_command("dial-focus -1").is_err());
        assert_eq!(parse_ipc_command("move-id 42 9").unwrap(), IpcCommand::MoveFocusedId(42, 8));
        assert!(parse_ipc_command("move-id 42 0").is_err());
        assert!(parse_ipc_command("move-id abc 1").is_err());
        assert_eq!(parse_ipc_command("map-drop 12 3 42").unwrap(), IpcCommand::MapDrop(12, 2, Some(42)));
        assert!(parse_ipc_command("map-drop 12 0 end").is_err());
        assert_eq!(parse_ipc_command("focused").unwrap(), IpcCommand::Focused);
        assert_eq!(parse_ipc_command("cursor").unwrap(), IpcCommand::Cursor);
        assert_eq!(
            parse_ipc_command("ws 3").unwrap(),
            IpcCommand::SwitchWorkspace(2)
        );
        assert_eq!(
            parse_ipc_command("move-ws 9").unwrap(),
            IpcCommand::MoveToWorkspace(8)
        );
        assert_eq!(
            parse_ipc_command("layout scroller").unwrap(),
            IpcCommand::SetLayout(LayoutMode::Scroller)
        );
        assert_eq!(
            parse_ipc_command("layout next").unwrap(),
            IpcCommand::CycleLayout
        );
        assert_eq!(
            parse_ipc_command("focus next").unwrap(),
            IpcCommand::FocusDelta(1)
        );
        assert_eq!(
            parse_ipc_command("focus prev").unwrap(),
            IpcCommand::FocusDelta(-1)
        );
        assert_eq!(
            parse_ipc_command("focus-dir left").unwrap(),
            IpcCommand::FocusDir(FocusDirection::Left)
        );
        assert_eq!(
            parse_ipc_command("focus-dir down").unwrap(),
            IpcCommand::FocusDir(FocusDirection::Down)
        );
        assert_eq!(
            parse_ipc_command("focus-id 42").unwrap(),
            IpcCommand::FocusId(42)
        );
        assert_eq!(
            parse_ipc_command("toggle-floating").unwrap(),
            IpcCommand::ToggleFloating
        );
        assert_eq!(
            parse_ipc_command("toggle-fullscreen").unwrap(),
            IpcCommand::ToggleFullscreen
        );
        assert_eq!(
            parse_ipc_command("close").unwrap(),
            IpcCommand::CloseFocused
        );
        assert_eq!(
            parse_ipc_command("spawn-terminal").unwrap(),
            IpcCommand::SpawnTerminal
        );
        assert_eq!(
            parse_ipc_command("spawn neuzot-drawer toggle").unwrap(),
            IpcCommand::Spawn("neuzot-drawer toggle".to_string())
        );
        assert_eq!(parse_ipc_command("reload").unwrap(), IpcCommand::Reload);
        assert_eq!(parse_ipc_command("quit").unwrap(), IpcCommand::Quit);

        assert!(parse_ipc_command("").is_err());
        assert!(parse_ipc_command("ws 0").is_err());
        assert!(parse_ipc_command("ws 10").is_err());
        assert!(parse_ipc_command("focus-dir diagonal").is_err());
        assert!(parse_ipc_command("focus-id abc").is_err());
        assert!(parse_ipc_command("spawn").is_err());
        assert!(parse_ipc_command("spawn   ").is_err());
        assert!(parse_ipc_command("bogus").is_err());
    }
}
