use crate::output;
pub(crate) mod desktop_state;
mod drawer_stress;
pub(crate) mod extractor;
mod frame;
pub(crate) mod keyhub_gui;
pub(crate) mod memo_markdown;
pub(crate) mod native_ime;
pub(crate) mod notify_osd;
pub(crate) mod session_recovery;
use anyhow::{Result, bail, ensure};
use serde_json::Value;
use std::{
    env,
    os::unix::fs::FileTypeExt,
    path::Path,
    process::{Child, Command},
    thread,
    time::{Duration, Instant},
};

const COMP: &str = "/target/debug/neuzot-comp";

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn ipc(args: &[&str]) -> Result<Value> {
    let reply = output(Command::new("timeout").args(["4", COMP, "ipc"]).args(args))?;
    if reply == "ok" {
        Ok(Value::Null)
    } else {
        Ok(serde_json::from_str(&reply)?)
    }
}

fn wait<T>(label: &str, mut check: impl FnMut() -> Result<Option<T>>) -> Result<T> {
    let start = Instant::now();
    loop {
        if let Some(value) = check()? {
            return Ok(value);
        }
        if start.elapsed() >= Duration::from_secs(7) {
            bail!("timeout waiting for {label}")
        }
        thread::sleep(Duration::from_millis(60));
    }
}

fn window(title: &str, socket: &str, x11: Option<&str>) -> Result<(Process, u64)> {
    let mut cmd = Command::new("zenity");
    cmd.args(["--info", "--title", title, "--text", title])
        .env("WAYLAND_DISPLAY", socket);
    if let Some(display) = x11 {
        cmd.env("DISPLAY", display).env("GDK_BACKEND", "x11");
    } else {
        cmd.env_remove("DISPLAY").env("GDK_BACKEND", "wayland");
    }
    mapped_window(cmd, title)
}

fn mapped_window(mut cmd: Command, title: &str) -> Result<(Process, u64)> {
    let mut client = Process(cmd.spawn()?);
    let id = wait(title, || {
        ensure!(
            client.0.try_wait()?.is_none(),
            "{title} exited before mapping"
        );
        let list = ipc(&["clients"])?;
        Ok(list["clients"]
            .as_array()
            .and_then(|all| all.iter().find(|c| c["title"] == title))
            .and_then(|c| c["id"].as_u64()))
    })?;
    Ok((client, id))
}

fn resize_host(width: u32, height: u32) -> Result<String> {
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
    Ok(host)
}

#[derive(clap::Subcommand, Clone, Copy, Default)]
pub enum Check {
    #[default]
    Quick,
    #[command(long_flag = "drawer-stress")]
    DrawerStress,
    #[command(long_flag = "desktop-state")]
    DesktopState,
    #[command(long_flag = "extractor-gui")]
    ExtractorGui,
    #[command(long_flag = "keyhub-gui")]
    KeyhubGui,
    #[command(long_flag = "notify-osd")]
    NotifyOsd,
    #[command(long_flag = "native-ime")]
    NativeIme,
    #[command(long_flag = "memo-formats")]
    MemoFormats,
    #[command(long_flag = "memo-markdown")]
    MemoMarkdown,
    #[command(long_flag = "session-recovery")]
    SessionRecovery,
}

pub fn clients(check: Check) -> Result<()> {
    ensure!(
        env::current_exe()? == Path::new("/opt/lab")
            && env::var("NEUZOT_LAB")? == "1"
            && env::var_os("WAYLAND_DISPLAY").is_none(),
        "client checks require the lab sandbox"
    );
    let sock = env::var("NEUZOT_COMP_SOCK")?;
    let mut command = Command::new(COMP);
    command.args(["--backend", "winit"]);
    if matches!(check, Check::Quick) {
        // Configure only the compositor. Neither GTK probe nor test editor
        // inherits this environment; X11 must get it over XSETTINGS.
        command
            .env_remove("NEUZOT_X11_GTK_IM_MODULE")
            .env("GTK_IM_MODULE", "fcitx:xim");
    }
    let mut server = Process(command.spawn()?);
    wait("compositor socket", || {
        ensure!(server.0.try_wait()?.is_none(), "compositor exited");
        Ok(Path::new(&sock)
            .metadata()
            .is_ok_and(|m| m.file_type().is_socket())
            .then_some(()))
    })?;
    let status = ipc(&["status"])?;
    println!("{status}");
    let socket = status["socket"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("missing Wayland socket"))?;
    ensure!(ipc(&["focused"])?.is_null(), "unexpected initial focus");
    let marker = match check {
        Check::DesktopState => {
            desktop_state::run(socket)?;
            desktop_state::PASS
        }
        Check::ExtractorGui => {
            extractor::run(socket)?;
            extractor::PASS
        }
        Check::NotifyOsd => {
            notify_osd::run(socket)?;
            notify_osd::PASS
        }
        Check::NativeIme => {
            native_ime::run(socket)?;
            native_ime::PASS
        }
        Check::MemoFormats => {
            memo_markdown::formats::run(socket)?;
            memo_markdown::formats::PASS
        }
        Check::MemoMarkdown => {
            memo_markdown::run(socket)?;
            memo_markdown::PASS
        }
        Check::SessionRecovery => {
            session_recovery::run(&mut server, socket)?;
            session_recovery::PASS
        }
        Check::DrawerStress => {
            drawer_stress::run(socket)?;
            "PASS drawer IPC stress"
        }
        Check::KeyhubGui => {
            keyhub_gui::run(socket)?;
            keyhub_gui::PASS
        }
        Check::Quick => {
            quick(socket)?;
            "PASS quick Wayland, XWayland, IPC and capture"
        }
    };
    ipc(&["quit"])?;
    ensure!(
        wait("compositor exit", || Ok(server.0.try_wait()?))?.success(),
        "compositor shutdown failed"
    );
    println!("{marker}");
    Ok(())
}

