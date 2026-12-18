//! End-to-end checks against independent clients and a real Store in one private bus.
mod appearance;
mod devices;
mod workspace;

use super::{Process, ipc, output, resize_host, wait};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{env, fs, path::Path, process::Command, thread, time::Duration};
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
};

pub(crate) const PASS: &str = "PASS desktop-state";
const DRAWER: &str = "/target/debug/neuzot-drawer";

fn counter(field: &str) -> Result<u64> {
    ipc(&["status"])?[field]
        .as_u64()
        .context("missing compositor IPC counter")
}

fn idle() -> Result<()> {
    let initial = counter("lab_desktop_snapshots")?;
    ensure!(initial > 0, "no initial compositor snapshot");
    let before = counter("lab_clients_requests")?;
    ensure!(ipc(&["clients"])?["clients"].is_array());
    let mut last = counter("lab_clients_requests")?;
    ensure!(last > before, "counter failed positive control");
    let mut samples = Vec::new();
    for _ in 0..5 {
        thread::sleep(Duration::from_secs(1));
        let total = counter("lab_clients_requests")?;
        samples.push(total - last);
        last = total;
    }
    println!("idle clients requests per 1s = {samples:?}");
    ensure!(samples == [0; 5], "periodic clients requests");
    ensure!(
        counter("lab_desktop_snapshots")? == initial,
        "idle compositor rescan"
    );
    println!("PASS initial snapshot received and no idle compositor rescans");
    Ok(())
}

fn drawer_ipc(path: &Path, command: &str) -> Result<String> {
    output(
        Command::new("timeout")
            .args(["4", DRAWER, "ipc"])
            .args(command.split_whitespace())
            .env("NEUZOT_DRAWER_SOCK", path),
    )
}

fn capture(socket: &str, name: &str) -> Result<()> {
    let file = Path::new(&env::var("NEUZOT_SMOKE_DIR")?).join(format!("{name}.png"));
    output(
        Command::new("timeout")
            .args(["5", "grim", "-s", "1"])
            .env("WAYLAND_DISPLAY", socket)
            .arg(&file),
    )?;
    println!("{}", marker(name, &super::frame::frame_hash(&file)?));
    Ok(())
}

fn marker(name: &str, hash: &str) -> String {
    format!("PASS desktop-state {name} pixels={hash}")
}

pub(crate) fn evidence(dir: &Path, log: &str) -> bool {
    let Ok(inner) = fs::read_to_string(dir.join("run.log")) else {
        return false;
    };
    [log, &inner].iter().all(|text| {
        text.lines()
            .filter(|l| l.starts_with("PASS one write for "))
            .count()
            == 8
            && [
                "idle clients requests per 1s = [0, 0, 0, 0, 0]",
                "PASS initial snapshot received and no idle compositor rescans",
                "PASS 7 offline controls, 0 window commands after reconnection",
                "PASS active workspace, layout, focus, move, rapid switches, inactive close",
                "PASS opened notification, later KeyHub and drawer share automatic mode and accent",
                "PASS CSS palette-only update and independent GTK mode change",
                "PASS visible drawer keeps confirmed appearance while Store is down",
                "PASS reconnect delivers both pending mode and accent",
                "PASS Store sampled color-scheme, 0 drawer color-scheme probes",
                "PASS two simultaneous Wayland desktops on one bus, foreign subscriber rejected",
                "PASS Store down, direct workspace changes and interprocess copy/paste",
                "PASS shortcuts, control center, external change, zero and no devices",
                "PASS recovery, zero replays and no duplicate OSD",
            ]
            .iter()
            .all(|expected| text.lines().any(|l| l == *expected))
    }) && [
        [("dark", "dark.png"), ("light", "light.png")],
        [
            ("auto-dark", "auto-dark.png"),
            ("auto-light", "auto-light.png"),
        ],
        [
            ("prompt-green", "prompt-green.png"),
            ("prompt-red", "prompt-red.png"),
        ],
        [("zero", "zero.png"), ("absent", "absent.png")],
    ]
    .into_iter()
    .all(|pair| super::frame::verify_pair(dir, log, PASS, pair, marker))
}

