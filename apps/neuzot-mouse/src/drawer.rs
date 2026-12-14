use std::{
    io::{self, BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub fn now() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

fn connect() -> io::Result<UnixStream> {
    let path = std::env::var_os("RICE_SHELL_SOCK")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let runtime = std::env::var_os("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute() && p.is_dir())
                .or_else(|| {
                    use std::os::unix::fs::MetadataExt;
                    std::fs::metadata("/proc/self")
                        .ok()
                        .map(|m| PathBuf::from(format!("/run/user/{}", m.uid())))
                        .filter(|p| p.is_dir())
                })
                .unwrap_or_else(std::env::temp_dir);
            runtime.join("rice-shell.sock")
        });
    let stream = UnixStream::connect(path)?;
    let timeout = Some(Duration::from_millis(120));
    stream.set_read_timeout(timeout)?;
    stream.set_write_timeout(timeout)?;
    Ok(stream)
}

fn query(command: &str) -> io::Result<String> {
    let mut stream = connect()?;
    writeln!(stream, "{command}")?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply)?;
    Ok(reply.trim().to_owned())
}

#[derive(PartialEq, Debug)]
pub enum Target {
    Drawer,
    Client,
    Blocked,
}

pub fn target(at: u128) -> Target {
    match query(&format!("drawer gesture-target {at}")) {
        Ok(s) if s == "drawer" => Target::Drawer,
        Ok(s) if s == "client" => Target::Client,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            Target::Client
        }
        // An older drawer cannot identify the pointer. Only allow a closed panel.
        Ok(s) if s.is_empty() && query("drawer state").as_deref().ok() == Some("closed") => {
            Target::Client
        }
        _ => Target::Blocked,
    }
}

pub fn pty_selected() -> bool {
    query("text-pty status").is_ok_and(|s| s.starts_with('{'))
}

pub fn extract(selection: bool) {
    let Ok(exe) = std::env::current_exe() else { return };
    std::thread::spawn(move || {
        let _ = std::process::Command::new(exe.with_file_name("neuzot-mouse-popup"))
            .arg(if selection { "selection" } else { "cursor" })
            .status();
    });
}

pub fn execute(command: &str) {
    if matches!(query("drawer state").as_deref(), Ok("focused" | "open"))
        && let Err(e) = connect().and_then(|mut stream| writeln!(stream, "{command}"))
    {
        eprintln!("[neuzot-mouse] drawer command failed: {e}");
    }
}

/// Only a committed browser action may transfer keyboard focus.
pub fn prepare_browser(id: u64) -> bool {
    let command = format!("dial-focus {id}");
    let focus = || crate::mango_ipc::send_comp_ipc(&command);
    match focus().as_deref() {
        Some("ok") => return true,
        Some("exclusive") if matches!(query("drawer state").as_deref(), Ok("focused")) => {}
        _ => return false,
    }
    if query("drawer unfocus").is_err() {
        return false;
    }
    // Wait for the layer-shell commit, never send shortcuts to an exclusive layer.
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_millis(180) {
        match focus().as_deref() {
            Some("ok") => return true,
            Some("exclusive") => std::thread::sleep(Duration::from_millis(4)),
            _ => return false,
        }
    }
    false
}
