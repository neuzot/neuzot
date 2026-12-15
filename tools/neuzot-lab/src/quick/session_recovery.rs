//! Exercise the real checkpoint, GIO desktop activation and new display sockets.
//! All files, clients and compositor processes belong to this private lab.
use super::frame::{frame_hash, verify_pair};
use super::{COMP, Process, ipc, wait, window};
use crate::output;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{env, fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

const CHECKPOINT: &str = "/home/agent/.local/state/neuzot/session/last.json";
const APPS: &str = "/home/agent/.local/share/applications";
pub(super) const PASS: &str = "PASS session recovery after logout and SIGKILL";

fn snapshot() -> Result<Value> {
    let raw = fs::read_to_string(CHECKPOINT)?;
    ensure!(!raw.contains("private-title") && !raw.contains("Exec="));
    ensure!(fs::metadata(CHECKPOINT)?.permissions().mode() & 0o777 == 0o600);
    Ok(serde_json::from_str(&raw)?)
}

fn start_again(server: &mut Process) -> Result<String> {
    *server = Process(Command::new(COMP).args(["--backend", "winit"]).spawn()?);
    let status = wait("replacement compositor and XWayland", || {
        ensure!(
            server.0.try_wait()?.is_none(),
            "replacement compositor exited"
        );
        Ok(ipc(&["status"])
            .ok()
            .filter(|s| s["x11_display"].is_string()))
    })?;
    ensure!(ipc(&["session-status"])?["enabled"] == false);
    ensure!(ipc(&["clients"])?["clients"] == serde_json::json!([]));
    Ok(status["socket"]
        .as_str()
        .context("missing display")?
        .to_owned())
}

fn logout(server: &mut Process) -> Result<()> {
    ipc(&["quit"])?;
    ensure!(wait("clean logout", || Ok(server.0.try_wait()?))?.success());
    Ok(())
}

fn fixture(id: &str, body: &str) -> Result<()> {
    ensure!(!id.is_empty() && !id.contains('/'));
    let path = Path::new(APPS).join(format!("{id}.desktop"));
    let script = path.with_extension("sh");
    fs::write(
        &script,
        format!("#!/bin/bash\nset -eu\necho launch >> /tmp/activations\n{body}\n"),
    )?;
    fs::write(
        path,
        format!(
            "[Desktop Entry]\nType=Application\nName=Lab\nExec=/bin/bash \"{}\"\n",
            script.display()
        ),
    )?;
    Ok(())
}

fn relaunch(ws: u64, expected: usize) -> Result<Value> {
    ensure!(ipc(&["session-start"])?["requested"] == 2);
    ensure!(ipc(&["session-start"])?["requested"] == 2);
    wait("both restored toplevels", || {
        let s = ipc(&["session-status"])?;
        Ok((s["placed"] == 2 && s["pending"] == 0).then_some(()))
    })?;
    let clients = ipc(&["clients"])?;
    println!("Restored {clients}");
    ensure!(clients["workspace"] == ws && clients["layout"] == "tile");
    let list = clients["clients"].as_array().context("no clients")?;
    ensure!(list.len() == 2);
    ensure!(
        list.iter()
            .all(|c| c["width"].as_i64().is_some_and(|w| w > 0)
                && c["height"].as_i64().is_some_and(|h| h > 0))
    );
    ensure!(list[0]["workspace"] == 3 && list[0]["is_floating"] == true);
    ensure!(list[1]["workspace"] == 7 && list[1]["is_floating"] == false);
    ensure!(list[0]["is_focused"] == (ws == 3) && list[1]["is_focused"] == (ws == 7));
    ensure!(fs::read_to_string("/tmp/activations")?.lines().count() == expected);
    Ok(clients)
}

fn marker(name: &str, hash: &str) -> String {
    format!("PASS session-recovery {name} pixels={hash}")
}

pub(crate) fn evidence(dir: &Path, log: &str) -> bool {
    verify_pair(
        dir,
        log,
        PASS,
        [("logout", "logout.png"), ("crash", "crash.png")],
        marker,
    )
}

fn capture(display: &str, phase: &str) -> Result<()> {
    let path = Path::new(&env::var("NEUZOT_SMOKE_DIR")?).join(format!("{phase}.png"));
    output(
        Command::new("timeout")
            .args(["5", "grim"])
            .arg(&path)
            .env("WAYLAND_DISPLAY", display),
    )?;
    println!("{}", marker(phase, &frame_hash(&path)?));
    Ok(())
}

fn late_class(server: &mut Process, saved: &Value) -> Result<()> {
    let mut late = saved.clone();
    late["workspaces"][2]["windows"] = serde_json::json!([]);
    late["workspaces"][6]["windows"][0]["app_id"] = "org.example.Late".into();
    fs::write(CHECKPOINT, serde_json::to_vec(&late)?)?;
    let display = start_again(server)?;
    ensure!(ipc(&["session-start"])?["pending"] == 1);
    let status = ipc(&["status"])?;
    let x11 = status["x11_display"].as_str().context("missing XWayland")?;
    let (client, id) = window("private-title-late", &display, Some(x11))?;
    ensure!(ipc(&["focused"])?["id"] == id);
    ensure!(ipc(&["session-status"])?["placed"] == 0);
    output(Command::new("xdotool").env("DISPLAY", x11).args([
        "search",
        "--name",
        "^private-title-late$",
        "set_window",
        "--class",
        "org.example.Late",
        "%1",
    ]))?;
    wait("late WM_CLASS", || {
        let clients = ipc(&["clients"])?;
        let first = &clients["clients"][0];
        Ok((clients["workspace"] == 3
            && first["id"] == id
            && first["workspace"] == 7
            && first["is_maximized"] == true)
            .then_some(()))
    })?;
    ensure!(ipc(&["session-status"])?["placed"] == 1);
    logout(server)?;
    drop(client);
    ensure!(snapshot()? == late);
    fs::write(CHECKPOINT, serde_json::to_vec(saved)?)?;
    Ok(())
}

pub(super) fn run(server: &mut Process, socket: &str) -> Result<()> {
    ensure!(!Path::new(CHECKPOINT).exists());
    ensure!(ipc(&["session-start"])?["requested"] == 0);
    ipc(&["layout", "tile"])?;
    ipc(&["ws", "3"])?;
    let (native, _) = window("private-title-native", socket, None)?;
    ipc(&["toggle-floating"])?;
    ipc(&["resize-focused", "width", "-80"])?;
    ipc(&["ws", "7"])?;
    let x11 = wait("XWayland", || {
        Ok(ipc(&["status"])?["x11_display"].as_str().map(str::to_owned))
    })?;
    let (legacy, _) = window("private-title-legacy", socket, Some(&x11))?;
    ipc(&["toggle-maximized"])?;
    ipc(&["ws", "3"])?;
    println!("Original {}", ipc(&["clients"])?);
    logout(server)?;
    drop((native, legacy));
    let saved = snapshot()?;
    println!("Logout {saved}");
    ensure!(saved["active_workspace"] == 3);
    let first = &saved["workspaces"][2]["windows"][0];
    let second = &saved["workspaces"][6]["windows"][0];
    let wayland_id = first["app_id"].as_str().context("missing native ID")?;
    let x11_id = second["app_id"].as_str().context("missing X11 ID")?;
    ensure!(first["floating_geo"][2] == 688 && second["maximized"] == true);

    // No installed launcher yet. A second immediate logout must retain the
    // two unclaimed placements, even though the desktop is still empty.
    start_again(server)?;
    ensure!(ipc(&["session-start"])?["pending"] == 2);
    logout(server)?;
    ensure!(snapshot()? == saved);
    late_class(server, &saved)?;

    // A window can arrive while the session launcher is waiting for X11.
    let early_display = start_again(server)?;
    let (early, id) = window("private-title-early", &early_display, None)?;
    let status = ipc(&["session-start"])?;
    ensure!(status["placed"] == 1 && status["pending"] == 1);
    let early_client = ipc(&["focused"])?;
    ensure!(early_client["id"] == id && early_client["workspace"] == 3);
    ensure!(early_client["is_floating"] == true);
    logout(server)?;
    drop(early);
    ensure!(snapshot()? == saved);

    fs::create_dir_all(APPS)?;
    let wayland = "env GDK_BACKEND=wayland zenity --info --title=restored-native --text=Native";
    let legacy = "env GDK_BACKEND=x11 zenity --info --title=restored-legacy --text=Legacy";
    let launches = if wayland_id == x11_id {
        fixture(
            wayland_id,
            &format!(
                "{wayland} &\nfor n in {{1..90}}; do\n  {COMP} ipc clients | grep -q restored-native && exec {legacy}\n  sleep 0.05\ndone\nexit 1"
            ),
        )?;
        1
    } else {
        fixture(wayland_id, &format!("sleep 0.4\nexec {wayland}"))?;
        fixture(x11_id, &format!("exec {legacy}"))?;
        2
    };
    let display = start_again(server)?;
    let restored = relaunch(3, launches)?;
    ensure!(restored["clients"][1]["is_maximized"] == true);
    capture(&display, "logout")?;
    ipc(&["ws", "7"])?;
    ipc(&["toggle-fullscreen"])?;
    wait("live checkpoint before abrupt exit", || {
        let live = snapshot()?;
        ensure!(live["workspaces"][2]["windows"][0]["floating_geo"] == first["floating_geo"]);
        Ok((live["active_workspace"] == 7
            && live["workspaces"][6]["windows"][0]["fullscreen"] == true)
            .then_some(()))
    })?;
    server.0.kill()?;
    ensure!(!server.0.wait()?.success());
    let display = start_again(server)?;
    let recovered = relaunch(7, launches * 2)?;
    ensure!(recovered["clients"][1]["is_fullscreen"] == true);
    capture(&display, "crash")?;
    for ws in ["7", "3"] {
        ipc(&["ws", ws])?;
        ipc(&["close"])?;
        wait("explicitly closed window", || {
            Ok(ipc(&["focused"])?.is_null().then_some(()))
        })?;
    }
    logout(server)?;
    start_again(server)?;
    ensure!(ipc(&["session-start"])?["requested"] == 0);
    Ok(())
}

#[test]
fn recovery_requires_both_logout_and_crash_evidence() -> Result<()> {
    use super::frame::screenshot;
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("neuzot-gui-1");
    fs::create_dir(&dir)?;
    fs::write(dir.join("exit-code"), "0")?;
    let logout = dir.join("logout.png");
    let crash = dir.join("crash.png");
    let first = screenshot(&logout, 80)?;
    let second = screenshot(&crash, 120)?;
    let log = format!(
        "{}\n{}\n{PASS}\n",
        marker("logout", &first),
        marker("crash", &second)
    );
    let accepts = || crate::evidence("session-recovery", tmp.path(), &log);
    assert!(!accepts());
    fs::write(dir.join("run.log"), &log)?;
    assert!(accepts());
    fs::copy(&logout, &crash)?;
    assert!(!accepts());
    fs::write(&crash, b"\x89PNG\r\n\x1a\n")?;
    assert!(!accepts());
    fs::remove_file(crash)?;
    assert!(!accepts());
    Ok(())
}
