//! Executed only by /opt/lab inside the private PID namespace and Xvfb.
use super::{Process, ipc, output, wait};
use anyhow::{Context, Result, ensure};
use std::{
    env, fs,
    io::{BufRead, BufReader, ErrorKind, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::Path,
    process::{Command, Stdio},
    sync::Barrier,
    thread,
    time::{Duration, Instant},
};

const DRAWER: &str = "/target/debug/neuzot-drawer";

fn cli(path: &Path, command: &str) -> Command {
    let mut cmd = Command::new("timeout");
    cmd.args(["6", DRAWER, "ipc"])
        .args(command.split_whitespace())
        .env("NEUZOT_DRAWER_SOCK", path);
    cmd
}

// A scripted peer checks the actual CLI's number of connections and wire data.
// On a lost action reply, even a second connection is a test failure.
fn probe(path: &Path, command: &str, replies: &[&str], expected: Option<&str>) -> Result<()> {
    let listener = UnixListener::bind(path)?;
    listener.set_nonblocking(true)?;
    let start = Instant::now();
    let mut client = Process(
        cli(path, command)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?,
    );
    for reply in replies {
        let mut conn = wait("probe connection", || match listener.accept() {
            Ok((conn, _)) => Ok(Some(conn)),
            Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e.into()),
        })?;
        conn.set_read_timeout(Some(Duration::from_secs(1)))?;
        let mut line = String::new();
        BufReader::new(&conn).read_line(&mut line)?;
        ensure!(
            line == format!("{command}\n"),
            "unexpected request {line:?}"
        );
        if *reply == "stall" {
            // Keep the stream open until the client enforces its read deadline.
            wait("stalled client timeout", || Ok(client.0.try_wait()?))?;
            ensure!((Duration::from_secs(2)..Duration::from_secs(5)).contains(&start.elapsed()));
        } else if !reply.is_empty() {
            thread::sleep(Duration::from_millis(150));
            writeln!(conn, "{reply}")?;
        }
    }
    let exit = wait("probe client exit", || Ok(client.0.try_wait()?))?;
    ensure!(
        exit.code() == Some(if expected.is_some() { 0 } else { 1 }),
        "{command}: {exit}"
    );
    ensure!(
        listener
            .accept()
            .is_err_and(|e| e.kind() == ErrorKind::WouldBlock),
        "duplicate {command}"
    );
    let mut line = String::new();
    BufReader::new(client.0.stdout.take().unwrap()).read_line(&mut line)?;
    ensure!(line.trim() == expected.unwrap_or_default());
    println!(
        "probe {command} replies={replies:?} elapsed_ms={}",
        start.elapsed().as_millis()
    );
    fs::remove_file(path)?;
    Ok(())
}

fn state(path: &Path) -> Result<String> {
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.write_all(b"drawer state\n")?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    ensure!(
        matches!(
            line.as_str(),
            "open\n" | "focused\n" | "closed\n" | "busy\n"
        ),
        "invalid state {line:?}"
    );
    line.pop();
    Ok(line)
}

fn expect(path: &Path, expected: &str) -> Result<()> {
    let start = Instant::now();
    loop {
        let current = state(path)?;
        if current == expected {
            return Ok(());
        }
        ensure!(
            start.elapsed() < Duration::from_secs(20),
            "wanted {expected}, saw {current}"
        );
        thread::sleep(Duration::from_millis(60));
    }
}

fn concurrent_reads(path: &Path) -> Result<()> {
    let start = Instant::now();
    let barrier = Barrier::new(8);
    thread::scope(|scope| {
        let workers = (0..8)
            .map(|_| {
                scope.spawn(|| -> Result<()> {
                    barrier.wait();
                    for _ in 0..10 {
                        ensure!(state(path)? == "focused", "unexpected concurrent reply");
                    }
                    Ok(())
                })
            })
            .collect::<Vec<_>>();
        for worker in workers {
            worker
                .join()
                .map_err(|_| anyhow::anyhow!("state reader panicked"))??;
        }
        Ok::<_, anyhow::Error>(())
    })?;
    println!(
        "concurrent clients=8 reads_per_client=10 elapsed_ms={}",
        start.elapsed().as_millis()
    );
    Ok(())
}

// Counts only names and liveness in this stage's private PID namespace.
fn watchers() -> Result<usize> {
    let mut count = 0;
    for process in fs::read_dir("/proc")? {
        let process = process?;
        if !process
            .file_name()
            .as_encoded_bytes()
            .iter()
            .all(u8::is_ascii_digit)
        {
            continue;
        }
        let status = match fs::read_to_string(process.path().join("status")) {
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            result => result?,
        };
        if status.lines().any(|line| line == "Name:\twl-paste")
            && !status.lines().any(|line| line.starts_with("State:\tZ"))
        {
            count += 1;
        }
    }
    Ok(count)
}

