use std::{sync::Arc, time::Duration};

use smithay::{
    backend::{
        drm::DrmDeviceFd,
        egl::EGLDevice,
        input::{
            AbsolutePositionEvent, Axis, ButtonState, Event, InputEvent, KeyboardKeyEvent,
            PointerAxisEvent, PointerButtonEvent,
        },
        renderer::{
            damage::OutputDamageTracker,
            element::{
                surface::{render_elements_from_surface_tree, WaylandSurfaceRenderElement},

            },
            gles::GlesRenderer,
            Color32F, ImportDma,
        },
        winit::{self, WinitEvent},
    },
    desktop::layer_map_for_output,
    input::pointer::{ButtonEvent, CursorImageStatus, MotionEvent},
    reexports::{
        calloop::EventLoop,
        wayland_server::{Display, ListeningSocket},
        winit::{
            platform::pump_events::PumpStatus,
            raw_window_handle::{HasWindowHandle, RawWindowHandle},
        },
    },
    utils::{DeviceFd, Point, Rectangle, Size, Transform, SERIAL_COUNTER},

};
use tracing::{info, warn};

use crate::{
    backend::{
        apply_comp_action, filter_key_action, handle_pointer_axis, handle_pointer_button_grab,
        CompAction, RunOptions,
    },
    blur::DualKawaseBlur,
    fx::SceneFxShaders,
    ipc,
    state::{ClientState, NeuzotCompState},
    xwayland,
};

