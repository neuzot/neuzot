//! Real Fcitx and GtkEntry in the lab's private Wayland display and D-Bus.
//! The fixture inputs only fixed synthetic data into its two own entries.
use super::{Process, ipc, wait};
use crate::output;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    env, fs,
    io::{BufRead, BufReader},
    path::Path,
    process::{Command, Stdio},
};

pub(super) const PASS: &str = "PASS isolated Fcitx native text-input-v3";

pub(super) const PROFILE: &str = "[Groups/0]\nName=Default\nDefault Layout=us\nDefaultIM=hangul\n\n[Groups/0/Items/0]\nName=keyboard-us\n\n[Groups/0/Items/1]\nName=hangul\n\n[GroupOrder]\n0=Default\n";

const EDITOR: &str = r#"
import json, pathlib, sys
import gi
gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, GLib, Gtk

root = pathlib.Path(sys.argv[1])
a, b = (Gtk.Entry() for _ in range(2))
shortcuts = dict(ctrl_a=0, ctrl_home=0)
def report(*_):
    payload = dict(a=a.get_text(), b=b.get_text(),
                   focus=0 if a.is_focus() else 1 if b.is_focus() else -1,
                   cursor=b.get_position(), selection=b.get_selection_bounds(), shortcuts=shortcuts)
    (root / 'editor-new.json').write_text(json.dumps(payload), encoding='utf-8')
    (root / 'editor-new.json').replace(root / 'editor.json')

def on_key(_widget, event):
    if event.state & Gdk.ModifierType.CONTROL_MASK:
        if event.keyval in (Gdk.KEY_a, Gdk.KEY_A):
            shortcuts['ctrl_a'] += 1
        if event.keyval == Gdk.KEY_Home:
            shortcuts['ctrl_home'] += 1
        report()
    return False

window = Gtk.Window(title="Native IME Lab Editor")
window.set_default_size(480, 160)
entries = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=15)
window.add(entries)
for entry in (a, b):
    entries.pack_start(entry, False, True, 0)
    entry.connect("changed", report)
    entry.connect("notify::has-focus", report)
    entry.connect("notify::selection-bound", report)
    entry.connect("notify::cursor-position", report)
b.connect("key-press-event", on_key)
window.connect("destroy", Gtk.main_quit)
window.show_all()
a.grab_focus()
report()

def move_focus():
    order = root / 'focus'
    if order.exists():
        value = order.read_text()
        order.unlink()
        (a if value == '0' else b).grab_focus()
        report()
    return True

GLib.timeout_add(25, move_focus)
Gtk.main()
"#;

fn native(cmd: &mut Command, socket: &str, dbus: &str) {
    cmd.env_remove("DISPLAY")
        .env_remove("XMODIFIERS")
        .env("WAYLAND_DISPLAY", socket)
        .env("DBUS_SESSION_BUS_ADDRESS", dbus);
}

pub(super) fn remote(socket: &str, dbus: &str, args: &[&str]) -> Result<String> {
    let mut cmd = Command::new("timeout");
    cmd.args(["2", "fcitx5-remote"]).args(args);
    native(&mut cmd, socket, dbus);
    output(&mut cmd)
}

fn keys(keys: &[&str]) -> Result<()> {
    output(
        Command::new("xdotool")
            .args(["key", "--delay", "90"])
            .args(keys),
    )?;
    Ok(())
}

fn read_state(dir: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read(dir.join("editor.json"))?)?)
}

fn matches_text(dir: &Path, a: &str, b: &str, focus: u64) -> Result<Option<Value>> {
    Ok(read_state(dir)
        .ok()
        .filter(|v| v["a"] == a && v["b"] == b && v["focus"] == focus))
}

pub(crate) fn evidence(dir: &Path, log: &str) -> bool {
    log.contains(PASS)
        && fs::read_to_string(dir.join("editor.wayland.log")).is_ok_and(|trace| {
            [
                "zwp_text_input_v3",
                ".enable()",
                ".preedit_string(\"이\"",
                ".commit_string(\"이\"",
                ".done(",
            ]
            .iter()
            .all(|event| trace.contains(event))
        })
        && fs::read_to_string(dir.join("fcitx.wayland.log")).is_ok_and(|trace| {
            [
                "zwp_input_method_v2",
                ".activate()",
                ".grab_keyboard(",
                ".commit_string(\"이\"",
            ]
            .iter()
            .all(|event| trace.contains(event))
        })
}

