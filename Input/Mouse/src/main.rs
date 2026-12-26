use neuzot_mouse::{input, settings};
use std::{
    io,
    os::{
        fd::{AsFd, AsRawFd},
        unix::process::CommandExt,
    },
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use wayland_client::Connection;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args == ["--preview"] {
        let program = std::env::current_exe()?.with_file_name("neuzot-pingdial");
        let error = Command::new(&program).arg("--preview").exec();
        return Err(format!(
            "PingDial preview unavailable ({}): {error}",
            program.display()
        )
        .into());
    }
    if !args.is_empty() {
        return Err("usage: neuzot-mouse [--preview]".into());
    }
    let mut settings = settings::Loader::installed();
    settings.reload(None);
    let shutdown = Arc::new(AtomicBool::new(false));
    input::setup_signal_handlers(shutdown.clone())?;

    // Keep a dedicated Wayland connection for peer credentials and session
    // lifetime. Mouse owns no surfaces, registry objects or rendering state.
    let conn = Connection::connect_to_env()?;
    let (handle, registered) = input::spawn_input_thread(conn.as_fd(), shutdown.clone())?;
    let mut last_reload = Instant::now();
    let mut display = libc::pollfd {
        fd: conn.as_fd().as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    while !shutdown.load(Ordering::Relaxed) && !handle.is_finished() {
        // SAFETY: one initialized pollfd borrowing the live display connection.
        let n = unsafe { libc::poll(&mut display, 1, 100) };
        if n < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            break;
        }
        if n > 0
            && (display.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0
                || conn
                    .prepare_read()
                    .is_some_and(|guard| guard.read().is_err()))
        {
            break;
        }
        if last_reload.elapsed() >= Duration::from_secs(1) {
            settings.reload(Some(&registered));
            last_reload = Instant::now();
        }
    }
    shutdown.store(true, Ordering::Relaxed);
    handle
        .join()
        .map_err(|_| io::Error::other("input worker panicked"))?;
    Ok(())
}
