//! Probe AT-SPI and the real popup against a synthetic GTK label. See integration/desktop.sh.
use super::{Process, frame, ipc, resize_host, wait, window};
use crate::output;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    env, fs,
    os::unix::fs::FileTypeExt,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};

const EDITOR: &str = r#"
import gi
gi.require_version("Gtk", "3.0")
gi.require_version("Atspi", "2.0")
from gi.repository import Gtk, Atspi
listener = Atspi.EventListener.new(lambda *args: None)
listener.register("window:activate")
Gtk.Settings.get_default().set_property("gtk-cursor-blink", False)
w = Gtk.Window(title="Extractor probe")
label = Gtk.Label()
label.set_selectable(True)
label.set_markup('<span size="40000">alpha bravo</span>')
w.set_decorated(False)
w.add(label)
w.show_all()
w.present()
Gtk.main()
"#;

pub(super) const PASS: &str =
    "PASS extractor AT-SPI, shortcuts, popup and independent pointer focus";
const POPUP: &str = "/target/debug/neuzot-mouse-popup";

fn marker(label: &str, hash: &str) -> String {
    format!("extractor {label} {hash}")
}

pub(crate) fn evidence(dir: &Path, log: &str) -> bool {
    let verify = |name: &str, expected: &str| {
        fs::read_to_string(dir.join(name)).is_ok_and(|s| s == expected)
    };
    let word = frame::frame_hash(&dir.join("word.png"));
    let empty = frame::frame_hash(&dir.join("empty.png"));
    matches!((word, empty), (Ok(a), Ok(b)) if a == b)
        && frame::verify_pair(
            dir,
            log,
            PASS,
            [("word", "word.png"), ("selection", "selection.png")],
            marker,
        )
        && verify("commands", "selection\ncursor\nselection\nselection\n")
        && verify("translations", "bravo\nalpha bravo\n")
        && !dir.join("unexpected").exists()
}

fn gesture(args: &[&str]) -> Result<()> {
    output(Command::new("timeout").args(["4", "xdotool"]).args(args))?;
    Ok(())
}

fn shortcut(dir: &Path, key: &str, commands: &str) -> Result<()> {
    gesture(&["key", key])?;
    wait("successful popup command", || {
        let actual = fs::read_to_string(dir.join("commands")).unwrap_or_default();
        ensure!(
            commands.starts_with(&actual),
            "unexpected shortcut: {actual:?}"
        );
        Ok((actual == commands).then_some(()))
    })
}

fn translated(dir: &Path, expected: &str) -> Result<()> {
    wait("local translation", || {
        let text = fs::read_to_string(dir.join("translations")).unwrap_or_default();
        ensure!(
            expected.starts_with(&text),
            "unexpected translation: {text:?}"
        );
        Ok((text == expected).then_some(()))
    })
}

fn query(socket: &str, endpoint: &str, unit: &str) -> Result<String> {
    output(
        Command::new("timeout")
            .args(["6", "/target/debug/neuzot-extract", endpoint, unit])
            .env("WAYLAND_DISPLAY", socket),
    )
}

fn expect_text(socket: &str, endpoint: &str, unit: &str, expected: &str) -> Result<()> {
    wait(unit, || {
        let reply = query(socket, endpoint, unit)?;
        if reply.is_empty() {
            return Ok(None);
        }
        let response: Value = serde_json::from_str(&reply)?;
        ensure!(
            response["content"]["text"] == expected && response["content"]["source"] == "atspi",
            "wrong {unit} result: {response}"
        );
        Ok(Some(()))
    })
}

fn capture(dir: &Path, socket: &str, label: &str) -> Result<String> {
    let file = dir.join(format!("{label}.png"));
    output(
        Command::new("timeout")
            .args(["4", "/usr/bin/grim"])
            .arg(&file)
            .env("WAYLAND_DISPLAY", socket),
    )?;
    frame::frame_hash(&file)
}