fn check_watchers(label: &str, before: usize, during: usize) -> Result<()> {
    ensure!(
        during == before + 1,
        "{label}: expected one active clipboard watcher"
    );
    let start = Instant::now();
    let mut after = watchers()?;
    while after > before && start.elapsed() < Duration::from_secs(3) {
        thread::sleep(Duration::from_millis(50));
        after = watchers()?;
    }
    println!("{label} wl-paste before={before} during={during} after={after}");
    ensure!(after == before, "wl-paste count did not return to baseline");
    Ok(())
}

#[derive(Debug)]
struct Usage {
    rss_kib: u64,
    fds: usize,
    threads: usize,
}

fn sample(pid: u32) -> Result<Usage> {
    // Let recently completed socket handlers and transient renders settle.
    thread::sleep(Duration::from_millis(200));
    let dir = Path::new("/proc").join(pid.to_string());
    let status = fs::read_to_string(dir.join("status"))?;
    let field = |key| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .and_then(|s| s.split_whitespace().next())
            .context("missing /proc field")
    };
    Ok(Usage {
        rss_kib: field("VmRSS:")?.parse()?,
        fds: fs::read_dir(dir.join("fd"))?.count(),
        threads: field("Threads:")?.parse()?,
    })
}

fn launch(socket: &str, path: &Path) -> Result<Process> {
    let bin = path.with_file_name("audio-probe");
    fs::create_dir_all(&bin)?;
    let wpctl = bin.join("wpctl");
    fs::write(
        &wpctl,
        r#"#!/bin/sh
set -eu
dir=$XDG_RUNTIME_DIR
case "$1" in
  set-mute)
    printf '%s\n' "$*" >> "$dir/audio-calls"
    while [ ! -e "$dir/audio-release" ]; do sleep 0.02; done
    touch "$dir/audio-complete"
    ;;
  get-volume) printf 'Volume: 0.55 [MUTED]\n' ;;
  *) exit 1 ;;
esac
"#,
    )?;
    fs::set_permissions(&wpctl, fs::Permissions::from_mode(0o700))?;
    let mut app = Process(
        Command::new(DRAWER)
            .env("PATH", format!("{}:{}", bin.display(), env::var("PATH")?))
            .env_remove("DISPLAY")
            .env("NEUZOT_TEST_CHILD", "1")
            .env("NEUZOT_DRAWER_SOCK", path)
            .env("WAYLAND_DISPLAY", socket)
            .env("WGPU_BACKEND", "vulkan")
            .spawn()?,
    );
    wait("drawer bind", || {
        ensure!(app.0.try_wait()?.is_none(), "drawer exited early");
        match UnixStream::connect(path) {
            Ok(_) => Ok(Some(())),
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {
                Ok(None)
            }
            Err(e) => Err(e.into()),
        }
    })?;
    expect(path, "open")?;
    Ok(app)
}

// The mock waits for this query. Calling wpctl on the Wayland thread would
// make the query wait for the audio timeout and the mock would be killed.
fn delayed_audio(path: &Path) -> Result<()> {
    let calls = path.with_file_name("audio-calls");
    let release = path.with_file_name("audio-release");
    let done = path.with_file_name("audio-complete");
    output(&mut cli(path, "volume mic-mute"))?;
    wait("slow microphone control", || {
        Ok(calls.is_file().then_some(()))
    })?;
    let start = Instant::now();
    ensure!(state(path)? == "focused", "audio changed keyboard focus");
    fs::write(release, "")?;
    wait("audio release before timeout", || {
        Ok(done.is_file().then_some(()))
    })?;
    ensure!(fs::read_to_string(calls)? == "set-mute @DEFAULT_AUDIO_SOURCE@ toggle\n");
    println!(
        "PASS drawer state during stalled audio, one microphone toggle, elapsed_ms={}",
        start.elapsed().as_millis()
    );
    Ok(())
}

