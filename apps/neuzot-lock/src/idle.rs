//! Idle daemon using `ext-idle-notify-v1`.

use std::{io, process::Command, sync::mpsc, thread};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat},
};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::{self, ExtIdleNotifierV1},
};

struct IdleApp {
    lock_pid: Option<u32>,
}

// The child may already have exited while its waiter is still waiting to run.
// WNOWAIT leaves the exit status for Child::wait, the sole reaper.
fn still_running(pid: u32) -> io::Result<bool> {
    loop {
        // SAFETY: waitid writes to an initialized, correctly aligned siginfo_t.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                pid,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if result == 0 {
            // SAFETY: a successful WNOHANG wait reports a zero pid if still running.
            return Ok(unsafe { info.si_pid() } == 0);
        }
        let err = io::Error::last_os_error();
        match err.raw_os_error() {
            Some(libc::ECHILD) => return Ok(false), // Already reaped.
            Some(libc::EINTR) => continue,
            _ => return Err(err),
        }
    }
}

impl IdleApp {
    fn launch_once(&mut self, mut command: Command) -> io::Result<Option<thread::JoinHandle<()>>> {
        if let Some(pid) = self.lock_pid
            && still_running(pid)?
        {
            return Ok(None);
        }
        self.lock_pid = None;

        // Start the waiter first so a thread creation failure cannot orphan a child.
        let (tx, rx) = mpsc::channel();
        let waiter =
            thread::Builder::new()
                .name("lock-wait".into())
                .spawn(move || match command.spawn() {
                    Ok(mut child) => {
                        let _ = tx.send(Ok(child.id()));
                        if let Err(err) = child.wait() {
                            eprintln!("neuzot-lock: could not reap the lock: {err}");
                        }
                    }
                    Err(err) => {
                        let _ = tx.send(Err(err));
                    }
                })?;
        let pid = rx
            .recv()
            .map_err(|_| io::Error::other("lock waiter stopped"))??;
        self.lock_pid = Some(pid);
        // A late waiter never writes shared state or clears a newer child's pid.
        Ok(Some(waiter))
    }

    fn launch_lock(&mut self) {
        let result = std::env::current_exe().and_then(|exe| {
            let mut command = Command::new(exe);
            command.arg("lock");
            self.launch_once(command)
        });
        if let Err(err) = result {
            eprintln!("neuzot-lock: could not start the lock: {err}");
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for IdleApp {
    fn event(
        _state: &mut Self,
        _proxy: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for IdleApp {
    fn event(
        _state: &mut Self,
        _proxy: &wl_seat::WlSeat,
        _event: wl_seat::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotifierV1, ()> for IdleApp {
    fn event(
        _state: &mut Self,
        _proxy: &ExtIdleNotifierV1,
        _event: ext_idle_notifier_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotificationV1, ()> for IdleApp {
    fn event(
        state: &mut Self,
        _proxy: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let ext_idle_notification_v1::Event::Idled = event {
            state.launch_lock();
        }
    }
}

/// Runs the idle daemon and launches the lock screen after `lock_secs` idle seconds.
pub fn run_idle(lock_secs: u64) -> Result<(), String> {
    let conn = Connection::connect_to_env()
        .map_err(|err| format!("failed to connect to the Wayland display: {err}"))?;

    let (globals, mut event_queue) = registry_queue_init::<IdleApp>(&conn)
        .map_err(|err| format!("failed to initialize the Wayland registry: {err}"))?;
    let qh = event_queue.handle();

    let seat: wl_seat::WlSeat = globals
        .bind(&qh, 1..=7, ())
        .map_err(|err| format!("failed to bind wl_seat: {err}"))?;
    let notifier: ExtIdleNotifierV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|err| format!("failed to bind ext_idle_notifier_v1: {err}"))?;

    let timeout = lock_secs.saturating_mul(1000).min(u32::MAX as u64) as u32;
    let _notification: ExtIdleNotificationV1 =
        notifier.get_idle_notification(timeout, &seat, &qh, ());

    let mut app = IdleApp { lock_pid: None };

    loop {
        event_queue
            .blocking_dispatch(&mut app)
            .map_err(|err| format!("Wayland dispatch failed: {err}"))?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::fd::OwnedFd, os::unix::net::UnixStream};

    #[test]
    fn suppresses_duplicates_and_reaps_without_another_idle_event() {
        let mut app = IdleApp { lock_pid: None };
        let (input, release) = UnixStream::pair().unwrap();
        let mut first = Command::new("/bin/sh");
        first
            .arg("-c")
            .arg("read -r line")
            .stdin(OwnedFd::from(input));
        let waiter = app.launch_once(first).unwrap().unwrap();
        let pid = app.lock_pid.unwrap();
        assert!(
            app.launch_once(Command::new("/bin/true"))
                .unwrap()
                .is_none()
        );

        drop(release);
        waiter.join().unwrap();
        // SAFETY: query only this test's child without a status pointer.
        let result = unsafe { libc::waitpid(pid as i32, std::ptr::null_mut(), libc::WNOHANG) };
        assert_eq!(result, -1);
        assert_eq!(
            io::Error::last_os_error().raw_os_error(),
            Some(libc::ECHILD)
        );
    }

    #[test]
    fn retries_after_spawn_error_and_recognizes_a_pending_exit() {
        let mut app = IdleApp { lock_pid: None };
        assert!(app.launch_once(Command::new("/dev/null/missing")).is_err());
        assert!(app.lock_pid.is_none());

        // Observe a completed child before scheduling its waiter, with no sleep race.
        let mut child = Command::new("/bin/true").spawn().unwrap();
        let pid = child.id();
        // SAFETY: wait only for our own child, preserving its status for the waiter.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let result =
            unsafe { libc::waitid(libc::P_PID, pid, &mut info, libc::WEXITED | libc::WNOWAIT) };
        assert_eq!(result, 0);
        assert!(!still_running(pid).unwrap());
        app.lock_pid = Some(pid);
        let waiter = app.launch_once(Command::new("/bin/true")).unwrap().unwrap();
        assert!(child.wait().unwrap().success());
        waiter.join().unwrap();
        // A fully reaped child also permits a subsequent launch.
        app.launch_once(Command::new("/bin/true"))
            .unwrap()
            .unwrap()
            .join()
            .unwrap();
    }
}
