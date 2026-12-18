use super::{Process, capture, expect_view, ipc, launch_drawer, output, wait};
use crate::quick::{COMP, window};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    env, fs,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

fn scene(path: &Path, workspace: u64, windows: &[(u64, u64)], focus: u64) -> Result<()> {
    expect_view(path, "workspace, visibility and focus", |view| {
        view["workspace"] == workspace
            && view["windows"].as_array().is_some_and(|list| {
                list.len() == windows.len()
                    && windows.iter().all(|&(id, ws)| {
                        list.iter().any(|row| {
                            row[0] == id
                                && row[1] == ws
                                && row[2] == (ws == workspace)
                                && row[3] == (id == focus)
                                && row[6].as_i64().is_some_and(|n| n > 0)
                                && row[7].as_i64().is_some_and(|n| n > 0)
                        })
                    })
            })
    })
}

pub(super) fn changes(socket: &str, path: &Path) -> Result<(Process, u64)> {
    ipc(&["layout", "tile"])?;
    expect_view(path, "layout", |v| v["layout"] == "tile")?;
    let (one, a) = window("Lab A", socket, None)?;
    let (two, b) = window("Lab B", socket, None)?;
    scene(path, 1, &[(a, 1), (b, 1)], b)?;
    ipc(&["focus-id", &a.to_string()])?;
    scene(path, 1, &[(a, 1), (b, 1)], a)?;
    ipc(&["move-id", &a.to_string(), "2"])?;
    scene(path, 1, &[(a, 2), (b, 1)], b)?;
    for ws in ["2", "5", "1", "9", "2", "6", "1", "2"] {
        ipc(&["ws", ws])?;
    }
    scene(path, 2, &[(a, 2), (b, 1)], a)?;
    capture(socket, "windows")?;
    drop(two); // Destruction of a window on a non-visible workspace.
    scene(path, 2, &[(a, 2)], a)?;
    println!("PASS active workspace, layout, focus, move, rapid switches, inactive close");
    Ok((one, a))
}

pub(super) fn sessions(
    socket: &str,
    path: &Path,
    runtime: &Path,
    bin: &str,
    id: u64,
) -> Result<()> {
    // Guessing even the correct display name without a Wayland client must fail.
    let mut imposter = UnixStream::connect(env::var("NEUZOT_COMP_SOCK")?)?;
    imposter.set_read_timeout(Some(Duration::from_secs(2)))?;
    writeln!(imposter, "watch-desktop {socket}")?;
    let mut rejected = String::new();
    BufReader::new(imposter).read_line(&mut rejected)?;
    ensure!(
        !rejected.contains("clients") && !rejected.contains("Lab A"),
        "foreign desktop data"
    );

    let endpoint = runtime.join("second.sock");
    let mut other = Process(
        Command::new(COMP)
            .args(["--backend", "winit"])
            .env("NEUZOT_COMP_SOCK", &endpoint)
            .spawn()?,
    );
    wait("second compositor", || {
        ensure!(other.0.try_wait()?.is_none(), "second compositor exited");
        Ok(endpoint.exists().then_some(()))
    })?;
    let remote = |args: &[&str]| {
        output(
            Command::new("timeout")
                .args(["4", COMP, "ipc"])
                .args(args)
                .env("NEUZOT_COMP_SOCK", &endpoint),
        )
    };
    let status: Value = serde_json::from_str(&remote(&["status"])?)?;
    let display = status["socket"]
        .as_str()
        .context("missing second display")?;
    ensure!(display != socket);
    remote(&["ws", "8"])?;
    let other_path = runtime.join("other-drawer.sock");
    let _drawer = launch_drawer(display, &other_path, &endpoint, bin)?;
    let _window = Process(
        Command::new("zenity")
            .args(["--info", "--title", "Lab C", "--text", "Lab C"])
            .env("WAYLAND_DISPLAY", display)
            .env_remove("DISPLAY")
            .env("GDK_BACKEND", "wayland")
            .spawn()?,
    );
    let other_id = wait("second window", || {
        let list: Value = serde_json::from_str(&remote(&["clients"])?)?;
        Ok(list["clients"][0]["id"].as_u64())
    })?;
    scene(&other_path, 8, &[(other_id, 8)], other_id)?;
    scene(path, 2, &[(id, 2)], id)?;
    remote(&["ws", "7"])?;
    scene(&other_path, 7, &[(other_id, 8)], 0)?;
    scene(path, 2, &[(id, 2)], id)?;
    println!("PASS two simultaneous Wayland desktops on one bus, foreign subscriber rejected");
    Ok(())
}

pub(super) fn offline(socket: &str, id: u64) -> Result<()> {
    ipc(&["ws", "4"])?;
    ensure!(ipc(&["status"])?["workspace"] == 4);
    ipc(&["ws", "2"])?;
    ensure!(ipc(&["status"])?["focused_id"] == id);
    let (other, second) = window("Lab offline", socket, None)?;
    for target in [id, second, id] {
        ipc(&["focus-id", &target.to_string()])?;
        ensure!(ipc(&["status"])?["focused_id"] == target);
    }
    drop(other);
    let mut copy = Process(
        Command::new("wl-copy")
            .args(["--foreground", "--type", "text/plain"])
            .env("WAYLAND_DISPLAY", socket)
            .stdin(Stdio::piped())
            .spawn()?,
    );
    let sample = b"synthetic lab transfer";
    copy.0
        .stdin
        .take()
        .context("wl-copy stdin")?
        .write_all(sample)?;
    wait("cross-process paste without Store", || {
        let pasted = Command::new("timeout")
            .args(["2", "wl-paste", "--no-newline", "--type", "text/plain"])
            .env("WAYLAND_DISPLAY", socket)
            .output()?;
        Ok((pasted.status.success() && pasted.stdout == sample).then_some(()))
    })?;
    ipc(&["move-id", &id.to_string(), "5"])?;
    ipc(&["ws", "5"])?;
    fs::write(
        Path::new(&env::var("HOME")?).join(".config/gtk-3.0/settings.ini"),
        "[Settings]\ngtk-application-prefer-dark-theme=true\n",
    )?;
    println!("PASS Store down, direct workspace changes and interprocess copy/paste");
    Ok(())
}

pub(super) fn recovered(path: &Path, id: u64, one: Process) -> Result<()> {
    scene(path, 5, &[(id, 5)], id)?;
    expect_view(path, "recovered automatic theme", |v| {
        v["appearance"]["light"] == false
    })?;
    drop(one);
    scene(path, 5, &[], 0)
}
