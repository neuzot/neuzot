use serde::Deserialize;
use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Returns the `neuzot-comp` Unix domain socket path.
///
/// Resolution order:
/// 1. `NEUZOT_COMP_SOCK` environment variable (if set and non-empty)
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

/// Sends a single command to a `neuzot-comp` Unix socket at `sock_path` and returns the trimmed response.
pub fn send_comp_ipc_at(sock_path: &Path, cmd: &str) -> Option<String> {
    let mut stream = UnixStream::connect(sock_path).ok()?;
    let timeout = Some(Duration::from_millis(500));
    stream.set_read_timeout(timeout).ok()?;
    stream.set_write_timeout(timeout).ok()?;

    let line = format!("{cmd}\n");
    stream.write_all(line.as_bytes()).ok()?;

    let mut reader = BufReader::new(stream);
    let mut resp = String::new();
    reader.read_line(&mut resp).ok()?;
    if !resp.ends_with('\n') || resp.trim().is_empty() {
        return None;
    }
    Some(resp.trim().to_owned())
}

/// Sends a single command to the active `neuzot-comp` Unix socket.
pub fn send_comp_ipc(cmd: &str) -> Option<String> {
    let sock = neuzot_comp_socket_path();
    send_comp_ipc_at(&sock, cmd)
}

/// Queries `neuzot-comp` IPC and parses the response as JSON.
pub fn query_comp_json(cmd: &str) -> Option<Value> {
    let raw = send_comp_ipc(cmd)?;
    serde_json::from_str(&raw).ok()
}

pub fn query_cursor_pos() -> Option<(i32, i32, Option<String>)> {
    let v = query_comp_json("cursor")?;
    let cx = v.get("x")?.as_f64()?.round() as i32;
    let cy = v.get("y")?.as_f64()?.round() as i32;
    let mon = v
        .get("monitor")
        .and_then(|m| m.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some((cx, cy, mon))
}

pub fn query_monitors_json() -> Option<Value> {
    query_comp_json("monitors")
}

#[derive(Deserialize)]
pub struct Monitor<'a> {
    pub name: &'a str,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    active: bool,
}

pub fn monitor_at<'a>(
    response: &'a Value,
    cx: i32,
    cy: i32,
    mon_name: Option<&str>,
) -> Option<Monitor<'a>> {
    response["monitors"]
        .as_array()?
        .iter()
        .filter_map(|m| Monitor::deserialize(m).ok())
        .filter(|m| m.width > 0 && m.height > 0)
        .min_by_key(|m| {
            let inside = (m.x..m.x.saturating_add(m.width)).contains(&cx)
                && (m.y..m.y.saturating_add(m.height)).contains(&cy);
            if !m.name.is_empty() && mon_name == Some(m.name) {
                0
            } else if inside {
                1
            } else if m.active {
                2
            } else {
                3
            }
        })
}

pub fn find_monitor_rect(cx: i32, cy: i32, mon_name: Option<&str>) -> Option<(i32, i32, i32, i32)> {
    let response = query_monitors_json()?;
    let target = monitor_at(&response, cx, cy, mon_name)?;
    Some((target.x, target.y, target.width, target.height))
}

pub use neuzot_proto::desktop::OpenWindow;

#[derive(Debug, Clone)]
pub struct CompState {
    pub drag: Option<(u64, f32, f32)>,
    pub moving: Option<u64>,
    pub move_failed: bool,
    pub windows: Vec<OpenWindow>,
    pub active_workspace: usize,
    pub layout: String,
}

impl Default for CompState {
    fn default() -> Self {
        Self {
            drag: None,
            moving: None,
            move_failed: false,
            windows: Vec::new(),
            active_workspace: 1,
            layout: "floating".to_string(),
        }
    }
}

pub fn switch_workspace(workspace: usize) {
    let _ = send_comp_ipc(&format!("ws {workspace}"));
}

pub fn cycle_workspace() {
    let _ = send_comp_ipc("ws next");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorPlacement {
    pub margin_left: i32,
    pub margin_top: i32,
    pub global_left: i32,
    pub global_top: i32,
}

/// Computes an overlay's monitor-relative margins and global coordinates near the cursor.
pub fn query_cursor_placement(
    w: u32,
    h: u32,
    offset: i32,
    edge_margin: i32,
) -> Option<CursorPlacement> {
    let (cx, cy, mon_name) = query_cursor_pos()?;

    let (mx, my, mw, mh) = find_monitor_rect(cx, cy, mon_name.as_deref())?;

    let max_left = (mw - w as i32 - edge_margin).max(0);
    let max_top = (mh - h as i32 - edge_margin).max(0);
    let left = (cx - mx + offset).clamp(edge_margin.min(max_left), max_left);
    let top = (cy - my + offset).clamp(edge_margin.min(max_top), max_top);
    Some(CursorPlacement {
        margin_left: left,
        margin_top: top,
        global_left: mx + left,
        global_top: my + top,
    })
}

pub fn cycle_layout() {
    let _ = send_comp_ipc("layout next");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;
    use std::thread;

    #[test]
    fn monitor_name_then_position_then_active_output() {
        let monitors = serde_json::json!({"monitors": [
            null,
            {"name": "left", "x": -800, "y": 0, "width": 800, "height": 600, "active": false, "scale": 1.5},
            {"name": "right", "x": 0, "y": 0, "width": 1000, "height": 600, "active": true}
        ]});
        assert_eq!(
            monitor_at(&monitors, 0, 5, Some("left")).unwrap().name,
            "left"
        );
        assert_eq!(monitor_at(&monitors, -1, 5, Some("gone")).unwrap().x, -800);
        assert_eq!(monitor_at(&monitors, 0, 5, None).unwrap().x, 0);
        assert_eq!(monitor_at(&monitors, -999, 5, None).unwrap().name, "right");
        assert!(monitor_at(&serde_json::json!({}), 0, 0, None).is_none());
    }

    #[test]
    fn missing_socket_or_lost_reply_does_not_replay_a_command() {
        let path =
            std::env::temp_dir().join(format!("neuzot-comp-no-reply-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        assert_eq!(send_comp_ipc_at(&path, "close"), None);
        let listener = UnixListener::bind(&path).unwrap();
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line, "close\n");
            reader.get_mut().write_all(b"ok").unwrap();
            listener
        });
        assert_eq!(send_comp_ipc_at(&path, "close"), None);
        let listener = server.join().unwrap();
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn send_comp_ipc_roundtrips_over_unix_socket() {
        let sock_path =
            std::env::temp_dir().join(format!("neuzot-comp-ipc-test-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&sock_path);
        let listener = UnixListener::bind(&sock_path).unwrap();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line.trim(), "status");
            stream
                .write_all(b"{\"workspace\":2,\"layout\":\"center_tile\",\"windows\":3,\"focused_id\":7,\"xwayland_display\":null}\n")
                .unwrap();
        });

        let resp = send_comp_ipc_at(&sock_path, "status").unwrap();
        let val: Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(val["workspace"], 2);
        assert_eq!(val["layout"], "center_tile");

        server.join().unwrap();
        let _ = std::fs::remove_file(&sock_path);
    }
}
