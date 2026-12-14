use smithay_client_toolkit::reexports::calloop::channel;
use std::os::fd::AsFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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
use neuzot_mouse::context::IconCache;
use neuzot_mouse::input::{
    OverlayCmd, native_press_channel, setup_signal_handlers, spawn_input_thread,
};
use neuzot_mouse::math::GUI_SIZE;
use neuzot_mouse::overlay::OverlayApp;
use neuzot_mouse::render::{DialRenderer, PreBufferCache};

fn main() {
    neuzot_mouse::settings::reload();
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
    // Avoid creating a Vulkan swapchain for each short-lived layer surface.
    let gpu = std::env::var_os("NEUZOT_MOUSE_VULKAN")
        .filter(|v| v == "1")
        .and_then(|_| {
            neuzot_mouse::gpu::DialGpu::new()
                .map_err(|e| {
                    eprintln!("[neuzot-mouse] GPU unavailable: {e}, using SHM");
                })
                .ok()
        });
    if gpu.is_none() {
        prebuffer.warm_defaults(&mut renderer);
    }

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
        visible: false,
        recognized: None,
        active_idx: -1,
        context: None,
        renderer,
        gpu,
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

    if std::env::args().any(|arg| arg == "--preview") {
        app.handle_cmd(
            OverlayCmd::Prepare {
                pressed_at: neuzot_mouse::drawer::now(),
            },
            &conn,
        );
        app.handle_cmd(
            OverlayCmd::Show {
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

    let input_handle =
        match spawn_input_thread(conn.as_fd(), overlay_tx, native_rx, shutdown.clone()) {
            Ok(h) => {
                eprintln!("[neuzot-mouse] started (Ping Dial daemon active)");
                Some(h)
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
            let target = app
                .context
                .as_ref()
                .map(|ctx| (ctx.category, ctx.window_id));
            app.handle_cmd(cmd, conn);
            match cmd {
                OverlayCmd::Prepare { pressed_at }
                    if !app.context.as_ref().is_some_and(|ctx| ctx.supports_dial()) =>
                {
                    app.hide(conn);
                    let _ = native_tx.send(pressed_at);
                }
                OverlayCmd::ExecuteAndHide { active_idx } => {
                    if let Some((cat, id)) = target
                        && let Some(slot) = slots_for_category(cat).get(active_idx as usize)
                    {
                        execute_action(slot.kind, id);
                    }
                }
                _ => {}
            }
        })
        .expect("failed to register gesture notifications");

    let mut last_check = std::time::Instant::now();
    while !shutdown.load(Ordering::Relaxed) {
        app.refresh_language(&conn);
        if app.layer_surface.is_none() && last_check.elapsed() >= Duration::from_secs(1) {
            last_check = std::time::Instant::now();
            if neuzot_mouse::settings::reload() {
                app.prebuffer = PreBufferCache::new();
                if let Some(gpu) = app.gpu.as_mut() {
                    gpu.invalidate();
                }
            }
        }
        if let Err(e) = event_loop.dispatch(Some(Duration::from_millis(100)), &mut app) {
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
