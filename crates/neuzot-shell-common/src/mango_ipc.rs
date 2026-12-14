use serde::Deserialize;
use serde_json::Value;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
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

/// Returns `true` when the `neuzot-comp` IPC socket is present on disk.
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

/// Queries `neuzot-comp` IPC and parses the response as JSON.
pub fn query_comp_json(cmd: &str) -> Option<Value> {
    let raw = send_comp_ipc(cmd)?;
    if raw.is_empty() {
        return None;
    }
    serde_json::from_str(&raw).ok()
}

/// Maps a MangoWC `mmsg dispatch <cmd>` verb to its `neuzot-comp` IPC command equivalent.
pub fn map_mango_dispatch_to_comp(dispatch_cmd: &str) -> Option<String> {
    let trimmed = dispatch_cmd.trim();
    if trimmed.is_empty() {
        return None;
    }

    let (verb, arg) = match trimmed.split_once(',') {
        Some((v, a)) => (v.trim(), a.trim()),
        None => (trimmed, ""),
    };

    match verb {
        "focusdir" => match arg.to_ascii_lowercase().as_str() {
            "left" | "right" | "up" | "down" => Some(format!("focus-dir {}", arg.to_ascii_lowercase())),
            _ => None,
        },
        "focusid" => {
            let id_str = arg.strip_prefix("client,").unwrap_or(arg).trim();
            id_str.parse::<u64>().ok().map(|id| format!("focus-id {id}"))
        }
        "killclient" | "close" => Some("close".to_string()),
        "togglefloating" | "toggle-floating" => Some("toggle-floating".to_string()),
        "togglefullscreen" | "togglemaximizescreen" | "toggle-fullscreen" => {
            Some("toggle-fullscreen".to_string())
        }
        "switch_layout" => Some("layout next".to_string()),
        "setlayout" => {
            if arg.is_empty() {
                None
            } else {
                Some(format!("layout {arg}"))
            }
        }
        "view" | "tag" => arg
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=9).contains(n))
            .map(|n| format!("ws {n}")),
        "move-ws" | "movetotag" => arg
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
        _ => None,
    }
}