fn view(path: &Path) -> Result<Value> {
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    writeln!(stream, "lab desktop")?;
    let mut line = String::new();
    BufReader::new(stream).take(65536).read_line(&mut line)?;
    Ok(serde_json::from_str(&line)?)
}

fn expect_view(path: &Path, name: &str, check: impl Fn(&Value) -> bool) -> Result<()> {
    wait(name, || Ok(check(&view(path)?).then_some(())))
        .with_context(|| format!("last sanitized drawer view: {:?}", view(path).ok()))
}

fn launch_drawer(socket: &str, path: &Path, comp: &Path, bin: &str) -> Result<Process> {
    let mut drawer = Process(
        Command::new(DRAWER)
            .env_remove("DISPLAY")
            .env("NEUZOT_TEST_CHILD", "1")
            .env("NEUZOT_COMP_SOCK", comp)
            .env("NEUZOT_DRAWER_SOCK", path)
            .env("WAYLAND_DISPLAY", socket)
            .env("WGPU_BACKEND", "vulkan")
            .env("PATH", bin)
            .spawn()?,
    );
    wait("drawer open", || {
        ensure!(drawer.0.try_wait()?.is_none(), "drawer exited");
        if !path.exists() {
            return Ok(None);
        }
        Ok((drawer_ipc(path, "drawer state")? == "open").then_some(()))
    })?;
    Ok(drawer)
}

fn store(bin: &str) -> Result<Process> {
    let service = Process(
        Command::new("/target/debug/neuzot-store")
            .env("PATH", bin)
            .spawn()?,
    );
    for name in ["org.neuzot.Store", "org.neuzot.Clipboard"] {
        output(Command::new("gdbus").args(["wait", "--session", "--timeout", "5", name]))?;
    }
    Ok(service)
}

fn down() -> Result<()> {
    for name in ["org.neuzot.Store", "org.neuzot.Clipboard"] {
        let reply = output(Command::new("gdbus").args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.DBus",
            "--object-path",
            "/org/freedesktop/DBus",
            "--method",
            "org.freedesktop.DBus.NameHasOwner",
            name,
        ]))?;
        ensure!(reply == "(false,)", "{name} still present");
    }
    Ok(())
}

pub(super) fn run(socket: &str) -> Result<()> {
    resize_host(1280, 800)?;
    let runtime = env::var("XDG_RUNTIME_DIR")?;
    let runtime = Path::new(&runtime);
    let path = runtime.join("drawer.sock");
    let dir = Path::new(&env::var("HOME")?).join(".local/state/rice-shell");
    fs::create_dir_all(&dir)?;
    fs::write(
        dir.join("drawer.state"),
        "22.00 440 0 basic_dark none left\n",
    )?;
    let bin = devices::setup(runtime)?;
    appearance::trace_probes(runtime)?;
    let service = store(&bin)?;
    let mut drawer = launch_drawer(
        socket,
        &path,
        Path::new(&env::var("NEUZOT_COMP_SOCK")?),
        &bin,
    )?;
    thread::sleep(Duration::from_millis(1200));
    capture(socket, "drawer")?;
    idle()?;
    appearance::run(socket, &path, runtime)?;
    let mut hardware = devices::Hardware::listen(runtime)?;
    hardware.test(&path, socket)?;
    let (one, id) = workspace::changes(socket, &path)?;
    workspace::sessions(socket, &path, runtime, &bin, id)?;
    drop(service);
    down()?;
    hardware.offline(&path)?;
    let before = counter("lab_control_requests")?;
    workspace::offline(socket, id)?;
    let after = counter("lab_control_requests")?;
    ensure!(
        after - before == 7,
        "unexpected count of offline window controls"
    );
    appearance::offline(&path)?;
    down()?;
    let mut service = store(&bin)?;
    appearance::recovered(&path)?;
    workspace::recovered(&path, id, one)?;
    devices::levels(&path, 12, true, true, 77)?;
    hardware.quiet()?;
    appearance::verify_probes(runtime)?;
    ensure!(
        counter("lab_control_requests")? == after,
        "replayed window control"
    );
    println!("PASS 7 offline controls, 0 window commands after reconnection");
    ensure!(drawer.0.try_wait()?.is_none() && service.0.try_wait()?.is_none());
    println!("PASS recovery, zero replays and no duplicate OSD");
    Ok(())
}
