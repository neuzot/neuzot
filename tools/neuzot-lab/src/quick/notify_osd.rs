use super::frame::{HEIGHT, WIDTH, frame_hash, verify_pair};
use super::{Process, ipc, mapped_window, output, resize_host, wait};
use anyhow::{Result, ensure};
use std::{
    env, fs, os::unix::net::UnixDatagram, path::Path, process::Command, thread, time::Duration,
};

const NOTIFY: &str = "/target/debug/neuzot-notify";
const BUS: &str = "org.freedesktop.Notifications";
pub(super) const PASS: &str = "PASS notify-osd replacement, focus, history, OSD and recovery";

fn marker(name: &str, hash: &str) -> String {
    format!("PASS notify-osd {name} pixels={hash}")
}

pub(crate) fn evidence(dir: &Path, log: &str) -> bool {
    verify_pair(
        dir,
        log,
        PASS,
        [("idle", "idle.png"), ("banner", "banner.png")],
        marker,
    )
}

fn cli(args: &[&str]) -> Result<String> {
    output(Command::new("timeout").args(["4", NOTIFY]).args(args))
}

fn start(socket: &str, endpoint: &Path) -> Result<Process> {
    let mut child = Process(
        Command::new(NOTIFY)
            .env("WAYLAND_DISPLAY", socket)
            .spawn()?,
    );
    output(Command::new("gdbus").args(["wait", "--session", "--timeout", "5", BUS]))?;
    wait("notification socket", || {
        ensure!(child.0.try_wait()?.is_none(), "notification daemon exited");
        Ok(UnixDatagram::unbound()?.connect(endpoint).ok())
    })?;
    Ok(child)
}

fn post(id: &str, title: &str, ms: &str) -> Result<String> {
    output(Command::new("timeout").args(["4", "notify-send", "-p", "-r", id, "-t", ms, title]))
}

fn capture(socket: &str, name: &str) -> Result<()> {
    let file = Path::new(&env::var("NEUZOT_SMOKE_DIR")?).join(format!("{name}.png"));
    output(
        Command::new("timeout")
            .args(["5", "grim"])
            .env("WAYLAND_DISPLAY", socket)
            .arg(&file),
    )?;
    println!("{}", marker(name, &frame_hash(&file)?));
    Ok(())
}

fn top(socket: &str) -> Result<Vec<u8>> {
    let frame = Command::new("timeout")
        .args(["4", "grim", "-t", "ppm", "-g", "450,0 380x96", "-"])
        .env("WAYLAND_DISPLAY", socket)
        .output()?;
    ensure!(
        frame.status.success() && frame.stdout.len() >= 380 * 96 * 3,
        "invalid OSD crop"
    );
    Ok(frame.stdout)
}

fn different(a: &[u8], b: &[u8]) -> bool {
    a.iter()
        .zip(b)
        .filter(|(x, y)| x.abs_diff(**y) > 30)
        .count()
        > 180
}

fn input_modes(socket: &str, endpoint: &Path) -> Result<()> {
    let events = UnixDatagram::bind(endpoint)?;
    events.set_read_timeout(Some(Duration::from_secs(1)))?;
    super::native_ime::run(socket)?;
    let mut data = [0; 32];
    for expected in [b"korean".as_slice(), b"english"] {
        let n = events.recv(&mut data)?;
        ensure!(&data[..n] == expected, "wrong input mode notification");
    }
    events.set_nonblocking(true)?;
    ensure!(
        events
            .recv(&mut data)
            .is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock),
        "duplicate input mode notification"
    );
    fs::remove_file(endpoint)?;
    println!("PASS notify-osd real Fcitx Korean and English");
    Ok(())
}