/// Dispatches a WM command, routing to `neuzot-comp` when its socket is available and
/// falling back to `mmsg dispatch` otherwise.
pub fn dispatch(cmd: &str) {
    if is_neuzot_comp_available() {
        if let Some(comp_cmd) = map_mango_dispatch_to_comp(cmd) {
            let _ = send_comp_ipc(&comp_cmd);
        }
        return;
    }
    let _ = mmsg_command()
        .args(["dispatch", cmd])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Queries the current cursor position `(x, y, optional_monitor_name)` from `neuzot-comp`
/// (preferred) or `mmsg` (fallback).
pub fn query_cursor_pos() -> Option<(i32, i32, Option<String>)> {
    if is_neuzot_comp_available() {
        let v = query_comp_json("cursor")?;
        let cx = v.get("x")?.as_f64()?.round() as i32;
        let cy = v.get("y")?.as_f64()?.round() as i32;
        let mon = v
            .get("monitor")
            .and_then(|m| m.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        return Some((cx, cy, mon));
    }

    let out = mmsg_command().args(["get", "cursorpos"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    let cx = v.get("x")?.as_f64()?.round() as i32;
    let cy = v.get("y")?.as_f64()?.round() as i32;
    let mon = v
        .get("monitor")
        .and_then(|m| m.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some((cx, cy, mon))
}

/// Queries all monitors JSON (`{"monitors":[...]}`) from `neuzot-comp` (preferred) or `mmsg` (fallback).
pub fn query_monitors_json() -> Option<Value> {
    if is_neuzot_comp_available() {
        return query_comp_json("monitors");
    }
    let out = mmsg_command().args(["get", "all-monitors"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

/// Finds the monitor rectangle `(x, y, width, height)` for a cursor position or monitor name.
pub fn find_monitor_rect(
    cx: i32,
    cy: i32,
    mon_name: Option<&str>,
) -> Option<(i32, i32, i32, i32)> {
    let val = query_monitors_json()?;
    let mons = val.get("monitors")?.as_array()?;
    let target = mon_name
        .filter(|n| !n.is_empty())
        .and_then(|name| {
            mons.iter()
                .find(|m| m.get("name").and_then(|v| v.as_str()) == Some(name))
        })
        .or_else(|| {
            mons.iter().find(|m| {
                let x = m.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0).round() as i32;
                let y = m.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0).round() as i32;
                let w = m.get("width").and_then(|v| v.as_f64()).unwrap_or(0.0).round() as i32;
                let h = m.get("height").and_then(|v| v.as_f64()).unwrap_or(0.0).round() as i32;
                cx >= x && cy >= y && cx < x + w && cy < y + h
            })
        })
        .or_else(|| {
            mons.iter()
                .find(|m| m.get("active").and_then(|v| v.as_bool()) == Some(true))
        })
        .or_else(|| mons.first())?;

    Some((
        target.get("x")?.as_f64()?.round() as i32,
        target.get("y")?.as_f64()?.round() as i32,
        target.get("width")?.as_f64()?.round() as i32,
        target.get("height")?.as_f64()?.round() as i32,
    ))
}

/// Discovers the newest `mango-*.sock` in `runtime_dir` when `MANGO_INSTANCE_SIGNATURE`
/// is missing from a `systemd --user` service environment.
pub fn discover_mango_socket_in(runtime_dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(runtime_dir).ok()?;
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for ent in entries.flatten() {
        let name = ent.file_name();
        let s = name.to_string_lossy();
        if s.starts_with("mango-") && s.ends_with(".sock") {
            let mtime = ent
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            if best.as_ref().is_none_or(|(t, _)| mtime >= *t) {
                best = Some((mtime, ent.path()));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// Builds an `mmsg` command with automatic `MANGO_INSTANCE_SIGNATURE` fallback discovery.
pub fn mmsg_command() -> Command {
    let mut cmd = Command::new("mmsg");
    if std::env::var_os("MANGO_INSTANCE_SIGNATURE").is_none()
        && let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)
        && let Some(sock) = discover_mango_socket_in(&runtime_dir)
    {
        cmd.env("MANGO_INSTANCE_SIGNATURE", sock);
    }
    cmd
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[derive(Default)]
pub struct OpenWindow {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub is_focused: bool,
    pub id: u64,
    pub app_id: String,
    pub title: String,
    pub workspace: usize,
    pub is_visible: bool,
}

#[derive(Debug, Clone)]
pub struct MangoState {
    pub drag: Option<(u64, f32, f32)>,
    pub moving: Option<u64>,
    pub move_failed: bool,
    pub windows: Vec<OpenWindow>,
    pub active_tag: usize,
    pub tag_counts: [u32; 9],
    pub layout: String,
    pub focused_title: String,
}

impl Default for MangoState {
    fn default() -> Self {
        Self {
            drag: None,
            moving: None,
            move_failed: false,
            windows: Vec::new(),
            active_tag: 1,
            tag_counts: [0; 9],
            layout: "T".to_string(),
            focused_title: String::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum MangoEvent {
    WindowsChanged(Vec<OpenWindow>),
    TagsUpdated {
        active_tag: usize,
        tag_counts: [u32; 9],
        layout: String,
    },
    FocusUpdated {
        title: String,
    },
}

pub fn spawn_watchers(tx: Sender<MangoEvent>) {
    let tx_tags = tx.clone();
    thread::spawn(move || loop {
        watch_all_tags(&tx_tags);
        thread::sleep(Duration::from_secs(2));
    });

    thread::spawn(move || loop {
        watch_focus(&tx);
        thread::sleep(Duration::from_secs(2));
    });
}

fn watch_all_tags_comp(tx: &Sender<MangoEvent>) {
    let mut last_windows = None;
    let mut last_state: Option<(usize, [u32; 9], String)> = None;
    while is_neuzot_comp_available() {
        if let Some(status) = query_comp_json("status") {
            let active_tag = status
                .get("workspace")
                .and_then(|v| v.as_u64())
                .unwrap_or(1)
                .clamp(1, 9) as usize;
            let layout = status
                .get("layout")
                .and_then(|v| v.as_str())
                .unwrap_or("center_tile")
                .to_string();

            let mut counts = [0u32; 9];
            if let Some(clients_val) = query_comp_json("clients")
                && let Some(arr) = clients_val.get("clients").and_then(|v| v.as_array())
            {
                let mut windows: Vec<OpenWindow> = arr.iter()
                    .filter_map(|client| OpenWindow::deserialize(client).ok())
                    .collect();
                windows.sort_by_key(|w| (!w.is_visible, w.workspace));
                if last_windows.as_ref() != Some(&windows) {
                    last_windows = Some(windows.clone());
                    let _ = tx.send(MangoEvent::WindowsChanged(windows));
                }
                for c in arr {
                    if let Some(ws) = c.get("workspace").and_then(|v| v.as_u64())
                        && (1..=9).contains(&ws)
                    {
                        counts[(ws - 1) as usize] += 1;
                    }
                }
            }

            let cur = (active_tag, counts, layout.clone());
            if last_state.as_ref() != Some(&cur) {
                last_state = Some(cur);
                let _ = tx.send(MangoEvent::TagsUpdated {
                    active_tag,
                    tag_counts: counts,
                    layout,
                });
            }
        }
        thread::sleep(Duration::from_millis(250));
    }
}

fn watch_focus_comp(tx: &Sender<MangoEvent>) {
    let mut last_title: Option<String> = None;
    while is_neuzot_comp_available() {
        if let Some(val) = query_comp_json("focused") {
            let title = val
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if last_title.as_ref() != Some(&title) {
                last_title = Some(title.clone());
                let _ = tx.send(MangoEvent::FocusUpdated { title });
            }
        }
        thread::sleep(Duration::from_millis(250));
    }
}

fn watch_all_tags(tx: &Sender<MangoEvent>) {
    if is_neuzot_comp_available() {
        watch_all_tags_comp(tx);
        return;
    }

    let Ok(mut child) = mmsg_command()
        .args(["watch", "all-tags"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };

    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<Value>(trimmed)
                && let Some(tags) = val
                    .get("all_tags")
                    .and_then(|v| v.as_array())
                    .and_then(|arr| arr.first())
                    .and_then(|m| m.get("tags"))
                    .and_then(|t| t.as_array())
            {
                let mut active_tag = 1usize;
                let mut counts = [0u32; 9];
                let mut layout = String::from("T");

                for t in tags {
                    let idx = t.get("index").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
                    let cnt = t.get("client_count").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                    if (1..=9).contains(&idx) {
                        counts[idx - 1] = cnt;
                    }
                    if t.get("is_active").and_then(|v| v.as_bool()).unwrap_or(false) {
                        active_tag = idx.clamp(1, 9);
                        if let Some(l) = t.get("layout").and_then(|v| v.as_str()) {
                            layout = l.to_string();
                        }
                    }
                }

                let _ = tx.send(MangoEvent::TagsUpdated {
                    active_tag,
                    tag_counts: counts,
                    layout,
                });
            }
        }
    }

    let _ = child.wait();
}

fn watch_focus(tx: &Sender<MangoEvent>) {
    if is_neuzot_comp_available() {
        watch_focus_comp(tx);
        return;
    }

    let Ok(mut child) = mmsg_command()
        .args(["watch", "focusing-client"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };

    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                let title = val
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let _ = tx.send(MangoEvent::FocusUpdated { title });
            }
        }
    }

    let _ = child.wait();
}

pub fn switch_tag(tag_1_based: usize) {
    if is_neuzot_comp_available() {
        let _ = send_comp_ipc(&format!("ws {tag_1_based}"));
        return;
    }
    let arg = format!("view,{tag_1_based}");
    let _ = mmsg_command()
        .args(["dispatch", &arg])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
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

    let (mx, my, mw, mh) = find_monitor_rect(cx, cy, mon_name.as_deref())
        .unwrap_or((0i32, 0i32, 5120i32, 2160i32));

    let max_left = (mw - w as i32 - edge_margin).max(0);
    let max_top = (mh - h as i32 - edge_margin).max(0);
    let left = (cx - mx + offset).clamp(edge_margin, max_left);
    let top = (cy - my + offset).clamp(edge_margin, max_top);
    Some(CursorPlacement {
        margin_left: left,
        margin_top: top,
        global_left: mx + left,
        global_top: my + top,
    })
}

pub fn cycle_layout() {
    if is_neuzot_comp_available() {
        let _ = send_comp_ipc("layout next");
        return;
    }
    let _ = mmsg_command()
        .args(["dispatch", "switch_layout"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn discover_mango_socket_picks_mango_sock_ignoring_unrelated_files() {
        let dir = std::env::temp_dir().join(format!("neuzot-mango-sock-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("wayland-0"), b"").unwrap();
        std::fs::write(dir.join("mango-9999.sock"), b"").unwrap();

        let found = discover_mango_socket_in(&dir);
        assert_eq!(found, Some(dir.join("mango-9999.sock")));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn maps_mango_dispatch_verbs_to_neuzot_comp_commands() {
        assert_eq!(
            map_mango_dispatch_to_comp("focusdir,left").as_deref(),
            Some("focus-dir left")
        );
        assert_eq!(
            map_mango_dispatch_to_comp("focusdir,RIGHT").as_deref(),
            Some("focus-dir right")
        );
        assert_eq!(
            map_mango_dispatch_to_comp("focusid,client,42").as_deref(),
            Some("focus-id 42")
        );
        assert_eq!(
            map_mango_dispatch_to_comp("killclient").as_deref(),
            Some("close")
        );
        assert_eq!(
            map_mango_dispatch_to_comp("togglefloating").as_deref(),
            Some("toggle-floating")
        );
        assert_eq!(
            map_mango_dispatch_to_comp("togglefullscreen").as_deref(),
            Some("toggle-fullscreen")
        );
        assert_eq!(
            map_mango_dispatch_to_comp("togglemaximizescreen").as_deref(),
            Some("toggle-fullscreen")
        );
        assert_eq!(
            map_mango_dispatch_to_comp("switch_layout").as_deref(),
            Some("layout next")
        );
        assert_eq!(
            map_mango_dispatch_to_comp("setlayout,center_tile").as_deref(),
            Some("layout center_tile")
        );
        assert_eq!(
            map_mango_dispatch_to_comp("tag,3").as_deref(),
            Some("ws 3")
        );
        assert_eq!(
            map_mango_dispatch_to_comp("view,5").as_deref(),
            Some("ws 5")
        );
        assert_eq!(
            map_mango_dispatch_to_comp("movetotag,4").as_deref(),
            Some("move-ws 4")
        );
        assert_eq!(
            map_mango_dispatch_to_comp("reload_config").as_deref(),
            Some("reload")
        );
        assert_eq!(
            map_mango_dispatch_to_comp("quit").as_deref(),
            Some("quit")
        );
        assert_eq!(map_mango_dispatch_to_comp("unknown_verb"), None);
    }

    #[test]
    fn send_comp_ipc_roundtrips_over_unix_socket() {
        let sock_path = std::env::temp_dir().join(format!(
            "neuzot-comp-ipc-test-{}.sock",
            std::process::id()
        ));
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
