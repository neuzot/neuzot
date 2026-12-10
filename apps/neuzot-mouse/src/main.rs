use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use smithay_client_toolkit::{
    compositor::CompositorState,
    output::OutputState,
    reexports::{calloop::EventLoop, calloop_wayland_source::WaylandSource},
    registry::RegistryState,
    shell::wlr_layer::LayerShell,
    shm::{Shm, slot::SlotPool},
};
use wayland_client::{Connection, globals::registry_queue_init};

use neuzot_mouse::actions::{execute_action, slots_for_category};
use neuzot_mouse::context::{AppCategory, IconCache};
use neuzot_mouse::input::{
    OverlayCmd, create_uinput_channel, setup_signal_handlers, spawn_input_thread,
};
use neuzot_mouse::math::GUI_SIZE;
use neuzot_mouse::overlay::OverlayApp;
use neuzot_mouse::render::{DialRenderer, PreBufferCache};

fn main() {
    let shutdown = Arc::new(AtomicBool::new(false));
    if let Err(e) = setup_signal_handlers(shutdown.clone()) {
        eprintln!("[neuzot-mouse] failed to register signal handlers: {e}");
    }

    let conn = Connection::connect_to_env().expect("failed to connect to Wayland display");
    let (globals, mut event_queue) =
        registry_queue_init::<OverlayApp>(&conn).expect("failed to init Wayland registry");
    let qh = event_queue.handle();

    let compositor_state = CompositorState::bind(&globals, &qh).expect("wl_compositor unavailable");
    let layer_shell = LayerShell::bind(&globals, &qh).expect("zwlr_layer_shell_v1 unavailable");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm unavailable");
    let pool = SlotPool::new((GUI_SIZE * GUI_SIZE * 4 * 2) as usize, &shm)
        .expect("failed to create SHM SlotPool");

    let mut renderer = DialRenderer::new();
    let mut prebuffer = PreBufferCache::new();
    prebuffer.warm_defaults(&mut renderer);

    let mut app = OverlayApp {
        registry_state: RegistryState::new(&globals),
        compositor_state,
        output_state: OutputState::new(&globals, &qh),
        layer_shell,
        shm,
        pool,
        qh,
        layer_surface: None,
        configured: false,
        active_idx: -1,
        context: None,
        renderer,
        prebuffer,
        icon_cache: IconCache::new(),
    };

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

    let (overlay_tx, overlay_rx) = mpsc::channel::<OverlayCmd>();
    let (uinput_tx, uinput_rx) = create_uinput_channel();

    let input_handle = match spawn_input_thread(overlay_tx, uinput_rx, shutdown.clone()) {
        Ok(h) => {
            eprintln!("[neuzot-mouse] started (Ping Dial daemon active)");
            Some(h)
        }
        Err(e) => {
            eprintln!("[neuzot-mouse] failed to start input grab thread: {e}");
            std::process::exit(1);
        }
    };

    while !shutdown.load(Ordering::Relaxed) {
        while let Ok(cmd) = overlay_rx.try_recv() {
            if let OverlayCmd::ExecuteAndHide { active_idx } = &cmd {
                let cat = app
                    .context
                    .as_ref()
                    .map(|c| c.category)
                    .unwrap_or(AppCategory::General);
                let idx = *active_idx;
                app.handle_cmd(cmd, &conn);
                if idx >= 0 && (idx as usize) < 8 {
                    let slots = slots_for_category(cat);
                    execute_action(slots[idx as usize].kind, &uinput_tx);
                }
            } else {
                app.handle_cmd(cmd, &conn);
            }
        }
        if let Err(e) = event_loop.dispatch(Some(Duration::from_millis(16)), &mut app) {
            eprintln!("[neuzot-mouse] event loop error: {e}");
            break;
        }
    }

    app.hide(&conn);
    shutdown.store(true, Ordering::Relaxed);
    if let Some(h) = input_handle {
        let _ = h.join();
    }
    eprintln!("[neuzot-mouse] shut down cleanly");
}