pub fn run(opts: RunOptions) -> Result<(), Box<dyn std::error::Error>> {
    let mut adapter;
    let mut display: Display<NeuzotCompState> = Display::new()?;
    let dh = display.handle();

    let listener = ListeningSocket::bind_auto("neuzot", 0..16)?;
    let socket_name = listener
        .socket_name()
        .and_then(|s| s.to_str())
        .ok_or("Failed to get Wayland socket name")?
        .to_string();

    let (mut backend, mut winit) = winit::init::<GlesRenderer>()?;
    let init_phys = backend.window_size();
    let initial_size = Size::from((init_phys.w, init_phys.h));

    let mut kawase_blur = match DualKawaseBlur::new(backend.renderer()) {
        Ok(b) => {
            info!("Compiled GLES2 Dual Kawase blur shaders");
            Some(b)
        }
        Err(err) => {
            warn!(%err, "Failed to compile Dual Kawase blur shaders; blur disabled");
            None
        }
    };
    let fx_shaders = match SceneFxShaders::new(backend.renderer()) {
        Ok(fx) => {
            info!("Compiled GLES2 SceneFX shaders (shadows, focus rim, dimming)");
            Some(fx)
        }
        Err(err) => {
            warn!(%err, "Failed to compile SceneFX shaders; falling back to plain rendering");
            None
        }
    };

    let mut xwayland_loop: EventLoop<'static, NeuzotCompState> = EventLoop::try_new()?;
    let mut state = NeuzotCompState::new(
        dh,
        xwayland_loop.handle(),
        socket_name.clone(),
        initial_size,
        opts.layout,
    );

    let dmabuf_formats = backend.renderer().dmabuf_formats();
    let render_node = EGLDevice::device_for_display(backend.renderer().egl_context().display())
        .ok()
        .and_then(|dev| dev.try_get_render_node().ok().flatten());
    state.init_dmabuf(&display.handle(), dmabuf_formats, render_node);
    if let Some(dev_path) = render_node.and_then(|n| n.dev_path()) {
        if let Ok(file) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&dev_path)
        {
            let drm_fd = DrmDeviceFd::new(DeviceFd::from(std::os::unix::io::OwnedFd::from(file)));
            state.init_drm_syncobj(&display.handle(), drm_fd);
        }
    }

    let keyboard = state
        .seat
        .add_keyboard(Default::default(), 300, 35)
        .expect("failed to initialize keyboard");
    let pointer = state.seat.add_pointer();

    // EGL window presentation flips vertically. Keep this transform local
    // to the renderer so Wayland clients see a normal upright output.
    let mut damage_tracker = OutputDamageTracker::new(init_phys, 1.0, Transform::Flipped180);
    let mut ipc_server = ipc::IpcServer::bind(ipc::default_ipc_socket_path())?;

    if let Err(err) = xwayland::spawn_xwayland(xwayland_loop.handle(), &display.handle()) {
        warn!(%err, "Failed to start XWayland (continuing Wayland-only)");
    }

    info!(
        backend = "winit",
        socket = %socket_name,
        ipc = %ipc_server.path().display(),
        layout = state.layout_mode.as_str(),
        decoration = ?state.settings.decoration_mode,
        width = initial_size.w,
        height = initial_size.h,
        "neuzot-comp nested compositor started — run apps with WAYLAND_DISPLAY={}",
        socket_name
    );

    if opts.spawn_kitty {
        state.spawn_terminal();
    }

    let bg_color = Color32F::new(0.045, 0.055, 0.085, 1.0);
    adapter = super::clipboard_adapter::ClipboardAdapter::start(&socket_name);

    let mut callbacks = super::CallbackClock::default();
    let x11_host = backend.window().window_handle().is_ok_and(|handle| {
        matches!(handle.as_raw(), RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_))
    });
    let mut previous_wheel = None;
    loop {
        adapter.reap();
        state.poll_settings_reload();
        ipc_server.poll(&mut state);
        let _ = xwayland_loop.dispatch(Some(Duration::ZERO), &mut state);

        let mut pending_actions: Vec<CompAction> = Vec::new();

        let status = winit.dispatch_new_events(|event| match event {
            WinitEvent::Resized { size, .. } => {
                if size.w > 0 && size.h > 0 {
                    state.update_output_size(Size::from((size.w, size.h)));
                    damage_tracker = OutputDamageTracker::new(size, 1.0, Transform::Flipped180);
                }
            }
            WinitEvent::Input(event) => match event {
                InputEvent::Keyboard { event } => {
                    previous_wheel = None;
                    state.notify_activity();
                    let serial = SERIAL_COUNTER.next_serial();
                    let time = event.time_msec();
                    let key_state = event.state();

                    let action = keyboard.input::<CompAction, _>(
                        &mut state,
                        event.key_code(),
                        key_state,
                        serial,
                        time,
                        |s, modifiers, handle| {
                    if key_state == super::KeyState::Pressed
                        && super::ends_selection(handle.modified_sym(), modifiers)
                    {
                        s.primary_activity.update(false);
                    }
                    if s.overview && !s.locked {
                        if handle.modified_sym() == super::Keysym::Escape {
                            s.overview = false;
                        }
                        return super::FilterResult::Intercept(CompAction::Consumed);
                    }
                            filter_key_action(
                                s.locked,
                                s.shortcuts_inhibited_for_focused(),
                                key_state,
                                modifiers,
                                &handle,
                                &s.keybinds,
                            )
                        },
                    );
                    state.finish_browser_binding(key_state);
                    if let Some(act) = action {
                        pending_actions.push(act);
                    }
                }
                InputEvent::PointerMotionAbsolute { event } => {
                    state.notify_activity();
                    let size = state.output_size;
                    let pos: Point<f64, _> = event.position_transformed(size);
                    state.move_pointer_to(pos);
                    if state.update_interactive_grab() {
                        return;
                    }
                    let serial = SERIAL_COUNTER.next_serial();
                    let under = state.surface_under(pos);
                    pointer.motion(
                        &mut state,
                        under,
                        &MotionEvent {
                            location: pos,
                            serial,
                            time: event.time_msec(),
                        },
                    );
                    pointer.frame(&mut state);
                }
                InputEvent::PointerButton { event } => {
                    previous_wheel = None;
                    state.notify_activity();
                    let serial = SERIAL_COUNTER.next_serial();
                    let super_pressed = keyboard.modifier_state().logo;
                    if handle_pointer_button_grab(
                        &mut state,
                        event.button_code(),
                        event.state(),
                        super_pressed,
                        serial,
                    ) {
                        return;
                    }
                    if event.state() == ButtonState::Pressed {
                        state.focus_surface_at(state.pointer_location, serial);
                    }
                    pointer.button(
                        &mut state,
                        &ButtonEvent {
                            serial,
                            time: event.time_msec(),
                            button: event.button_code(),
                            state: event.state(),
                        },
                    );
                    pointer.frame(&mut state);
                }
                InputEvent::PointerAxis { event } => {
                    state.notify_activity();
                    if x11_host && duplicate_detent(
                        &mut previous_wheel,
                        event.time(),
                        event.amount_v120(Axis::Vertical),
                        event.amount_v120(Axis::Horizontal),
                    ) {
                        return;
                    }
                    handle_pointer_axis(&pointer, &mut state, &event);
                }
                _ => {}
            },
            WinitEvent::CloseRequested => {
                state.should_exit = true;
            }
            _ => {}
        });

        for action in pending_actions {
            apply_comp_action(action, &mut state);
        }

        if state.should_exit {
            info!("Exiting neuzot-comp (winit)");
            return Ok(());
        }

        match status {
            PumpStatus::Continue => (),
            PumpStatus::Exit(_) => return Ok(()),
        }

        while let Some(stream) = listener.accept()? {
            display
                .handle()
                .insert_client(stream, Arc::new(ClientState::default()))?;
        }

        state.remove_dead_windows();
        state.popups.cleanup();
        state.space.refresh();

        backend
            .window()
            .set_cursor_visible(!matches!(state.cursor_status, CursorImageStatus::Hidden));

        let size = backend.window_size();
        if size.w <= 0 || size.h <= 0 {
            display.dispatch_clients(&mut state)?;
            state.finish_destroyed_windows();
            display.flush_clients()?;
            std::thread::sleep(Duration::from_millis(16));
            continue;
        }
        let damage = Rectangle::from_size(size);
        let submit_damage;
        {
            let (renderer, mut framebuffer) = backend.bind()?;
            state.wallpaper.upload(renderer);
            if state.locked {
                use smithay::backend::renderer::{utils::draw_render_elements, Frame, Renderer};
                let elements: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                    if let Some(lock_surf) = state.lock_surface.clone() {
                        render_elements_from_surface_tree(
                            renderer,
                            lock_surf.wl_surface(),
                            (0, 0),
                            1.0,
                            1.0,
                            smithay::backend::renderer::element::Kind::Unspecified,
                        )
                    } else {
                        Vec::new()
                    };
                let mut frame = renderer.render(&mut framebuffer, size, Transform::Flipped180)?;
                frame.clear(Color32F::new(0.0, 0.0, 0.0, 1.0), &[damage])?;
                if !elements.is_empty() {
                    draw_render_elements(&mut frame, 1.0, &elements, &[damage])?;
                }
                let _ = frame.finish()?;
                submit_damage = Some(vec![damage]);
            } else {
                let mut rendered_with_blur = false;
                if !state.overview && state.settings.blur_enabled {
                    if let Some(ref mut blur) = kawase_blur {
                        match blur.render_with_layer_blur(
                            renderer,
                            &mut framebuffer,
                            &state.output,
                            &state.space,
                            state.focused_window(),
                            fx_shaders.as_ref(),
                            &state.settings,
                            size,
                            Transform::Flipped180,
                            bg_color,
                            &state.wallpaper,
                        ) {
                            Ok(used) => rendered_with_blur = used,
                            Err(err) => warn!(%err, "Dual Kawase blur render failed"),
                        }
                    }
                }
                if rendered_with_blur {
                    submit_damage = Some(vec![damage]);
                } else {
                    let mut elements = Vec::new();
                    super::drm::append_desktop(&mut elements, &state, renderer,
                        &state.output, (size.w, size.h).into(), fx_shaders.as_ref());
                    let res = damage_tracker.render_output(
                        renderer, &mut framebuffer, 0, &elements, bg_color,
                    )?;
                    submit_damage = res.damage.filter(|d| !d.is_empty()).cloned();
                }
            }
        }

        let elapsed = state.start_time.elapsed();
        let rate = state.output.current_mode().map_or(0, |mode| mode.refresh);
        let due = callbacks.due(elapsed, submit_damage.is_some(), rate);
        if due && state.locked {
            if let Some(ref lock_surf) = state.lock_surface {
                smithay::desktop::utils::send_frames_surface_tree(
                    lock_surf.wl_surface(),
                    &state.output,
                    elapsed,
                    Some(Duration::ZERO),
                    |_, _| Some(state.output.clone()),
                );
            }
        } else if due {
            for win in state.space.elements_for_output(&state.output) {
                win.send_frame(&state.output, elapsed, Some(Duration::ZERO), |_, _| {
                    Some(state.output.clone())
                });
            }
            {
                let map = layer_map_for_output(&state.output);
                for layer in map.layers() {
                    layer.send_frame(&state.output, elapsed, Some(Duration::ZERO), |_, _| {
                        Some(state.output.clone())
                    });
                }
            }
        }

        if let Some(ref dmg) = submit_damage {
            use smithay::{utils::{Clock, Monotonic}, wayland::presentation::Refresh};
            let mut feedback = super::take_feedback(&state, &state.output);
            backend.submit(Some(dmg))?;
            feedback.presented(
                Clock::<Monotonic>::new().now(), Refresh::Unknown, 0, super::FeedbackKind::empty(),
            );
        }
        display.dispatch_clients(&mut state)?;
        state.finish_destroyed_windows();
        display.flush_clients()?;
        if submit_damage.is_none() {
            std::thread::sleep(Duration::from_millis(4));
        }

        if !state.pending_screencopies.is_empty() {
            let out = state.output.clone();
            crate::screencopy::process_screencopies_offscreen(
                &mut state,
                backend.renderer(),
                &out,
                fx_shaders.as_ref(),
                size,
                bg_color,
            );
            display.flush_clients()?;
        }
    }
}

