use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
};

use tracing::warn;

use crate::{
    layout::{FocusDirection, LayoutMode},
    state::{ManagedWindow, NeuzotCompState},
};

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
    Monitors,
    Clients,
    Focused,
    Cursor,
    SwitchWorkspace(usize),
    MoveToWorkspace(usize),
    SetLayout(LayoutMode),
    CycleLayout,
    FocusDelta(isize),
    FocusDir(FocusDirection),
    FocusId(u64),
    ToggleFloating,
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
        ["monitors"] => Ok(IpcCommand::Monitors),
        ["clients"] => Ok(IpcCommand::Clients),
        ["focused"] => Ok(IpcCommand::Focused),
        ["cursor"] => Ok(IpcCommand::Cursor),
        ["ws", n] => parse_ws(n).map(IpcCommand::SwitchWorkspace),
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
        ["focus-id", id] => id
            .parse::<u64>()
            .map(IpcCommand::FocusId)
            .map_err(|_| format!("invalid window id: {id}")),
        ["toggle-floating"] => Ok(IpcCommand::ToggleFloating),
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
}

impl IpcServer {
    pub fn bind(path: PathBuf) -> std::io::Result<Self> {
        if path.exists() {
            let _ = fs::remove_file(&path);
        }
        let listener = UnixListener::bind(&path)?;
        listener.set_nonblocking(true)?;
        Ok(Self { path, listener })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Drains all pending non-blocking client connections and executes commands.
    pub fn poll(&self, state: &mut NeuzotCompState) {
        loop {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    self.handle_client(stream, state);
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(err) => {
                    warn!(%err, "IPC accept error");
                    break;
                }
            }
        }
    }

    fn handle_client(&self, mut stream: UnixStream, state: &mut NeuzotCompState) {
        let _ = stream.set_nonblocking(false);
        let Ok(reader_stream) = stream.try_clone() else {
            return;
        };
        let mut reader = BufReader::new(reader_stream);
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            return;
        }
        let response = match parse_ipc_command(&line) {
            Ok(cmd) => execute_ipc_command(cmd, state),
            Err(err) => serde_json::json!({ "ok": false, "error": err }).to_string(),
        };
        let _ = writeln!(stream, "{response}");
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub fn execute_ipc_command(cmd: IpcCommand, state: &mut NeuzotCompState) -> String {
    match cmd {
        IpcCommand::Status => format_status_json(state),
        IpcCommand::Monitors => format_monitors_json(state),
        IpcCommand::Clients => format_clients_json(state),
        IpcCommand::Focused => format_focused_json(state),
        IpcCommand::Cursor => format_cursor_json(state),
        IpcCommand::SwitchWorkspace(ws) => {
            state.switch_workspace(ws);
            "ok".to_string()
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
        IpcCommand::FocusId(id) => {
            state.focus_by_id(id);
            "ok".to_string()
        }
        IpcCommand::ToggleFloating => {
            state.toggle_floating();
            "ok".to_string()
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
    let x11 = state.x11_display.map(|d| format!(":{d}"));
    serde_json::json!({
        "ok": true,
        "socket": state.socket_name,
        "workspace": state.active_ws + 1,
        "layout": state.layout_mode.as_str(),
        "windows": state.active_windows().len(),
        "focused_id": state.focused_entry().map(|e| e.id),
        "x11_display": x11,
        "xwayland_display": x11,
    })
    .to_string()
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
            serde_json::json!({
                "name": out.name(),
                "x": x,
                "y": y,
                "width": width,
                "height": height,
                "scale": out.current_scale().fractional_scale(),
                "active": out == &state.output,
            })
        })
        .collect();

    if monitors.is_empty() {
        monitors.push(serde_json::json!({
            "name": state.output.name(),
            "x": 0,
            "y": 0,
            "width": state.output_size.w,
            "height": state.output_size.h,
            "scale": state.output.current_scale().fractional_scale(),
            "active": true,
        }));
    }

    serde_json::json!({ "monitors": monitors }).to_string()
}

fn client_json(state: &NeuzotCompState, ws_idx: usize, entry: &ManagedWindow) -> serde_json::Value {
    let (app_id, title) = state.window_app_id_and_title(&entry.window);
    let geo = state
        .space
        .element_geometry(&entry.window)
        .unwrap_or(entry.last_geo);
    serde_json::json!({
        "id": entry.id,
        "app_id": app_id,
        "title": title,
        "monitor": state.output.name(),
        "x": geo.loc.x,
        "y": geo.loc.y,
        "width": geo.size.w,
        "height": geo.size.h,
        "workspace": ws_idx + 1,
        "is_visible": ws_idx == state.active_ws,
        "is_minimized": false,
        "is_floating": entry.floating,
        "is_fullscreen": entry.fullscreen,
    })
}

pub fn format_clients_json(state: &NeuzotCompState) -> String {
    let mut clients = Vec::new();
    for (ws_idx, ws) in state.workspaces.iter().enumerate() {
        for entry in ws {
            clients.push(client_json(state, ws_idx, entry));
        }
    }
    serde_json::json!({ "clients": clients }).to_string()
}

pub fn format_focused_json(state: &NeuzotCompState) -> String {
    match state.focused_entry() {
        Some(entry) => client_json(state, state.active_ws, entry).to_string(),
        None => "null".to_string(),
    }
}

pub fn format_cursor_json(state: &NeuzotCompState) -> String {
    serde_json::json!({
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
    writeln!(stream, "{}", args.join(" "))?;
    stream.flush()?;
    let mut reader = BufReader::new(stream);
    let mut resp = String::new();
    reader.read_line(&mut resp)?;
    Ok(resp.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_and_rejects_invalid_commands() {
        assert_eq!(parse_ipc_command("status").unwrap(), IpcCommand::Status);
        assert_eq!(parse_ipc_command("monitors").unwrap(), IpcCommand::Monitors);
        assert_eq!(parse_ipc_command("clients").unwrap(), IpcCommand::Clients);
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
