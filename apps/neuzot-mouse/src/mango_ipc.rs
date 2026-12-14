use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::Deserialize;

/// Returns the `neuzot-comp` Unix domain socket path.
///
/// Resolution order:
/// 1. `NEUZOT_COMP_SOCK` env var (if set and non-empty)
/// 2. `$XDG_RUNTIME_DIR/neuzot-comp.sock`
/// 3. `/tmp/neuzot-comp.sock`
pub fn neuzot_comp_socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("NEUZOT_COMP_SOCK")
        && !p.is_empty()
    {
        return PathBuf::from(p);
    }
    if let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR")
        && !runtime_dir.is_empty()
    {
        return PathBuf::from(runtime_dir).join("neuzot-comp.sock");
    }
    PathBuf::from("/tmp/neuzot-comp.sock")
}

/// Returns `true` when the `neuzot-comp` IPC socket is present.
pub fn is_neuzot_comp_available() -> bool {
    neuzot_comp_socket_path().exists()
}

/// Sends a single command to a `neuzot-comp` Unix socket at `sock_path` and returns the trimmed response.
pub fn send_comp_ipc_at(sock_path: &Path, cmd: &str) -> Option<String> {
    let mut stream = UnixStream::connect(sock_path).ok()?;
    let timeout = Some(Duration::from_millis(500));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);

    let line = format!("{cmd}\n");
    stream.write_all(line.as_bytes()).ok()?;
    let _ = stream.flush();

    let mut reader = BufReader::new(stream);
    let mut resp = String::new();
    reader.read_line(&mut resp).ok()?;
    Some(resp.trim().to_string())
}

/// Sends a single command to the active `neuzot-comp` Unix socket.
pub fn send_comp_ipc(cmd: &str) -> Option<String> {
    let sock = neuzot_comp_socket_path();
    send_comp_ipc_at(&sock, cmd)
}

/// Maps MangoWC `mmsg dispatch` commands (including those used by `neuzot-mouse`) to `neuzot-comp` IPC commands.
pub fn map_dispatch_to_comp(cmd: &str) -> Option<String> {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return None;
    }

    let (verb, arg) = match trimmed.split_once(',') {
        Some((v, a)) => (v.trim(), a.trim()),
        None => (trimmed, ""),
    };

    match verb {
        "togglemaximizescreen" | "togglefullscreen" | "toggle-fullscreen" => {
            Some("toggle-fullscreen".to_string())
        }
        "togglefloating" | "toggle-floating" => Some("toggle-floating".to_string()),
        "killclient" | "close" => Some("close".to_string()),
        "focusdir" => match arg.to_ascii_lowercase().as_str() {
            "left" | "right" | "up" | "down" => {
                Some(format!("focus-dir {}", arg.to_ascii_lowercase()))
            }
            _ => None,
        },
        "focusid" => {
            let id_str = arg.strip_prefix("client,").unwrap_or(arg).trim();
            id_str.parse::<u64>().ok().map(|id| format!("focus-id {id}"))
        }
        "switch_layout" => Some("layout next".to_string()),
        "setlayout" if !arg.is_empty() => Some(format!("layout {arg}")),
        "view" | "tag" => arg
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=9).contains(n))
            .map(|n| format!("ws {n}")),
        "movetotag" | "move-ws" => arg
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=9).contains(n))
            .map(|n| format!("move-ws {n}")),
        "focus" => match arg.to_ascii_lowercase().as_str() {
            "next" | "prev" => Some(format!("focus {}", arg.to_ascii_lowercase())),
            _ => None,
        },
        "reload_config" | "reload" => Some("reload".to_string()),
        "quit" => Some("quit".to_string()),
        "spawn" if !arg.is_empty() => Some(format!("spawn {arg}")),
        // `tagmon,next` has no multi-monitor move equivalent in neuzot-comp IPC yet
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorPos {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MonitorInfo {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientInfo {
    pub app_id: String,
    pub title: String,
}

#[derive(Debug, Deserialize)]
struct CursorPosJson {
    x: i32,
    y: i32,
}

#[derive(Debug, Deserialize)]
struct MonitorInfoJson {
    name: String,
    #[serde(default)]
    x: i32,
    #[serde(default)]
    y: i32,
    #[serde(default)]
    width: i32,
    #[serde(default)]
    height: i32,
    #[serde(default = "default_scale")]
    scale: f32,
}

fn default_scale() -> f32 {
    1.0
}

#[derive(Debug, Deserialize)]
struct ClientInfoJson {
    #[serde(default)]
    app_id: String,
    #[serde(default)]
    title: String,
}

pub fn parse_cursor_pos(raw: &str) -> Option<CursorPos> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(v) = serde_json::from_str::<CursorPosJson>(trimmed) {
        return Some(CursorPos { x: v.x, y: v.y });
    }
    // Fallback: "x y" or "x, y"
    let parts: Vec<&str> = trimmed
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() >= 2 {
        let x = parts[0].parse::<i32>().ok()?;
        let y = parts[1].parse::<i32>().ok()?;
        return Some(CursorPos { x, y });
    }
    None
}

#[derive(Debug, Deserialize)]
struct MonitorsWrapperJson {
    monitors: Vec<MonitorInfoJson>,
}

impl From<MonitorInfoJson> for MonitorInfo {
    fn from(m: MonitorInfoJson) -> Self {
        Self {
            name: m.name,
            x: m.x,
            y: m.y,
            width: m.width,
            height: m.height,
            scale: if m.scale > 0.0 { m.scale } else { 1.0 },
        }
    }
}

pub fn parse_monitors(raw: &str) -> Vec<MonitorInfo> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if let Ok(wrapper) = serde_json::from_str::<MonitorsWrapperJson>(trimmed) {
        return wrapper.monitors.into_iter().map(MonitorInfo::from).collect();
    }
    if let Ok(list) = serde_json::from_str::<Vec<MonitorInfoJson>>(trimmed) {
        return list.into_iter().map(MonitorInfo::from).collect();
    }
    // Some mmsg versions may emit one JSON object per line.
    let mut out = Vec::new();
    for line in trimmed.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Ok(m) = serde_json::from_str::<MonitorInfoJson>(line) {
            out.push(MonitorInfo::from(m));
        }
    }
    out
}