pub(super) fn run(socket: &str) -> Result<()> {
    let host = resize_host(WIDTH, HEIGHT)?;
    let endpoint = Path::new(&env::var("XDG_RUNTIME_DIR")?).join("neuzot-notify.sock");
    input_modes(socket, &endpoint)?;
    let title = "OSD focus reference";
    let mut peer = Command::new("python3");
    peer.env_remove("DISPLAY")
        .env("WAYLAND_DISPLAY", socket)
        .env("GDK_BACKEND", "wayland")
        .args([
            "-c",
            r#"
import gi, sys
gi.require_version("Gtk", "3.0")
from gi.repository import Gtk
w = Gtk.Window(title=sys.argv[1])
w.add(Gtk.Label(label=sys.argv[1]))
w.set_default_size(700, 480)
w.show_all()
Gtk.main()
"#,
            title,
        ]);
    let (_peer, id) = mapped_window(peer, title)?;
    let window_id = id.to_string();
    ipc(&["focus-id", &window_id])?;
    ipc(&["toggle-fullscreen"])?;
    let owns_pointer = || -> Result<bool> {
        Ok(
            ipc(&["text-target", "pointer"])?["identity"]["window_id"].as_str()
                == Some(window_id.as_str()),
        )
    };
    output(Command::new("xdotool").args(["mousemove", "--window", &host, "640", "45"]))?;
    wait("pointer in reference client", || {
        Ok(owns_pointer()?.then_some(()))
    })?;
    let mut service = start(socket, &endpoint)?;
    let settings = Path::new(&env::var("HOME")?).join(".config/rice-shell");
    fs::create_dir_all(&settings)?;
    let language = |lang: &str| {
        fs::write(
            settings.join("ui.json"),
            format!(r#"{{"language":"{lang}"}}"#),
        )
    };
    language("ko")?;
    thread::sleep(Duration::from_millis(500));
    let idle = top(socket)?;
    capture(socket, "idle")?;
    let unchanged_focus = || -> Result<()> {
        let state = ipc(&["status"])?;
        ensure!(
            state["focused_id"] == id && state["client_keyboard_focus"] == true,
            "OSD took focus"
        );
        Ok(())
    };
    let shown = |previous: &[u8]| -> Result<Vec<u8>> {
        let pixels = wait("top-center overlay", || {
            let current = top(socket)?;
            Ok((different(&current, &idle) && different(&current, previous)).then_some(current))
        })?;
        unchanged_focus()?;
        Ok(pixels)
    };
    let hidden = || -> Result<()> {
        wait("overlay dismissal", || {
            Ok((top(socket)? == idle).then_some(()))
        })?;
        unchanged_focus()
    };
    let first = post("0", "첫 알림", "1600")?;
    ensure!(first.parse::<u32>()? > 0);
    let before = shown(&idle)?;
    capture(socket, "banner")?;
    ensure!(owns_pointer()?, "banner intercepted pointer input");
    ensure!(post(&first, "Updated notification", "0")? == first);
    shown(&before)?;
    thread::sleep(Duration::from_millis(1650));
    ensure!(
        different(&top(socket)?, &idle),
        "replacement lost to stale expiry"
    );
    output(Command::new("timeout").args([
        "4",
        "gdbus",
        "call",
        "--session",
        "--dest",
        BUS,
        "--object-path",
        "/org/freedesktop/Notifications",
        "--method",
        "org.freedesktop.Notifications.CloseNotification",
        &first,
    ]))?;
    hidden()?;
    cli(&["dnd", "on"])?;
    post("0", "Quiet notification", "1500")?;
    thread::sleep(Duration::from_millis(300));
    ensure!(top(socket)? == idle, "DND leaked a banner");
    let history = cli(&["history"])?;
    ensure!(history.contains("Quiet notification") && history.contains("Updated notification"));
    cli(&["osd", "volume", "87"])?;
    let ko = shown(&idle)?;
    capture(socket, "volume-ko")?;
    language("en")?;
    cli(&["osd", "volume", "87"])?;
    let en = shown(&ko)?;
    capture(socket, "volume-en")?;
    cli(&["osd", "muted", "12"])?;
    let mut last = shown(&en)?;
    for args in [
        &["osd", "mic-muted"][..],
        &["osd", "brightness", "24"],
        &["osd", "korean"],
        &["osd", "english"],
    ] {
        cli(args)?;
        last = shown(&last)?;
    }
    let sender = UnixDatagram::unbound()?;
    sender.connect(&endpoint)?;
    sender.set_write_timeout(Some(Duration::from_secs(1)))?;
    for n in 1..=87 {
        sender.send(format!("volume {n}").as_bytes())?;
    }
    wait("last valid volume survives burst", || {
        Ok((top(socket)? == en).then_some(()))
    })?;
    hidden()?;
    output(Command::new("timeout").args([
        "4",
        "/target/debug/neuzot-drawer",
        "ipc",
        "toast",
        "Feedback",
    ]))?;
    shown(&idle)?;
    hidden()?;
    ensure!(
        cli(&["history"])? == history,
        "OSD modified notification history"
    );
    service.0.kill()?;
    service.0.wait()?;
    let _restarted = start(socket, &endpoint)?;
    cli(&["osd", "copy"])?;
    shown(&idle)?;
    capture(socket, "copy")?;
    hidden()?;
    Ok(())
}