pub(super) fn run(socket: &str) -> Result<()> {
    let dir = std::path::PathBuf::from(env::var("NEUZOT_SMOKE_DIR")?);
    let config = tempfile::tempdir()?;
    fs::create_dir_all(config.path().join("fcitx5"))?;
    fs::write(config.path().join("fcitx5/profile"), PROFILE)?;
    let mut bus = Process(
        Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()?,
    );
    let mut address = String::new();
    BufReader::new(bus.0.stdout.take().context("private bus stdout")?).read_line(&mut address)?;
    let address = address.trim();
    ensure!(
        address.starts_with("unix:"),
        "private D-Bus did not publish address"
    );

    let mut fcitx = Command::new("fcitx5");
    native(&mut fcitx, socket, address);
    let mut fcitx = Process(
        fcitx
            .args(["--disable", "xcb,dbusfrontend,ibusfrontend"])
            .env("XDG_CONFIG_HOME", config.path())
            .env("WAYLAND_DEBUG", "client")
            .stderr(fs::File::create(dir.join("fcitx.wayland.log"))?)
            .spawn()?,
    );
    wait("private Fcitx", || {
        ensure!(fcitx.0.try_wait()?.is_none(), "private Fcitx exited");
        Ok(remote(socket, address, &["--check"]).is_ok().then_some(()))
    })?;
    let mut editor = Command::new("python3");
    native(&mut editor, socket, address);
    let mut editor = Process(
        editor
            .args(["-c", EDITOR])
            .arg(&dir)
            .env("GDK_BACKEND", "wayland")
            .env("GIO_USE_VFS", "local")
            .env("GTK_IM_MODULE", "wayland") // GTK's text-input-v3, not the GTK Fcitx module.
            .env("WAYLAND_DEBUG", "client")
            .stderr(fs::File::create(dir.join("editor.wayland.log"))?)
            .spawn()?,
    );
    let editor_id = wait("private native editor window", || {
        ensure!(editor.0.try_wait()?.is_none(), "native editor exited");
        let clients = ipc(&["clients"])?;
        Ok(clients["clients"]
            .as_array()
            .and_then(|items| items.iter().find(|c| c["title"] == "Native IME Lab Editor"))
            .and_then(|item| item["id"].as_u64()))
    })?;
    let outer = output(Command::new("xdotool").args(["search", "--onlyvisible", "--name", "."]))?;
    ensure!(
        outer.lines().count() == 1,
        "expected exactly one private Xvfb compositor"
    );
    output(Command::new("xdotool").args(["windowfocus", &outer]))?;
    ipc(&["focus-id", &editor_id.to_string()])?;
    wait("first private field focus", || {
        matches_text(&dir, "", "", 0)
    })?;
    wait("editor actually enabled text-input-v3", || {
        Ok(fs::read_to_string(dir.join("editor.wayland.log"))?
            .lines()
            .any(|line| line.contains("zwp_text_input_v3") && line.contains(".enable()"))
            .then_some(()))
    })?;
    remote(socket, address, &["-s", "hangul"])?;
    remote(socket, address, &["-o"])?;
    wait("Hangul active on private Fcitx", || {
        Ok(
            (remote(socket, address, &["-n"]).ok().as_deref() == Some("hangul")
                && remote(socket, address, &[]).ok().as_deref() == Some("2"))
            .then_some(()),
        )
    })?;

    keys(&["d", "l"])?;
    wait("native Hangul preedit before commit", || {
        let data = fs::read_to_string(dir.join("editor.wayland.log"))?;
        Ok((data.lines().any(|line| {
            line.contains("zwp_text_input_v3") && line.contains(".preedit_string(\"이\"")
        }) && matches_text(&dir, "", "", 0)?.is_some())
        .then_some(()))
    })?;
    keys(&["space"])?;
    wait("native Hangul commit and one space", || {
        matches_text(&dir, "이 ", "", 0)
    })?;

    // Leave a real preedit across a focus switch between separate widgets.
    keys(&["d", "l"])?;
    wait("second pending syllable", || {
        let count = fs::read_to_string(dir.join("editor.wayland.log"))?
            .lines()
            .filter(|line| line.contains(".preedit_string(\"이\""))
            .count();
        Ok((count >= 2).then_some(()))
    })?;
    fs::write(dir.join("focus"), "1")?;
    wait("native field switch", || {
        Ok(read_state(&dir).ok().filter(|v| v["focus"] == 1))
    })?;
    let focused = read_state(&dir)?;
    ensure!(
        focused["b"] == "",
        "old preedit leaked into the newly focused field: {focused}"
    );
    let prior = focused["a"]
        .as_str()
        .context("first field text")?
        .to_owned();
    ensure!(
        prior == "이 " || prior == "이 이",
        "unexpected first field after focus change: {prior:?}"
    );
    remote(socket, address, &["-c"])?;
    wait("private Fcitx switched to English", || {
        Ok((remote(socket, address, &[]).ok().as_deref() == Some("1")).then_some(()))
    })?;
    keys(&["a", "period", "b", "space", "c", "ctrl+a"])?;
    wait(
        "Ctrl+A selected all of the exact forwarded text once",
        || {
            Ok(matches_text(&dir, &prior, "a.b c", 1)?.filter(|v| {
                v["selection"] == serde_json::json!([0, 5]) && v["shortcuts"]["ctrl_a"] == 1
            }))
        },
    )?;
    keys(&["ctrl+Home"])?;
    wait(
        "English and punctuation once, and both shortcuts delivered once",
        || {
            Ok(matches_text(&dir, &prior, "a.b c", 1)?.filter(|v| {
                v["cursor"] == 0
                    && v["shortcuts"]["ctrl_a"] == 1
                    && v["shortcuts"]["ctrl_home"] == 1
            }))
        },
    )?;

    ensure!(
        evidence(&dir, PASS),
        "missing native Fcitx/input-method-v2 protocol evidence"
    );
    Ok(())
}