pub fn parse_focused_client(raw: &str) -> Option<ClientInfo> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(v) = serde_json::from_str::<ClientInfoJson>(trimmed) {
        return Some(ClientInfo {
            app_id: v.app_id,
            title: v.title,
        });
    }
    None
}

fn run_mmsg(args: &[&str]) -> Option<String> {
    let out = Command::new("mmsg").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn query_cursor_pos() -> Option<CursorPos> {
    if is_neuzot_comp_available() {
        let raw = send_comp_ipc("cursor")?;
        return parse_cursor_pos(&raw);
    }
    let raw = run_mmsg(&["get", "cursorpos"])?;
    parse_cursor_pos(&raw)
}

pub fn query_monitors() -> Vec<MonitorInfo> {
    if is_neuzot_comp_available() {
        let Some(raw) = send_comp_ipc("monitors") else {
            return Vec::new();
        };
        return parse_monitors(&raw);
    }
    let raw = match run_mmsg(&["get", "all-monitors"]) {
        Some(r) => r,
        None => return Vec::new(),
    };
    parse_monitors(&raw)
}

pub fn query_focused_client() -> Option<ClientInfo> {
    if is_neuzot_comp_available() {
        let raw = send_comp_ipc("focused")?;
        return parse_focused_client(&raw);
    }
    let raw = run_mmsg(&["get", "focusing-client"])?;
    parse_focused_client(&raw)
}

pub fn cursor_monitor_local() -> (i32, i32, String, f32) {
    let (cursor, monitors) = std::thread::scope(|scope| {
        let monitors = scope.spawn(query_monitors);
        let cursor = query_cursor_pos().unwrap_or(CursorPos { x: 0, y: 0 });
        (cursor, monitors.join().unwrap_or_default())
    });

    let pick = monitors
        .iter()
        .find(|m| {
            cursor.x >= m.x
                && cursor.y >= m.y
                && cursor.x < m.x + m.width
                && cursor.y < m.y + m.height
        })
        .cloned()
        .or_else(|| monitors.first().cloned());

    let (monitor_name, mx, my, mw, mh, scale) = if let Some(m) = pick {
        (m.name, m.x, m.y, m.width, m.height, m.scale)
    } else {
        ("unknown".to_string(), 0, 0, 3840, 2160, 1.0)
    };

    let mut local_x = cursor.x - mx - (crate::math::GUI_SIZE as i32 / 2);
    let mut local_y = cursor.y - my - (crate::math::GUI_SIZE as i32 / 2);

    let max_x = (mw - crate::math::GUI_SIZE as i32).max(0);
    let max_y = (mh - crate::math::GUI_SIZE as i32).max(0);
    local_x = local_x.clamp(0, max_x);
    local_y = local_y.clamp(0, max_y);

    (local_x, local_y, monitor_name, scale)
}

pub fn dispatch(cmd: &str) {
    if is_neuzot_comp_available() {
        if let Some(comp_cmd) = map_dispatch_to_comp(cmd) {
            let _ = send_comp_ipc(&comp_cmd);
        }
        return;
    }
    let _ = Command::new("mmsg").args(["dispatch", cmd]).status();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn parse_cursor_pos_json() {
        let p = parse_cursor_pos(r#"{"x": 1234, "y": 567}"#).unwrap();
        assert_eq!(p, CursorPos { x: 1234, y: 567 });
    }

    #[test]
    fn parse_cursor_pos_text() {
        let p = parse_cursor_pos("123 456").unwrap();
        assert_eq!(p, CursorPos { x: 123, y: 456 });
        let p2 = parse_cursor_pos("10,20").unwrap();
        assert_eq!(p2, CursorPos { x: 10, y: 20 });
    }

    #[test]
    fn parse_monitors_json_array() {
        let raw = r#"[{"name":"DP-1","x":0,"y":0,"width":2560,"height":1440,"scale":1.0},{"name":"HDMI-A-1","x":2560,"y":0,"width":1920,"height":1080,"scale":1.25}]"#;
        let mons = parse_monitors(raw);
        assert_eq!(mons.len(), 2);
        assert_eq!(mons[0].name, "DP-1");
        assert_eq!(mons[0].width, 2560);
        assert!((mons[1].scale - 1.25).abs() < 0.001);
    }

    #[test]
    fn parse_monitors_neuzot_comp_wrapper_object() {
        let raw = r#"{"monitors":[{"name":"DP-2","x":0,"y":0,"width":5120,"height":2160,"scale":1.0,"active":true}]}"#;
        let mons = parse_monitors(raw);
        assert_eq!(mons.len(), 1);
        assert_eq!(mons[0].name, "DP-2");
        assert_eq!(mons[0].width, 5120);
        assert_eq!(mons[0].height, 2160);
        assert!((mons[0].scale - 1.0).abs() < 0.001);
    }

    #[test]
    fn parse_focused_client_json() {
        let c = parse_focused_client(r#"{"app_id":"firefox","title":"Mozilla Firefox"}"#).unwrap();
        assert_eq!(c.app_id, "firefox");
        assert_eq!(c.title, "Mozilla Firefox");
        assert_eq!(parse_focused_client("null"), None);
    }

    #[test]
    fn maps_dispatch_commands_for_neuzot_comp() {
        assert_eq!(
            map_dispatch_to_comp("togglemaximizescreen").as_deref(),
            Some("toggle-fullscreen")
        );
        assert_eq!(
            map_dispatch_to_comp("togglefloating").as_deref(),
            Some("toggle-floating")
        );
        assert_eq!(map_dispatch_to_comp("killclient").as_deref(), Some("close"));
        assert_eq!(
            map_dispatch_to_comp("focusdir,left").as_deref(),
            Some("focus-dir left")
        );
        assert_eq!(
            map_dispatch_to_comp("switch_layout").as_deref(),
            Some("layout next")
        );
        assert_eq!(map_dispatch_to_comp("tag,2").as_deref(), Some("ws 2"));
        assert_eq!(map_dispatch_to_comp("tagmon,next"), None);
    }

    #[test]
    fn send_comp_ipc_at_roundtrip() {
        let sock_path = std::env::temp_dir().join(format!(
            "neuzot-mouse-comp-ipc-test-{}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&sock_path);
        let listener = UnixListener::bind(&sock_path).unwrap();

        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line.trim(), "cursor");
            stream.write_all(b"{\"x\":320,\"y\":240}\n").unwrap();
        });

        let raw = send_comp_ipc_at(&sock_path, "cursor").unwrap();
        assert_eq!(parse_cursor_pos(&raw), Some(CursorPos { x: 320, y: 240 }));

        server.join().unwrap();
        let _ = std::fs::remove_file(&sock_path);
    }
}
