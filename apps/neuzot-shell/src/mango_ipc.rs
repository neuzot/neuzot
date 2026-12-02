use serde_json::Value;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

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

#[derive(Debug, Clone)]
pub struct MangoState {
    pub active_tag: usize,
    pub tag_counts: [u32; 9],
    pub layout: String,
    pub focused_title: String,
}

impl Default for MangoState {
    fn default() -> Self {
        Self {
            active_tag: 1,
            tag_counts: [0; 9],
            layout: "T".to_string(),
            focused_title: String::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum MangoEvent {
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

fn watch_all_tags(tx: &Sender<MangoEvent>) {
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
    let out = mmsg_command().args(["get", "cursorpos"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    let cx = v.get("x")?.as_f64()?.round() as i32;
    let cy = v.get("y")?.as_f64()?.round() as i32;
    let mon_name = v.get("monitor").and_then(|m| m.as_str()).unwrap_or("");

    let (mut mx, mut my, mut mw, mut mh) = (0i32, 0i32, 5120i32, 2160i32);
    if !mon_name.is_empty()
        && let Ok(mout) = mmsg_command()
            .args(["get", "monitor", mon_name])
            .output()
        && mout.status.success()
        && let Ok(mv) = serde_json::from_slice::<Value>(&mout.stdout)
    {
        mx = mv.get("x").and_then(|x| x.as_f64()).unwrap_or(0.0).round() as i32;
        my = mv.get("y").and_then(|y| y.as_f64()).unwrap_or(0.0).round() as i32;
        mw = mv.get("width").and_then(|x| x.as_f64()).unwrap_or(5120.0).round() as i32;
        mh = mv.get("height").and_then(|y| y.as_f64()).unwrap_or(2160.0).round() as i32;
    }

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
    let _ = mmsg_command()
        .args(["dispatch", "switch_layout"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
