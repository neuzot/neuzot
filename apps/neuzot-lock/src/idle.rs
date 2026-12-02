//! Idle daemon using `ext-idle-notify-v1`.

use std::process::{Child, Command};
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
    lock_child: Option<Child>,
}

impl IdleApp {
    fn launch_lock(&mut self) {
        if let Some(child) = self.lock_child.as_mut() {
            match child.try_wait() {
                // A lock is still running.
                Ok(None) => return,
                Ok(Some(_)) => {}
                Err(_) => return,
            }
        }

        self.lock_child = None;

        let executable = match std::env::current_exe() {
            Ok(path) => path,
            Err(err) => {
                eprintln!("neuzot-lock: could not locate the current executable: {err}");
                return;
            }
        };

        match Command::new(executable).arg("lock").spawn() {
            Ok(child) => self.lock_child = Some(child),
            Err(err) => eprintln!("neuzot-lock: could not start the lock: {err}"),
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

    let mut app = IdleApp { lock_child: None };

    loop {
        event_queue
            .blocking_dispatch(&mut app)
            .map_err(|err| format!("Wayland dispatch failed: {err}"))?;
    }
}
