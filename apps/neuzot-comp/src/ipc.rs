use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::{Path, PathBuf},
};

use tracing::warn;

use crate::{layout::LayoutMode, state::NeuzotCompState};

pub fn default_ipc_socket_path() -> PathBuf {
    if let Ok(p) = std::env::var("NEUZOT_COMP_SOCK") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(runtime).join("neuzot-comp.sock")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcCommand {
    Status,
    SwitchWorkspace(usize),
    MoveToWorkspace(usize),
    SetLayout(LayoutMode),
    CycleLayout,
    FocusDelta(isize),
    CloseFocused,
    SpawnTerminal,
    Reload,
}

pub fn parse_ipc_command(line: &str) -> Result<IpcCommand, String> {
    let parts: Vec<&str> = line.split_whitespace().collect();
    match parts.as_slice() {
        ["status"] => Ok(IpcCommand::Status),
        ["ws", n] => parse_ws(n).map(IpcCommand::SwitchWorkspace),
        ["move-ws", n] => parse_ws(n).map(IpcCommand::MoveToWorkspace),
        ["layout", "next"] => Ok(IpcCommand::CycleLayout),
        ["layout", mode] => LayoutMode::from_arg(mode)
            .map(IpcCommand::SetLayout)
            .ok_or_else(|| format!("unknown layout: {mode}")),
        ["focus", "next"] => Ok(IpcCommand::FocusDelta(1)),
        ["focus", "prev"] => Ok(IpcCommand::FocusDelta(-1)),
        ["close"] => Ok(IpcCommand::CloseFocused),
        ["spawn-terminal"] => Ok(IpcCommand::SpawnTerminal),
        ["reload"] => Ok(IpcCommand::Reload),
        _ => Err(format!("unknown ipc command: {}", line.trim())),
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
            Ok(cmd) => {
                apply_ipc_command(cmd, state);
                format_status_json(state)
            }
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

fn apply_ipc_command(cmd: IpcCommand, state: &mut NeuzotCompState) {
    match cmd {
        IpcCommand::Status => {}
        IpcCommand::SwitchWorkspace(ws) => state.switch_workspace(ws),
        IpcCommand::MoveToWorkspace(ws) => state.move_focused_to_workspace(ws),
        IpcCommand::SetLayout(mode) => state.set_layout(mode),
        IpcCommand::CycleLayout => state.cycle_layout(),
        IpcCommand::FocusDelta(d) => state.focus_delta(d),
        IpcCommand::CloseFocused => state.close_focused(),
        IpcCommand::SpawnTerminal => state.spawn_terminal(),
        IpcCommand::Reload => state.reload_settings(),
    }
}

pub fn format_status_json(state: &NeuzotCompState) -> String {
    serde_json::json!({
        "ok": true,
        "socket": state.socket_name,
        "x11_display": state.x11_display.map(|d| format!(":{d}")),
        "workspace": state.active_ws + 1,
        "layout": state.layout_mode.as_str(),
        "windows": state.active_windows().len(),
        "total_windows": state.total_window_count(),
        "locked": state.locked,
        "decoration": state.settings.decoration_mode,
        "gap": state.settings.gap_inner,
        "blur": state.settings.blur_enabled,
    })
    .to_string()
}

/// Client helper used by `neuzot-comp ipc <command...>`.
pub fn send_ipc_command(args: &[String]) -> Result<String, Box<dyn std::error::Error>> {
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
        assert_eq!(parse_ipc_command("ws 3").unwrap(), IpcCommand::SwitchWorkspace(2));
        assert_eq!(parse_ipc_command("move-ws 9").unwrap(), IpcCommand::MoveToWorkspace(8));
        assert_eq!(
            parse_ipc_command("layout scroller").unwrap(),
            IpcCommand::SetLayout(LayoutMode::Scroller)
        );
        assert_eq!(parse_ipc_command("layout next").unwrap(), IpcCommand::CycleLayout);
        assert_eq!(parse_ipc_command("focus next").unwrap(), IpcCommand::FocusDelta(1));
        assert_eq!(parse_ipc_command("focus prev").unwrap(), IpcCommand::FocusDelta(-1));
        assert!(parse_ipc_command("ws 0").is_err());
        assert!(parse_ipc_command("ws 10").is_err());
        assert!(parse_ipc_command("bogus").is_err());
    }
}
