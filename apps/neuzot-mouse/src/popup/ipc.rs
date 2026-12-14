//! The socket carries commands only. Selected text stays inside the popup process.
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{
    env, fs, io,
    os::unix::net::UnixDatagram,
    process::{Command, Stdio},
    time::Duration,
};

#[derive(Debug, PartialEq, Eq)]
pub enum IpcCommand {
    Selection,
    Cursor,
    TranslatePopupClose,
    Quit,
}
impl IpcCommand {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "selection" => Self::Selection,
            "cursor" => Self::Cursor,
            "close" => Self::TranslatePopupClose,
            "quit" => Self::Quit,
            _ => return None,
        })
    }
}

pub fn listen(socket: UnixDatagram, tx: Sender<IpcCommand>) {
    std::thread::spawn(move || {
        let mut buf = [0; 32];
        while let Ok(n) = socket.recv(&mut buf) {
            if let Ok(s) = std::str::from_utf8(&buf[..n])
                && let Some(cmd) = IpcCommand::parse(s)
                && tx.send(cmd).is_err()
            {
                break;
            }
        }
    });
}

// An older compositor remains active until logout after a live upgrade.
// Use the extraction protocol only when the compositor advertises it.
// Never retry an extractor rejection with a raw screenshot.
pub(super) fn extractor_socket() -> Option<std::ffi::OsString> {
    if let Some(path) = env::var_os("NEUZOT_TEXT_SOCKET") {
        return (!path.is_empty()).then_some(path);
    }
    if crate::mango_ipc::query_comp_json("cursor")?["text_target_version"] != 1 {
        return None;
    }
    Some(
        std::path::PathBuf::from(env::var_os("XDG_RUNTIME_DIR")?)
            .join("neuzot-text/extractor.sock")
            .into_os_string(),
    )
}

pub fn start() -> Result<(), Box<dyn std::error::Error>> {
    let arg = env::args().nth(1).unwrap_or_else(|| "selection".into());
    let dir =
        std::path::PathBuf::from(env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR missing")?);
    let display = env::var("WAYLAND_DISPLAY")
        .unwrap_or_else(|_| "wayland-0".into())
        .replace('/', "_");
    let path = dir.join(format!("neuzot-popup-{display}.sock"));
    if arg == "serve" {
        let lock = fs::File::create(path.with_extension("lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => return Ok(()),
            Err(e) => return Err(e.into()),
        }
        let _ = fs::remove_file(&path);
        let socket = UnixDatagram::bind(&path)?;
        let result = crate::run(socket);
        let _ = fs::remove_file(path);
        return result;
    }
    let cmd = IpcCommand::parse(&arg).ok_or("expected selection, cursor, close, quit or serve")?;
    if matches!(cmd, IpcCommand::Selection | IpcCommand::Cursor)
        && neuzot_mouse::settings::load().is_ok_and(|s| !s.popup_enabled)
    {
        return Ok(());
    }
    if cmd == IpcCommand::Selection {
        let selected = if extractor_socket().is_some() {
            crate::mango_ipc::query_comp_json("text-target selection").is_some_and(|v| {
                v["target"]["selection"].is_object()
                    || (v.is_null() && neuzot_mouse::drawer::pty_selected())
            })
        } else {
            crate::cursor_ocr::primary_revision().is_some()
        };
        if !selected {
            return Ok(());
        }
    }
    let socket = UnixDatagram::unbound()?;
    socket.set_write_timeout(Some(Duration::from_millis(150)))?;
    let send = || socket.send_to(arg.as_bytes(), &path);
    match send() {
        Ok(_) => return Ok(()),
        Err(e)
            if !matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Err(e.into());
        }
        _ => {}
    }
    if matches!(cmd, IpcCommand::TranslatePopupClose | IpcCommand::Quit) {
        return Ok(());
    }
    Command::new(env::current_exe()?)
        .arg("serve")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(10));
        if send().is_ok() {
            return Ok(());
        }
    }
    Err("popup socket unavailable".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_commands_are_accepted() {
        assert_eq!(IpcCommand::parse("selection"), Some(IpcCommand::Selection));
        assert_eq!(IpcCommand::parse("cursor"), Some(IpcCommand::Cursor));
        for raw in [
            "",
            "tab translate",
            "selection text",
            "clipboard",
            "cursor\nquit",
        ] {
            assert_eq!(IpcCommand::parse(raw), None);
        }
    }
}
