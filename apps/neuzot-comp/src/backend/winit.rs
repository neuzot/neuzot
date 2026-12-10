use std::{sync::Arc, time::Duration};

use smithay::{
    backend::{
        drm::DrmDeviceFd,
        egl::EGLDevice,
        input::{
            AbsolutePositionEvent, ButtonState, Event, InputEvent, KeyboardKeyEvent,
            PointerButtonEvent,
        },
        renderer::{
            damage::OutputDamageTracker,
            element::surface::{render_elements_from_surface_tree, WaylandSurfaceRenderElement},
            gles::GlesRenderer,
            Color32F, ImportDma,
        },
        winit::{self, WinitEvent},
    },
    desktop::{layer_map_for_output, space::render_output},
    input::pointer::{ButtonEvent, CursorImageStatus, MotionEvent},
    reexports::{
        calloop::EventLoop,
        wayland_server::{Display, ListeningSocket},
        winit::platform::pump_events::PumpStatus,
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
        if let Ok(file) = std::fs::OpenOptions::new().read(true).write(true).open(&dev_path) {
            let drm_fd = DrmDeviceFd::new(DeviceFd::from(std::os::unix::io::OwnedFd::from(file)));
            state.init_drm_syncobj(&display.handle(), drm_fd);
        }
    }

    let keyboard = state
        .seat
        .add_keyboard(Default::default(), 300, 35)
        .expect("failed to initialize keyboard");
    let pointer = state.seat.add_pointer();

    let mut damage_tracker = OutputDamageTracker::from_output(&state.output);
    let ipc_server = ipc::IpcServer::bind(ipc::default_ipc_socket_path())?;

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
    let mut clients = Vec::new();

    loop {
        state.poll_settings_reload();
        ipc_server.poll(&mut state);
        let _ = xwayland_loop.dispatch(Some(Duration::ZERO), &mut state);

        let mut pending_actions: Vec<CompAction> = Vec::new();

        let status = winit.dispatch_new_events(|event| match event {
            WinitEvent::Resized { size, .. } => {
                state.update_output_size(Size::from((size.w, size.h)));
            }
            WinitEvent::Input(event) => match event {
                InputEvent::Keyboard { event } => {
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
                    if let Some(act) = action {
                        pending_actions.push(act);
                    }
                }
                InputEvent::PointerMotionAbsolute { event } => {
                    state.notify_activity();
                    let size = state.output_size;
                    let pos: Point<f64, _> = event.position_transformed(size);
                    state.pointer_location = pos;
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
            let client = display
                .handle()
                .insert_client(stream, Arc::new(ClientState::default()))?;
            clients.push(client);
        }

        state.remove_dead_windows();
        state.popups.cleanup();
        state.space.refresh();

        backend
            .window()
            .set_cursor_visible(!matches!(state.cursor_status, CursorImageStatus::Hidden));

        let size = backend.window_size();
        let damage = Rectangle::from_size(size);
        let mut submit_damage: Option<Vec<Rectangle<i32, smithay::utils::Physical>>> = None;
        {
            let (renderer, mut framebuffer) = backend.bind()?;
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
                if state.settings.blur_enabled {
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
                        ) {
                            Ok(used) => rendered_with_blur = used,
                            Err(err) => warn!(%err, "Dual Kawase blur render failed"),
                        }
                    }
                }
                if rendered_with_blur {
                    submit_damage = Some(vec![damage]);
                } else if let Some(ref fx) = fx_shaders {
                    use smithay::backend::renderer::{utils::draw_render_elements, Frame, Renderer};
                    let fx_elements = fx.collect_window_elements(
                        renderer,
                        &state.space,
                        state.focused_window(),
                        &state.settings,
                    );
                    let mut frame =
                        renderer.render(&mut framebuffer, size, Transform::Flipped180)?;
                    frame.clear(bg_color, &[damage])?;
                    draw_render_elements(&mut frame, 1.0, &fx_elements, &[damage])?;
                    let _ = frame.finish()?;
                    submit_damage = Some(vec![damage]);
                } else if let Ok(res) = render_output::<
                    _,
                    smithay::desktop::space::SpaceRenderElements<
                        GlesRenderer,
                        WaylandSurfaceRenderElement<GlesRenderer>,
                    >,
                    _,
                    _,
                >(
                    &state.output,
                    renderer,
                    &mut framebuffer,
                    1.0,
                    0,
                    [&state.space],
                    &[],
                    &mut damage_tracker,
                    bg_color,
                ) {
                    if let Some(dmg) = res.damage {
                        if !dmg.is_empty() {
                            submit_damage = Some(dmg.clone());
                        }
                    }
                }
            }
        }

        let elapsed = state.start_time.elapsed();
        if state.locked {
            if let Some(ref lock_surf) = state.lock_surface {
                smithay::desktop::utils::send_frames_surface_tree(
                    lock_surf.wl_surface(),
                    &state.output,
                    elapsed,
                    Some(Duration::ZERO),
                    |_, _| Some(state.output.clone()),
                );
            }
        } else {
            for win in state.space.elements() {
                win.send_frame(
                    &state.output,
                    elapsed,
                    Some(Duration::ZERO),
                    |_, _| Some(state.output.clone()),
                );
            }
            {
                let map = layer_map_for_output(&state.output);
                for layer in map.layers() {
                    layer.send_frame(
                        &state.output,
                        elapsed,
                        Some(Duration::ZERO),
                        |_, _| Some(state.output.clone()),
                    );
                }
            }
        }

        display.dispatch_clients(&mut state)?;
        display.flush_clients()?;
        if let Some(dmg) = submit_damage {
            backend.submit(Some(&dmg))?;
        } else {
            std::thread::sleep(Duration::from_millis(4));
        }

        if !state.pending_screencopies.is_empty() {
            let out = state.output.clone();
            crate::screencopy::process_screencopies_offscreen(
                &mut state,
                backend.renderer(),
                &out,
                size,
                bg_color,
            );
            display.flush_clients()?;
        }
    }
}