// Read GtkSettings on a fresh GTK3 process, not a preexisting test window.
// No IM context or live Fcitx is started, and nothing is typed.
fn gtk_im_setting(socket: &str, display: Option<&str>) -> Result<Option<String>> {
    let probe = r#"
import ctypes as c
import json
gtk = c.CDLL("libgtk-3.so.0")
gobj = c.CDLL("libgobject-2.0.so.0")
gobj.g_object_get.argtypes = [c.c_void_p, c.c_char_p]
gtk.gtk_init_check.argtypes = [c.c_void_p, c.c_void_p]
assert gtk.gtk_init_check(None, None), "failed to open the isolated GTK display"
gtk.gtk_settings_get_default.restype = c.c_void_p
settings = gtk.gtk_settings_get_default()
assert settings, "missing GtkSettings on the isolated display"
value = c.c_char_p()
gobj.g_object_get(settings, b"gtk-im-module", c.byref(value), c.c_void_p())
print(json.dumps(value.value.decode() if value.value is not None else None))
"#;
    let mut cmd = Command::new("timeout");
    cmd.args(["5", "python3", "-c", probe])
        .env_remove("GTK_IM_MODULE")
        .env_remove("NEUZOT_X11_GTK_IM_MODULE")
        .env("WAYLAND_DISPLAY", socket);
    if let Some(display) = display {
        cmd.env("GDK_BACKEND", "x11").env("DISPLAY", display);
    } else {
        cmd.env("GDK_BACKEND", "wayland").env_remove("DISPLAY");
    }
    Ok(serde_json::from_str(&output(&mut cmd)?)?)
}

fn quick(socket: &str) -> Result<()> {
    let info = output(
        Command::new("timeout")
            .args(["5", "wayland-info"])
            .env("WAYLAND_DISPLAY", socket),
    )?;
    ensure!(info.contains("xdg_wm_base"), "missing xdg_wm_base");
    let (mut native, native_id) = window("native", socket, None)?;
    let display = wait("XWayland", || {
        Ok(ipc(&["status"])?["x11_display"].as_str().map(str::to_owned))
    })?;
    ensure!(
        display != env::var("DISPLAY")?,
        "XWayland matches outer display"
    );
    ensure!(
        gtk_im_setting(socket, Some(&display))?.as_deref() == Some("fcitx:xim"),
        "first X11 GTK probe did not receive the compositor's IM policy"
    );
    ensure!(
        gtk_im_setting(socket, None)?.as_deref() != Some("fcitx:xim"),
        "X11 GTK IM policy leaked into a native Wayland GTK client"
    );
    println!("PASS shared GTK IM policy delivered over X11 only");
    let (_legacy, id) = window("legacy", socket, Some(&display))?;
    ensure!(id != native_id, "expected two separate clients");
    ipc(&["focus-id", &id.to_string()])?;
    wait("X11 focus", || {
        Ok((ipc(&["focused"])?["id"] == id).then_some(()))
    })?;
    output(
        Command::new("timeout")
            .args(["5", "grim"])
            .arg(Path::new(&env::var("NEUZOT_SMOKE_DIR")?).join("clients.png"))
            .env("WAYLAND_DISPLAY", socket),
    )?;
    ipc(&["focus-id", &native_id.to_string()])?;
    wait("native focus", || {
        Ok((ipc(&["focused"])?["id"] == native_id).then_some(()))
    })?;
    native.0.kill()?;
    native.0.wait()?;
    wait("focus after abrupt Wayland disconnect", || {
        let clients = ipc(&["clients"])?;
        let remaining = clients["clients"].as_array();
        Ok(
            (remaining.is_some_and(|all| all.len() == 1 && all[0]["id"] == id)
                && ipc(&["focused"])?["id"] == id)
                .then_some(()),
        )
    })?;
    println!("PASS Wayland disconnect and focus recovery");
    ipc(&["close"])?;
    wait("X11 close", || {
        Ok(ipc(&["clients"])?["clients"]
            .as_array()
            .filter(|all| all.iter().all(|c| c["id"] != id))
            .map(|_| ()))
    })?;
    Ok(())
}