fn popup_frame(dir: &Path, socket: &str, label: &str, before: &str) -> Result<String> {
    const MIN_CHANGED_CHANNELS: usize = 12_000;
    let original = frame::pixels(&dir.join(format!("{before}.png")))?;
    let mut previous = String::new();
    let hash = wait("stable popup pixels", || {
        let hash = capture(dir, socket, label)?;
        let pixels = frame::pixels(&dir.join(format!("{label}.png")))?;
        ensure!(original.len() == pixels.len(), "changed pixel format");
        let painted = pixels
            .iter()
            .zip(&original)
            .filter(|(a, b)| a.abs_diff(**b) > 24)
            .take(MIN_CHANGED_CHANNELS)
            .count()
            == MIN_CHANGED_CHANNELS;
        if painted && previous == hash {
            return Ok(Some(hash));
        }
        previous = hash;
        thread::sleep(Duration::from_millis(200));
        Ok(None)
    })?;
    println!("{}", marker(label, &hash));
    Ok(hash)
}

fn command(socket: &str, action: &str) -> Result<()> {
    output(
        Command::new("timeout")
            .args(["4", POPUP, action])
            .env("WAYLAND_DISPLAY", socket),
    )?;
    Ok(())
}

fn target(scope: &str) -> Result<Option<u64>> {
    let hit = ipc(&["text-target", scope])?;
    if hit.is_null() {
        return Ok(None);
    }
    Ok(Some(
        hit["identity"]["window_id"]
            .as_str()
            .context("missing target id")?
            .parse()?,
    ))
}

fn focus_check(socket: &str, editor: u64) -> Result<()> {
    let (_other, other) = window("Keyboard target", socket, None)?;
    ipc(&["focus-id", &other.to_string()])?;
    let clients = ipc(&["clients"])?;
    let rect = clients["clients"]
        .as_array()
        .and_then(|list| list.iter().find(|c| c["id"] == editor))
        .context("lost editor")?;
    let x = rect["x"].as_i64().context("editor x")?
        + rect["width"].as_i64().context("editor width")? / 2;
    let y = rect["y"].as_i64().context("editor y")?
        + rect["height"].as_i64().context("editor height")? / 2;
    gesture(&["mousemove", &x.to_string(), &y.to_string()])?;
    wait("independent pointer target", || {
        Ok((target("pointer")? == Some(editor) && ipc(&["focused"])?["id"] == other).then_some(()))
    })
}

