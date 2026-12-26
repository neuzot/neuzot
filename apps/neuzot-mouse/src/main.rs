use smithay_client_toolkit::reexports::calloop::channel;
use std::os::fd::AsFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use neuzot_mouse::input::{native_press_channel, setup_signal_handlers, spawn_input_thread};
use neuzot_pingdial::overlay::{OverlayApp, OverlayCmd};
use smithay_client_toolkit::reexports::{
    calloop::EventLoop, calloop_wayland_source::WaylandSource,
};
use wayland_client::{Connection, globals::registry_queue_init};

fn main() {
    let mut settings = neuzot_mouse::settings::Loader::installed();
    settings.reload(None);
    let shutdown = Arc::new(AtomicBool::new(false));
    if let Err(e) = setup_signal_handlers(shutdown.clone()) {
        eprintln!("[neuzot-mouse] failed to register signal handlers: {e}");
    }

    let conn = Connection::connect_to_env().expect("failed to connect to Wayland display");
    let (globals, mut event_queue) =
        registry_queue_init::<OverlayApp>(&conn).expect("failed to init Wayland registry");
    let qh = event_queue.handle();

    let mut app = OverlayApp::new(&globals, qh, neuzot_mouse::settings::current().dial);

    // Populate output metadata (names, logical geometry) before the input thread can
    // request the first overlay, so monitor matching is reliable on multi-head setups.
    if let Err(e) = event_queue.roundtrip(&mut app) {
        eprintln!("[neuzot-mouse] initial Wayland roundtrip failed: {e}");
    }

    let mut event_loop: EventLoop<OverlayApp> =
        EventLoop::try_new().expect("failed to create calloop event loop");
    WaylandSource::new(conn.clone(), event_queue)
        .insert(event_loop.handle())
        .expect("failed to insert WaylandSource");

    if std::env::args().any(|arg| arg == "--preview") {
        app.handle_cmd(
            OverlayCmd::Prepare {
                id: 0,
                pressed_at: neuzot_mouse::right_press::now(),
                dial: neuzot_mouse::settings::current().dial,
            },
            &conn,
        );
        app.handle_cmd(
            OverlayCmd::Show {
                id: 0,
                active_idx: 2,
                recognized: std::time::Instant::now(),
            },
            &conn,
        );
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_secs(5)
            && app.layer_surface.is_some()
            && !shutdown.load(Ordering::Relaxed)
        {
            event_loop
                .dispatch(Some(Duration::from_millis(40)), &mut app)
                .unwrap();
            app.refresh_language(&conn);
        }
        assert!(
            app.visible && app.recognized.is_none(),
            "preview frame missing"
        );
        app.hide(&conn);
        return;
    }
    let (overlay_tx, overlay_rx) = channel::channel::<OverlayCmd>();
    let (native_tx, native_rx) = native_press_channel();

    let (input_handle, registered) =
        match spawn_input_thread(conn.as_fd(), overlay_tx, native_rx, shutdown.clone()) {
            Ok(device) => {
                eprintln!("[neuzot-mouse] input ready");
                device
            }
            Err(e) => {
                eprintln!("[neuzot-mouse] failed to start input grab thread: {e}");
                std::process::exit(1);
            }
        };

    let overlay_conn = conn.clone();
    event_loop
        .handle()
        .insert_source(overlay_rx, move |event, _, app| {
            let channel::Event::Msg(cmd) = event else {
                return;
            };
            let conn = &overlay_conn;
            app.handle_cmd(cmd, conn);
            if let OverlayCmd::Prepare { id, .. } = cmd
                && !app.ready(id)
            {
                let _ = native_tx.send(id);
            }
        })
        .expect("failed to register gesture notifications");

    let mut last_check = std::time::Instant::now();
    while !shutdown.load(Ordering::Relaxed) {
        app.refresh_language(&conn);
        if last_check.elapsed() >= Duration::from_secs(1) {
            last_check = std::time::Instant::now();
            settings.reload(Some(&registered));
        }
        if let Err(e) = event_loop.dispatch(Some(Duration::from_millis(100)), &mut app) {
            eprintln!("[neuzot-mouse] event loop error: {e}");
            break;
        }
    }

    app.hide(&conn);
    shutdown.store(true, Ordering::Relaxed);
    let _ = input_handle.join();
    eprintln!("[neuzot-mouse] shut down cleanly");
}
