use super::{Process, capture, drawer_ipc, expect_view, output, wait};
use anyhow::{Result, ensure};
use serde_json::json;
use std::{
    env, fs,
    os::unix::net::UnixDatagram,
    path::Path,
    process::{Command, Stdio},
};

pub(super) fn pixels(socket: &str, rect: &str, size: usize) -> Result<Vec<u8>> {
    let result = Command::new("timeout")
        .args(["4", "grim", "-t", "ppm", "-g", rect, "-"])
        .env("WAYLAND_DISPLAY", socket)
        .output()?;
    let mut pixels = result.stdout;
    ensure!(
        result.status.success() && pixels.starts_with(b"P6") && pixels.len() >= 3 * size,
        "bad crop {rect}"
    );
    Ok(pixels.split_off(pixels.len() - 3 * size))
}

fn banner(socket: &str, light: bool, name: &str) -> Result<()> {
    wait(name, || {
        let image = pixels(socket, "490,22 300x42", 300 * 42)?;
        let matches = image
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|p| {
                if light {
                    p.iter().all(|&v| v > 210)
                } else {
                    (27..68).contains(&p[0]) && p[2] > p[0] + 10
                }
            })
            .count();
        Ok((matches > 10000).then_some(()))
    })?;
    capture(socket, name)
}

fn accent_pixels(image: &[u8], color: [u8; 3]) -> usize {
    image
        .as_chunks::<3>()
        .0
        .iter()
        .filter(|p| p.iter().zip(color).all(|(&v, c)| v.abs_diff(c) < 10))
        .count()
}

fn drawer(path: &Path, light: bool, accent: [u8; 3]) -> Result<()> {
    expect_view(path, "drawer appearance", |v| {
        v["appearance"] == json!({"light":light, "accent":accent})
            && v["drawer"] == json!([22.0, 440, "left"])
    })
}

pub(super) fn run(socket: &str, path: &Path, runtime: &Path) -> Result<()> {
    let mut notify = Process(
        Command::new("/target/debug/neuzot-notify")
            .env("WAYLAND_DISPLAY", socket)
            .spawn()?,
    );
    output(Command::new("gdbus").args([
        "wait",
        "--session",
        "--timeout",
        "5",
        "org.freedesktop.Notifications",
    ]))?;
    // Exactly one notification. Changes must repaint its original frame.
    output(Command::new("notify-send").args(["-t", "30000", "Desktop state"]))?;
    banner(socket, false, "dark")?;
    drawer_ipc(path, "theme light")?;
    drawer(path, true, [0x5b, 0x7a, 0x67])?;
    banner(socket, true, "light")?;
    let prefs = Path::new(&env::var("HOME")?).join(".local/state/rice-shell/drawer.state");
    ensure!(
        fs::read_to_string(&prefs)?.trim() == "22.00 440 0 light none left",
        "drawer geometry changed"
    );
    drawer_ipc(path, "theme default")?;
    banner(socket, false, "auto-dark")?;
    let config = Path::new(&env::var("HOME")?).join(".config");
    fs::create_dir_all(config.join("neuzot"))?;
    let css = config.join("neuzot/colors.css");
    fs::write(&css, "@define-color accent #17ba81;\n")?;
    fs::create_dir_all(config.join("gtk-3.0"))?;
    fs::write(
        config.join("gtk-3.0/settings.ini"),
        "[Settings]\ngtk-application-prefer-dark-theme=false\n",
    )?;
    let green = [0x17, 0xba, 0x81];
    drawer(path, true, green)?;
    banner(socket, true, "auto-light")?;
    ensure!(fs::read_to_string(prefs)?.trim() == "22.00 440 0 dark none left");

    // A later prompt cannot get the expected green or light mode from its own
    // files. No vault is created and no passphrase is entered.
    let home = tempfile::tempdir()?;
    let mut prompt = Process(
        Command::new("/target/debug/neuzot-keyhub")
            .args(["vault", "create"])
            .env("HOME", home.path())
            .env("XDG_CONFIG_HOME", home.path().join(".config"))
            .env("XDG_STATE_HOME", home.path().join(".local/state"))
            .env("XDG_DATA_HOME", home.path().join(".local/share"))
            .env("WAYLAND_DISPLAY", socket)
            .env_remove("DISPLAY")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    );
    for (expected, name) in [(green, "prompt-green"), ([0xeb, 0x57, 0x38], "prompt-red")] {
        if expected != green {
            fs::write(&css, "@define-color accent #eb5738;\n")?;
            drawer(path, true, expected)?;
        }
        wait(name, || {
            ensure!(prompt.0.try_wait()?.is_none(), "prompt exited");
            let image = pixels(socket, "440,96 840x704", 840 * 704)?;
            let light = image
                .as_chunks::<3>()
                .0
                .iter()
                .filter(|p| p.iter().all(|&v| v > 220))
                .count();
            Ok((accent_pixels(&image, expected) > 500 && light > 20000).then_some(()))
        })?;
        capture(socket, name)?;
    }
    output(Command::new("xdotool").args(["key", "Escape"]))?;
    ensure!(wait("prompt exit", || Ok(prompt.0.try_wait()?))?.code() == Some(2));
    UnixDatagram::unbound()?.send_to(b"volume 75", runtime.join("neuzot-notify.sock"))?;
    wait("OSD accent", || {
        let top = pixels(socket, "480,16 320x56", 320 * 56)?;
        Ok((accent_pixels(&top, [0xeb, 0x57, 0x38]) > 250).then_some(()))
    })?;
    capture(socket, "accent")?;
    ensure!(notify.0.try_wait()?.is_none());
    println!("PASS opened notification, later KeyHub and drawer share automatic mode and accent");
    Ok(())
}