// Winit on X11 maps a discrete wheel press and release to identical
// axis events. Smithay timestamps delivery, not the original XI2 input.
// Allow for scheduling jitter, and consume at most one matching partner.
// Continuous trackpad motion and partial detents must always pass through.
fn duplicate_detent(
    previous: &mut Option<(u64, f64)>,
    time: u64,
    vertical: Option<f64>,
    horizontal: Option<f64>,
) -> bool {
    let Some(delta) =
        vertical.filter(|d| d.abs() == 120.0 && horizontal.unwrap_or_default() == 0.0)
    else {
        *previous = None;
        return false;
    };
    if previous.is_some_and(|(t, d)| time.wrapping_sub(t) <= 4_000 && d == delta) {
        *previous = None;
        return true;
    }
    *previous = Some((time, delta));
    false
}

#[test]
fn one_wheel_step_per_x11_event_pair() {
    let mut last = None;
    for (time, value, duplicate) in [
        (100, 120., false),
        (100, 120., true),
        (110, 120., false),
        (1862, 120., true),
        (1900, 120., false),
        (6000, 120., false),
        (6001, -120., false),
        (6002, 60., false),
        (6002, 60., false),
    ] {
        assert_eq!(
            duplicate_detent(&mut last, time, Some(value), None),
            duplicate
        );
    }
}