fn exercise(socket: &str, path: &Path, width: u32, height: u32) -> Result<()> {
    // Xvfb has no window manager. Select the single visible winit host explicitly.
    let host = output(Command::new("xdotool").args(["search", "--onlyvisible", "--name", "."]))?;
    ensure!(host.lines().count() == 1, "ambiguous host window: {host}");
    output(Command::new("xdotool").args([
        "windowfocus",
        &host,
        "windowsize",
        &host,
        &width.to_string(),
        &height.to_string(),
    ]))?;
    wait("output resize", || {
        let monitors = ipc(&["monitors"])?;
        let screen = &monitors["monitors"][0];
        Ok((screen["width"] == width && screen["height"] == height).then_some(()))
    })?;
    let baseline = watchers()?;
    if width == 1280 {
        let mut victim = launch(socket, path)?;
        let during = wait("clipboard watcher start", || {
            let n = watchers()?;
            Ok((n > baseline).then_some(n))
        })?;
        victim.0.kill()?;
        victim.0.wait()?;
        ensure!(
            UnixStream::connect(path).is_err_and(|e| e.kind() == ErrorKind::ConnectionRefused),
            "expected stale drawer socket"
        );
        check_watchers("forced exit", baseline, during)?;
    }
    let mut app = launch(socket, path)?;
    let toggle = |target| -> Result<()> {
        output(&mut cli(path, "drawer smart-toggle"))?;
        expect(path, target)
    };
    toggle("focused")?;
    // Measure at the same post-transition state after both directions have rendered.
    toggle("open")?;
    toggle("focused")?;
    let before = sample(app.0.id())?;
    let mut latencies = Vec::new();
    for _ in 0..10 {
        toggle("open")?;
        toggle("focused")?;
        for _ in 0..10 {
            let start = Instant::now();
            ensure!(state(path)? == "focused", "unexpected focus change");
            latencies.push(start.elapsed().as_micros());
        }
    }
    latencies.sort_unstable();
    concurrent_reads(path)?;
    let after = sample(app.0.id())?;
    println!(
        "{width}x{height} pid={} toggles=20 reads=100 p50_us={} p95_us={} max_us={} before={before:?} after={after:?} rss_delta_kib={}",
        app.0.id(),
        latencies[49],
        latencies[94],
        latencies[99],
        after.rss_kib as i64 - before.rss_kib as i64
    );
    ensure!(
        after.fds <= before.fds + 2 && after.threads <= before.threads + 2,
        "persistent handler growth"
    );
    for cycle in 1..=12 {
        output(&mut cli(path, "drawer close"))?;
        expect(path, "closed")?;
        wait("released dock area", || {
            Ok((ipc(&["status"])?["workarea"][2] == width).then_some(()))
        })?;
        output(&mut cli(path, "drawer open"))?;
        expect(path, "focused")?;
        let reopened = sample(app.0.id())?;
        println!(
            "{width} cycle={cycle} reopened={reopened:?} rss_delta_kib={}",
            reopened.rss_kib as i64 - after.rss_kib as i64
        );
        ensure!(
            reopened.fds <= after.fds + 2 && reopened.threads <= after.threads + 2,
            "growth after reopen"
        );
    }
    output(
        Command::new("timeout")
            .args(["8", "grim"])
            .env("WAYLAND_DISPLAY", socket)
            .arg(Path::new(&env::var("NEUZOT_SMOKE_DIR")?).join(format!("drawer-{width}.png"))),
    )?;
    if width == 1280 {
        delayed_audio(path)?;
    }
    let during = watchers()?;
    output(&mut cli(path, "quit"))?;
    ensure!(wait("drawer exit", || Ok(app.0.try_wait()?))?.success());
    check_watchers("clean exit", baseline, during)?;
    ensure!(!path.try_exists()?, "drawer left a stale socket");
    ensure!(output(&mut cli(path, "drawer state"))? == "closed");
    Ok(())
}

pub(super) fn run(socket: &str) -> Result<()> {
    let path = Path::new(&env::var("XDG_RUNTIME_DIR")?).join("drawer-stress.sock");
    probe(&path, "drawer state", &["busy", "open"], Some("open"))?;
    probe(&path, "drawer state", &["busy", "busy"], Some("busy"))?;
    probe(&path, "drawer state", &["busy", ""], None)?;
    probe(&path, "drawer state", &["busy", "foc"], None)?;
    probe(&path, "drawer state", &["stall"], None)?;
    probe(&path, "smart-focus left", &[""], None)?;
    probe(&path, "smart-focus left", &["busy"], None)?;
    probe(&path, "smart-width-cycle", &["pass"], Some(""))?;
    probe(&path, "smart-width-cycle", &[""], None)?;
    for (width, height) in [(1280, 800), (5120, 2160)] {
        exercise(socket, &path, width, height)?;
    }
    // This runs only on the isolated compositor. Never authenticate or
    // simulate unlocking. The caller tears down the test display next.
    let mut idle = Process(
        Command::new("/target/debug/neuzot-lock")
            .env("WAYLAND_DISPLAY", socket)
            .args(["idle", "--lock-secs", "1"])
            .spawn()?,
    );
    wait("idle lock surface", || {
        ensure!(idle.0.try_wait()?.is_none(), "idle daemon exited");
        let status = ipc(&["status"])?;
        Ok((status["locked"] == true
            && status["lock_surface"] == true
            && status["client_keyboard_focus"] == false)
            .then_some(()))
    })?;
    thread::sleep(Duration::from_millis(400));
    output(
        Command::new("timeout")
            .args(["8", "grim"])
            .env("WAYLAND_DISPLAY", socket)
            .arg(Path::new(&env::var("NEUZOT_SMOKE_DIR")?).join("idle-lock.png")),
    )?;
    println!("PASS private idle lock and lock surface under Xvfb");
    Ok(())
}
