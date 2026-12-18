use super::{Process, Session, expect, keys, output, wait};
use anyhow::{Result, ensure};
use std::{
    fs,
    io::ErrorKind,
    net::{TcpListener, TcpStream},
    path::Path,
    process::Command,
    thread,
    time::Duration,
};

const PASTED: [u8; 3] = [19, 183, 168];
const DROPPED: [u8; 3] = [232, 111, 54];

// A real Wayland client offers a local file. Only this private Gtk surface and
// the nested Xvfb compositor receive pointer input.
const SOURCE: &str = r#"
import gi, pathlib, sys
gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gtk, Gdk
win = Gtk.Window(title="Memo image lab")
win.set_default_size(1000, 640)
box = Gtk.EventBox()
box.add(Gtk.Label(label="Drag sample image"))
box.drag_source_set(Gdk.ModifierType.BUTTON1_MASK, [Gtk.TargetEntry.new("text/uri-list",0,1)], Gdk.DragAction.COPY)
def send(widget, context, data, info, time):
    data.set_uris([pathlib.Path(sys.argv[1]).as_uri()])
box.connect("drag-data-get", send)
win.add(box)
win.show_all()
Gtk.main()
"#;

fn image(path: &Path, color: [u8; 3]) -> Result<Vec<u8>> {
    let mut encoder = png::Encoder::new(fs::File::create(path)?, 180, 84);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    let pixels: Vec<u8> = (0..84)
        .flat_map(|y| {
            (0..180).flat_map(move |x| {
                if (x + 2 * y) % 56 < 7 {
                    [238, 243, 250]
                } else {
                    color
                }
            })
        })
        .collect();
    writer.write_image_data(&pixels)?;
    writer.finish()?;
    Ok(fs::read(path)?)
}

fn drag(s: &Session<'_>, path: &Path) -> Result<Process> {
    let mut source = Process(
        Command::new("python3")
            .args(["-c", SOURCE])
            .arg(path)
            .env_remove("DISPLAY")
            .env("GDK_BACKEND", "wayland")
            .env("GIO_USE_VFS", "local")
            .env("WAYLAND_DISPLAY", s.socket)
            .env("WAYLAND_DEBUG", "client")
            .stderr(fs::File::create(s.dir.join("drag.wayland.log"))?)
            .spawn()?,
    );
    wait("Wayland image source", || {
        ensure!(source.0.try_wait()?.is_none(), "GTK drag source exited");
        let clients = super::super::ipc(&["clients"])?;
        Ok(clients["clients"].as_array().and_then(|list| {
            list.iter()
                .any(|c| c["title"] == "Memo image lab")
                .then_some(())
        }))
    })?;
    s.capture("drag-source")?;
    output(Command::new("xdotool").args([
        "mousemove",
        "964",
        "332",
        "sleep",
        "0.15",
        "mousedown",
        "1",
        "sleep",
        "0.1",
        "mousemove",
        "914",
        "325",
        "sleep",
        "0.18",
        "mousemove",
        "845",
        "308",
        "sleep",
        "0.12",
        "mousemove",
        "720",
        "280",
        "sleep",
        "0.10",
        "mousemove",
        "582",
        "220",
        "sleep",
        "0.12",
        "mousemove",
        "302",
        "185",
        "sleep",
        "0.12",
        "mousemove",
        "238",
        "181",
        "sleep",
        "0.3",
        "mouseup",
        "1",
    ]))?;
    Ok(source)
}

fn paths(s: &Session<'_>, note: &Path) -> Result<Vec<std::path::PathBuf>> {
    let text = fs::read_to_string(note)?;
    let mut paths = Vec::new();
    for tail in text.split("![](assets/").skip(1) {
        let Some((file, _)) = tail.split_once(')') else {
            continue;
        };
        ensure!(!file.contains('/') && file.ends_with(".png"));
        paths.push(s.library.join("assets").join(file));
    }
    Ok(paths)
}

fn count_color(pixels: &[[u8; 3]], rgb: [u8; 3]) -> usize {
    pixels
        .iter()
        .filter(|p| p.iter().zip(rgb).all(|(&v, c)| v.abs_diff(c) <= 2))
        .count()
}

