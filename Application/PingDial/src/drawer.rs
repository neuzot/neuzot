use std::{
    io::{self, BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    time::Duration,
};

fn connect() -> io::Result<UnixStream> {
    let stream = neuzot_shell_common::drawer_socket::endpoint().connect()?;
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

pub fn extract(selection: bool) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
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
    let focus = || neuzot_shell_common::comp_ipc::send_comp_ipc(&command);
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