pub(super) fn run(socket: &str) -> Result<()> {
    let dir = PathBuf::from(env::var("NEUZOT_SMOKE_DIR")?);
    let endpoint = env::var("NEUZOT_TEXT_SOCKET")?;
    resize_host(frame::WIDTH, frame::HEIGHT)?;
    let mut server = Process(
        Command::new("/target/debug/neuzot-extractord")
            .args([&endpoint, "--desktop"])
            .env("WAYLAND_DISPLAY", socket)
            .spawn()?,
    );
    wait("extractor socket", || {
        ensure!(server.0.try_wait()?.is_none(), "neuzot-extractord exited");
        Ok(Path::new(&endpoint)
            .metadata()
            .is_ok_and(|m| m.file_type().is_socket())
            .then_some(()))
    })?;
    ensure!(
        query(socket, &endpoint, "selection")?.is_empty(),
        "unexpected initial selection"
    );
    shortcut(&dir, "ctrl+space", "selection\n")?;
    ensure!(
        !dir.join("translations").exists() && !dir.join("unexpected").exists(),
        "empty selection read"
    );
    let mut editor = Process(
        Command::new("python3")
            .args(["-I", "-c", EDITOR])
            .env_remove("DISPLAY")
            .env("WAYLAND_DISPLAY", socket)
            .env("GDK_BACKEND", "wayland")
            .env("GTK_A11Y", "atspi")
            .env("GTK_MODULES", "atk-bridge")
            .spawn()?,
    );
    let id = wait("focus on GTK probe", || {
        ensure!(editor.0.try_wait()?.is_none(), "editor exited");
        let focused = ipc(&["focused"])?;
        Ok(focused["id"]
            .as_u64()
            .filter(|_| focused["title"] == "Extractor probe"))
    })?;
    gesture(&["mousemove", "710", "400", "click", "1"])?;
    wait("deselected pointer word", || {
        Ok((target("pointer")? == Some(id) && target("selection")?.is_none()).then_some(()))
    })?;
    expect_text(socket, &endpoint, "word", "bravo")?;
    let base = capture(&dir, socket, "editor")?;
    shortcut(&dir, "ctrl+shift+space", "selection\ncursor\n")?;
    translated(&dir, "bravo\n")?;
    let word = popup_frame(&dir, socket, "word", "editor")?;
    shortcut(&dir, "ctrl+space", "selection\ncursor\nselection\n")?;
    thread::sleep(Duration::from_millis(450));
    ensure!(
        capture(&dir, socket, "empty")? == word,
        "empty selection changed the popup"
    );
    ensure!(
        fs::read_to_string(dir.join("translations"))? == "bravo\n",
        "unexpected extra translation"
    );
    command(socket, "close")?;
    wait("popup closed", || {
        Ok((capture(&dir, socket, "closed")? == base).then_some(()))
    })?;
    gesture(&["key", "ctrl+a"])?;
    wait("selection owner", || {
        Ok((target("selection")? == Some(id)).then_some(()))
    })?;
    expect_text(socket, &endpoint, "selection", "alpha bravo")?;
    expect_text(socket, &endpoint, "word", "bravo")?;
    capture(&dir, socket, "selected")?;
    shortcut(
        &dir,
        "ctrl+space",
        "selection\ncursor\nselection\nselection\n",
    )?;
    translated(&dir, "bravo\nalpha bravo\n")?;
    let selection = popup_frame(&dir, socket, "selection", "selected")?;
    ensure!(
        selection != word && !dir.join("unexpected").exists(),
        "unexpected popup, PRIMARY read or OCR capture"
    );
    command(socket, "quit")?;
    focus_check(socket, id)?;
    ensure!(
        server.0.try_wait()?.is_none() && editor.0.try_wait()?.is_none(),
        "probe exited prematurely"
    );
    Ok(())
}

#[test]
fn evidence_rejects_dropped_keys_changed_popup_and_fallbacks() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().join("neuzot-gui-1");
    fs::create_dir(&dir)?;
    fs::write(dir.join("exit-code"), "0")?;
    let accepts = |log: &str| crate::evidence("extractor-gui", temp.path(), log);
    let word = frame::screenshot(&dir.join("word.png"), 7)?;
    let selected = frame::screenshot(&dir.join("selection.png"), 8)?;
    fs::copy(dir.join("word.png"), dir.join("empty.png"))?;
    let log = format!(
        "{}\n{}\n{PASS}\n",
        marker("word", &word),
        marker("selection", &selected)
    );
    fs::write(dir.join("run.log"), &log)?;
    fs::write(dir.join("translations"), "bravo\nalpha bravo\n")?;
    fs::write(dir.join("commands"), "selection\ncursor\nselection\n")?;
    assert!(!accepts(&log));
    fs::write(
        dir.join("commands"),
        "selection\ncursor\nselection\nselection\n",
    )?;
    assert!(accepts(&log));
    assert!(!accepts(PASS));
    fs::write(dir.join("translations"), "bravo\nbravo\nalpha bravo\n")?;
    assert!(!accepts(&log));
    fs::write(dir.join("translations"), "bravo\nalpha bravo\n")?;
    fs::copy(dir.join("selection.png"), dir.join("empty.png"))?;
    assert!(!accepts(&log));
    fs::copy(dir.join("word.png"), dir.join("empty.png"))?;
    fs::write(dir.join("unexpected"), "PRIMARY")?;
    assert!(!accepts(&log));
    Ok(())
}