fn shared_image(s: &Session<'_>, note: &Path, paste: &Path) -> Result<()> {
    // A connection attempt stays queued even if the client has already quit.
    // Prove the endpoint is reachable inside the lab's network namespace first.
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let addr = listener.local_addr()?;
    let client = TcpStream::connect_timeout(&addr, Duration::from_secs(1))?;
    ensure!(listener.accept()?.1 == client.local_addr()?);
    listener.set_nonblocking(true)?;
    let relative = paste.strip_prefix(&s.library)?.display();
    let text = format!(
        "# 공유 확인\n- 목록 [링크](https://example.invalid)\n> 인용문\n\n\
         ```python\n# 주석\n```\n\n```rust\n# 주석\n```\n\n\
         ![공유한 사진]({relative})\n![원격 이미지](http://{addr}/remote.png)\n"
    );
    let shared = s.library.join("공유.md");
    fs::write(&shared, &text)?;
    ensure!(paths(s, note)?.iter().any(|path| path == paste));
    s.replace(note, "참조만 삭제")?;
    fs::copy(note, s.dir.join("removed.md"))?;
    keys(&["ctrl+f"])?;
    s.capture("shared-list")?;
    s.paste("공유 확인")?;
    keys(&["Return", "ctrl+Home"])?;
    s.capture("shared-edit")?;
    keys(&["ctrl+e"])?;
    s.preview_mode()?;
    for (mode, name) in [("dark", "shared-dark"), ("light", "shared-light")] {
        output(
            Command::new("timeout")
                .args(["4", super::DRAWER, "ipc", "theme", mode])
                .env("NEUZOT_DRAWER_SOCK", &s.ipc),
        )?;
        s.capture(name)?;
        let pixels = s.document_pixels(name)?;
        ensure!(
            count_color(&pixels, PASTED) > 8_000,
            "{mode}: shared image missing"
        );
        ensure!(count_color(&pixels, DROPPED) < 100, "{mode}: stale image");
        let background = pixels
            .iter()
            .filter(|p| {
                p.iter()
                    .all(|&v| if mode == "light" { v > 165 } else { v < 85 })
            })
            .count();
        ensure!(background > 120_000, "{mode}: theme not repainted");
    }
    expect(&shared, &text, "shared note unchanged across themes")?;
    ensure!(
        matches!(listener.accept(), Err(e) if e.kind() == ErrorKind::WouldBlock),
        "drawer tried to fetch the remote image"
    );
    println!(
        "PASS memo shared image after reference deletion, dark and light, reachable HTTP endpoint with zero requests"
    );
    keys(&["ctrl+e", "ctrl+f", "ctrl+a", "BackSpace"])?;
    s.paste("참조만 삭제")?;
    keys(&["Return"])?;
    Ok(())
}

pub(super) fn run(s: &Session<'_>, note: &Path) -> Result<()> {
    let first = image(&s.dir.join("clipboard.png"), PASTED)?;
    let file = s.dir.join("한글 드롭.png");
    let second = image(&file, DROPPED)?;
    s.replace(note, "사진 ")?;
    let copy = s.clipboard("image/png", &first)?;
    keys(&["ctrl+v"])?;
    wait("relative pasted image", || {
        Ok((paths(s, note)?.len() == 1).then_some(()))
    })?;
    drop(copy);
    let paste = paths(s, note)?.remove(0);
    ensure!(fs::read(&paste)? == first, "wrong pasted bytes");
    s.capture("paste-image")?;
    keys(&["ctrl+End", "Return", "b"])?;
    let source = drag(s, &file)?;
    wait("real image drop", || {
        Ok((paths(s, note)?.len() == 2).then_some(()))
    })?;
    s.capture("dropped")?;
    drop(source);
    let images = paths(s, note)?;
    ensure!(
        images[0] != images[1] && images[1] == paste && fs::read(&images[0])? == second,
        "drop position or data mismatch"
    );
    fs::copy(note, s.dir.join("images.md"))?;
    // The GTK source owned keyboard focus during the transfer. Re-enter the
    // drawer through the real list button and clear the earlier raw search.
    super::click(268, 137)?;
    keys(&["ctrl+a", "BackSpace"])?;
    s.capture("media-list")?;
    keys(&["Return", "ctrl+e"])?;
    s.preview_mode()?;
    thread::sleep(Duration::from_millis(600));
    s.capture("reopened")?;
    let shown = s.document_pixels("reopened")?;
    for rgb in [PASTED, DROPPED] {
        ensure!(
            count_color(&shown, rgb) > 8_000,
            "reopened image {rgb:?} not visible"
        );
    }
    let owner = s.clipboard("image/png", &first)?;
    keys(&["ctrl+v", "ctrl+s"])?;
    thread::sleep(Duration::from_millis(580));
    drop(owner);
    ensure!(fs::read_dir(s.library.join("assets"))?.count() == 2);
    expect(
        note,
        &fs::read_to_string(s.dir.join("images.md"))?,
        "preview refuses image paste",
    )?;
    keys(&["ctrl+e"])?;
    shared_image(s, note, &paste)?;
    ensure!(fs::read(&images[0])? == second && fs::read(&images[1])? == first);
    println!("PASS memo image paste, file drop, reopen, reference-only deletion");
    Ok(())
}
