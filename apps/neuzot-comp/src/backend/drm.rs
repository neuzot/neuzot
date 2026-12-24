mod pointer_settings;

use std::{
    collections::{BTreeSet, HashMap},
    time::{Duration, Instant},
};

use smithay::{
    backend::{
        allocator::{
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
            Fourcc as DrmFourcc,
        },
        drm::{
            compositor::{DrmCompositor, FrameFlags},
            exporter::gbm::GbmFramebufferExporter,
            DrmDevice, DrmDeviceFd, DrmEvent,
        },
        egl::{EGLContext, EGLDevice, EGLDisplay},
        input::{
            AbsolutePositionEvent, ButtonState, Event, InputEvent, KeyboardKeyEvent,
            PointerButtonEvent, PointerMotionEvent,
        },
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{
            element::{
                memory::MemoryRenderBufferRenderElement,
                surface::{render_elements_from_surface_tree, WaylandSurfaceRenderElement},
                Kind,
            },
            gles::GlesRenderer,
            Color32F, ImportDma,
        },
        session::{libseat::LibSeatSession, Event as SessionEvent, Session},
        udev::{self, UdevBackend, UdevEvent},
    },
    desktop::{
        layer_map_for_output,
        space::{space_render_elements, SpaceRenderElements},
    },
    input::pointer::{
        CursorImageStatus, CursorImageSurfaceData, MotionEvent, RelativeMotionEvent,
    },
    output::{Mode as OutputMode, Output, PhysicalProperties, Subpixel},
    reexports::{
        calloop::{
            timer::{TimeoutAction, Timer},
            EventLoop,
        },
        drm::control::{connector, crtc, Device as ControlDevice, ModeFlags, ModeTypeFlags},
        input::{Device as LibinputDevice, Libinput},
        rustix::fs::OFlags,
        wayland_server::{backend::GlobalId, Display, ListeningSocket},
    },
    utils::{DeviceFd, Logical, Point, Rectangle, Size, Transform, SERIAL_COUNTER},
    wayland::pointer_constraints::{with_pointer_constraint, PointerConstraint},
};
use tracing::{error, info, warn};

use crate::{
    backend::{
        apply_comp_action, filter_key_action, handle_pointer_axis, handle_pointer_button,
        CompAction, RunOptions,
    },
    ipc,
    state::NeuzotCompState,
    xwayland,
};

type CompDrmCompositor =
    DrmCompositor<GbmAllocator<DrmDeviceFd>, GbmFramebufferExporter<DrmDeviceFd>, super::OutputPresentationFeedback, DrmDeviceFd>;

struct DrmOutputSurface {
    connector: connector::Handle,
    name: String,
    output: Output,
    _global: GlobalId,
    compositor: CompDrmCompositor,
    size: Size<i32, Logical>,
    callbacks: super::CallbackClock,
    waiting_vblank: bool,
    queued_at: Option<Instant>,
}

struct DrmRuntime {
    state: NeuzotCompState,
    display: Display<NeuzotCompState>,
    listener: ListeningSocket,
    ipc_server: ipc::IpcServer,
    xwayland_loop: EventLoop<'static, NeuzotCompState>,
    session: LibSeatSession,
    libinput: Libinput,
    pointer_devices: pointer_settings::PointerDevices,
    device_buttons: HashMap<LibinputDevice, BTreeSet<u32>>,
    drm_device: DrmDevice,
    gbm: GbmDevice<DrmDeviceFd>,
    renderer: GlesRenderer,
    fx: Option<crate::fx::SceneFxShaders>,
    surfaces: HashMap<crtc::Handle, DrmOutputSurface>,
    total_bounds: Size<i32, Logical>,
    paused: bool,
}

smithay::backend::renderer::element::render_elements! {
    pub DrmRenderElement<=GlesRenderer>;
    Space=SpaceRenderElements<GlesRenderer, WaylandSurfaceRenderElement<GlesRenderer>>,
    Preview=crate::overview::Preview,
    Fx=crate::fx::FxRenderElement,
    Wallpaper=crate::wallpaper::Background,
    Cursor=MemoryRenderBufferRenderElement<GlesRenderer>,
    CursorSurface=WaylandSurfaceRenderElement<GlesRenderer>,
}

// Front to back, shared by both display backends and offscreen captures.
pub(crate) fn append_desktop(
    elements: &mut Vec<DrmRenderElement>,
    state: &NeuzotCompState,
    renderer: &mut GlesRenderer,
    output: &Output,
    size: Size<i32, Logical>,
    fx: Option<&crate::fx::SceneFxShaders>,
) {
    if state.overview {
        elements.extend(state.previews(renderer).into_iter().map(DrmRenderElement::Preview));
    } else if let Some(fx) = fx.filter(|_| output == &state.output) {
        elements.extend(fx.scene(renderer, state).into_iter().map(DrmRenderElement::Fx));
    } else {
        let space = space_render_elements(renderer, [&state.space], output, 1.0).unwrap_or_default();
        elements.extend(space.into_iter().map(DrmRenderElement::Space));
    }
    elements.extend(state.wallpaper.element(size).map(DrmRenderElement::Wallpaper));
}

pub(crate) fn cursor_elements(
    state: &NeuzotCompState,
    renderer: &mut GlesRenderer,
    output: &Output,
) -> Vec<DrmRenderElement> {
    let Some(geo) = state.space.output_geometry(output) else {
        return Vec::new();
    };
    let pos = state.pointer_location.to_i32_floor();
    if !geo.contains(pos) || state.locked {
        return Vec::new();
    }
    let local = pos - geo.loc;
    match &state.cursor_status {
        CursorImageStatus::Hidden => Vec::new(),
        CursorImageStatus::Surface(surface) => {
            let hotspot = smithay::wayland::compositor::with_states(surface, |states| {
                states
                    .data_map
                    .get::<CursorImageSurfaceData>()
                    .and_then(|data| data.lock().ok().map(|attr| attr.hotspot))
                    .unwrap_or_default()
            });
            let elements: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                render_elements_from_surface_tree(
                    renderer,
                    surface,
                    (local - hotspot).to_physical(1),
                    1.0,
                    1.0,
                    Kind::Cursor,
                );
            elements
                .into_iter()
                .map(DrmRenderElement::CursorSurface)
                .collect()
        }
        CursorImageStatus::Named(icon) => super::cursor::with_sprite(*icon, |sprite| {
            let pos = (local - Point::from(sprite.hot)).to_physical(1).to_f64();
            MemoryRenderBufferRenderElement::from_buffer(
                renderer, pos, &sprite.buffer, None, None, None, Kind::Cursor,
            )
            .inspect_err(|err| warn!(?err, "Cursor texture import failed"))
            .map(DrmRenderElement::Cursor)
            .into_iter()
            .collect()
        }),
    }
}

fn mode_rank(size: (u16, u16), hz: u32, interlaced: bool, preferred: bool) -> (bool, u32, u32, bool) {
    (!interlaced, u32::from(size.0) * u32::from(size.1), hz, preferred)
}

fn refresh_mhz(hz: u32) -> i32 {
    if hz == 0 {
        60_000
    } else {
        (hz as i32).saturating_mul(1000)
    }
}

// All outputs are currently arranged left to right. Crossing into a
// shorter display must not leave the pointer in a hole below it.
fn clamp_pointer(
    pos: Point<f64, Logical>,
    bounds: Size<i32, Logical>,
    outputs: impl Iterator<Item = Rectangle<i32, Logical>>,
) -> Point<f64, Logical> {
    let x = pos.x.clamp(0.0, f64::from((bounds.w - 1).max(0)));
    let y = outputs
        .filter(|r| r.size.h > 0)
        .find(|r| x >= f64::from(r.loc.x) && x < f64::from(r.loc.x + r.size.w))
        .map(|r| {
            pos.y
                .clamp(f64::from(r.loc.y), f64::from(r.loc.y + r.size.h - 1))
        })
        .unwrap_or(0.0);
    (x, y).into()
}

impl DrmRuntime {
    fn pointer_on_output(&self, pos: Point<f64, Logical>) -> Point<f64, Logical> {
        clamp_pointer(
            pos,
            self.total_bounds,
            self.state
                .space
                .outputs()
                .filter_map(|o| self.state.space.output_geometry(o)),
        )
    }

    /// Arrange all active outputs left-to-right in the same logical space.
    fn scan_connectors(&mut self) {
        let Ok(res_handles) = self.drm_device.resource_handles() else {
            warn!("Failed to query DRM resource handles");
            return;
        };

        // 1. Detect disconnected monitors and remove them.
        let mut disconnected_crtcs = Vec::new();
        for (&crtc_handle, surf) in &self.surfaces {
            let still_connected = self
                .drm_device
                .get_connector(surf.connector, true)
                .map(|c| c.state() == connector::State::Connected)
                .unwrap_or(false);
            if !still_connected {
                disconnected_crtcs.push(crtc_handle);
            }
        }
        for crtc_handle in disconnected_crtcs {
            if let Some(removed) = self.surfaces.remove(&crtc_handle) {
                info!(output = %removed.name, "DRM output disconnected");
                crate::screencopy::fail_output(&mut self.state, &removed.output);
                self.state.space.unmap_output(&removed.output);
                self.display
                    .handle()
                    .remove_global::<NeuzotCompState>(removed._global);
            }
        }

        // 2. Discover newly connected monitors and bind free CRTCs.
        let color_formats = [DrmFourcc::Argb8888, DrmFourcc::Xrgb8888];
        let renderer_formats = self.renderer.dmabuf_formats();

        for &conn_handle in res_handles.connectors() {
            if self.surfaces.values().any(|s| s.connector == conn_handle) {
                continue;
            }
            let Ok(conn) = self.drm_device.get_connector(conn_handle, true) else {
                continue;
            };
            if conn.state() != connector::State::Connected {
                continue;
            }
            let mut free_crtc = None;
            for &enc_handle in conn.encoders() {
                if let Ok(enc) = self.drm_device.get_encoder(enc_handle) {
                    for crtc_cand in res_handles.filter_crtcs(enc.possible_crtcs()) {
                        if !self.surfaces.contains_key(&crtc_cand) {
                            free_crtc = Some(crtc_cand);
                            break;
                        }
                    }
                }
                if free_crtc.is_some() {
                    break;
                }
            }
            let Some(crtc_handle) = free_crtc else {
                warn!(connector = ?conn_handle, "No free CRTC available for connected output");
                continue;
            };

            let name = format!("{}-{}", conn.interface().as_str(), conn.interface_id());
            let mut modes = conn.modes().to_vec();
            modes.sort_by_key(|m| {
                std::cmp::Reverse(mode_rank(
                    m.size(),
                    m.vrefresh(),
                    m.flags().contains(ModeFlags::INTERLACE),
                    m.mode_type().contains(ModeTypeFlags::PREFERRED),
                ))
            });
            // A listed timing can still fail the DRM plane or bandwidth checks.
            for &drm_mode in &modes {
                let (mode_w, mode_h) = drm_mode.size();
                let mode_size = Size::from((mode_w as i32, mode_h as i32));
                let mode_refresh_mhz = refresh_mhz(drm_mode.vrefresh());
                let (phys_w, phys_h) = conn.size().unwrap_or((0, 0));

                let output = Output::new(
                    name.clone(),
                    PhysicalProperties {
                        size: (phys_w as i32, phys_h as i32).into(),
                        subpixel: Subpixel::Unknown,
                        make: "Neuzot".into(),
                        model: name.clone(),
                    },
                );
                let out_mode = OutputMode {
                    size: (mode_size.w, mode_size.h).into(),
                    refresh: mode_refresh_mhz,
                };
                for m in &modes {
                    let (w, h) = m.size();
                    output.add_mode(OutputMode {
                        size: (w as i32, h as i32).into(),
                        refresh: refresh_mhz(m.vrefresh()),
                    });
                }
                output.change_current_state(
                    Some(out_mode),
                    Some(Transform::Normal),
                    None,
                    Some((0, 0).into()),
                );
                let preferred_mode = modes
                    .iter()
                    .find(|m| m.mode_type().contains(ModeTypeFlags::PREFERRED))
                    .map(|m| {
                        let (w, h) = m.size();
                        OutputMode {
                            size: (w as i32, h as i32).into(),
                            refresh: refresh_mhz(m.vrefresh()),
                        }
                    })
                    .unwrap_or(out_mode);
                output.set_preferred(preferred_mode);
                let global = output.create_global::<NeuzotCompState>(&self.display.handle());

                let drm_surface =
                    match self
                        .drm_device
                        .create_surface(crtc_handle, drm_mode, &[conn_handle])
                    {
                        Ok(s) => s,
                        Err(err) => {
                            warn!(%name, %err, "Failed to create DRM surface");
                            self.display
                                .handle()
                                .remove_global::<NeuzotCompState>(global);
                            continue;
                        }
                    };

                let allocator = GbmAllocator::new(
                    self.gbm.clone(),
                    GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT,
                );
                let exporter = GbmFramebufferExporter::new(self.gbm.clone(), None);
                let compositor = match DrmCompositor::new(
                    &output,
                    drm_surface,
                    None,
                    allocator,
                    exporter,
                    color_formats,
                    renderer_formats.clone(),
                    self.drm_device.cursor_size(),
                    Some(self.gbm.clone()),
                ) {
                    Ok(c) => c,
                    Err(err) => {
                        warn!(%name, ?err, "Failed to create DrmCompositor");
                        self.display
                            .handle()
                            .remove_global::<NeuzotCompState>(global);
                        continue;
                    }
                };

                info!(
                    output = %name,
                    crtc = ?crtc_handle,
                    width = mode_size.w,
                    height = mode_size.h,
                    refresh_hz = drm_mode.vrefresh(),
                    "Connected DRM/KMS output"
                );

                self.surfaces.insert(
                    crtc_handle,
                    DrmOutputSurface {
                        connector: conn_handle,
                        name: name.clone(),
                        output,
                        _global: global,
                        compositor,
                        size: mode_size,
                        callbacks: Default::default(),
                        waiting_vblank: false,
                        queued_at: None,
                    },
                );
                break;
            }
        }

        // 3. Arrange all connected outputs left-to-right deterministically by name.
        let mut order: Vec<(String, crtc::Handle)> = self
            .surfaces
            .iter()
            .map(|(&c, s)| (s.name.clone(), c))
            .collect();
        order.sort_by(|a, b| a.0.cmp(&b.0));

        let mut cur_x = 0i32;
        let mut max_h = 0i32;
        let mut primary: Option<(Output, Size<i32, Logical>)> = None;

        for (_, crtc_handle) in order {
            if let Some(surf) = self.surfaces.get(&crtc_handle) {
                let loc = Point::from((cur_x, 0));
                surf.output
                    .change_current_state(None, None, None, Some(loc));
                self.state.space.map_output(&surf.output, loc);
                if primary.is_none() {
                    primary = Some((surf.output.clone(), surf.size));
                }
                cur_x += surf.size.w;
                max_h = max_h.max(surf.size.h);
            }
        }

        self.total_bounds = Size::from((cur_x.max(1), max_h.max(1)));
        self.state.pointer_location = self.pointer_on_output(self.state.pointer_location);
        if let Some((prim_out, prim_size)) = primary {
            self.state.output = prim_out;
            self.state.output_size = prim_size;
            self.state.arrange_layers();
            self.state.retile();
        }
    }

    fn render_and_present(&mut self) {
        if self.paused {
            return;
        }

        self.state.wallpaper.upload(&mut self.renderer);
        let bg_color = if self.state.locked {
            Color32F::new(0.0, 0.0, 0.0, 1.0)
        } else {
            Color32F::new(0.045, 0.055, 0.085, 1.0)
        };

        let elapsed = self.state.start_time.elapsed();

        for surf in self.surfaces.values_mut() {
            if surf.waiting_vblank {
                // Guard against a lost page-flip event: without this the output
                // freezes forever (no more frames until the next VT switch).
                if surf
                    .queued_at
                    .is_some_and(|at| at.elapsed() > Duration::from_millis(100))
                {
                    warn!(
                        output = %surf.name,
                        "DRM vblank timeout — unblocking output and forcing a redraw"
                    );
                    let _ = surf.compositor.frame_submitted();
                    surf.waiting_vblank = false;
                    surf.queued_at = None;
                } else {
                    continue;
                }
            }

            let render_result = if self.state.locked {
                let elements: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                    if let Some(lock_surf) = self.state.lock_surface.clone() {
                        render_elements_from_surface_tree(
                            &mut self.renderer,
                            lock_surf.wl_surface(),
                            (0, 0),
                            1.0,
                            1.0,
                            Kind::Unspecified,
                        )
                    } else {
                        Vec::new()
                    };
                surf.compositor
                    .render_frame(&mut self.renderer, &elements, bg_color, FrameFlags::empty())
                    .map(|r| !r.is_empty)
            } else {
                let mut elements = cursor_elements(
                    &self.state,
                    &mut self.renderer,
                    &surf.output,
                );
                append_desktop(&mut elements, &self.state, &mut self.renderer,
                    &surf.output, surf.size, self.fx.as_ref());
                surf.compositor
                    .render_frame(&mut self.renderer, &elements, bg_color, FrameFlags::empty())
                    .map(|r| !r.is_empty)
            };

            let mut presented = false;
            match render_result {
                Ok(rendered) => {
                    if rendered {
                        let feedback = super::take_feedback(&self.state, &surf.output);
                        if let Err(err) = surf.compositor.queue_frame(feedback) {
                            warn!(output = %surf.name, %err, "DRM queue_frame failed");
                        } else {
                            surf.waiting_vblank = true;
                            surf.queued_at = Some(Instant::now());
                            presented = true;
                        }
                    }
                }
                Err(err) => {
                    warn!(output = %surf.name, ?err, "DRM render_frame failed");
                }
            }

            if !self.state.pending_screencopies.is_empty() {
                crate::screencopy::process_screencopies_offscreen(
                    &mut self.state,
                    &mut self.renderer,
                    &surf.output,
                    self.fx.as_ref(),
                    Size::from((surf.size.w, surf.size.h)),
                    bg_color,
                );
            }

            let rate = surf.output.current_mode().map_or(0, |mode| mode.refresh);
            if !surf.callbacks.due(elapsed, presented, rate) {
                continue;
            }

            if self.state.locked {
                if let Some(ref lock_surf) = self.state.lock_surface {
                    smithay::desktop::utils::send_frames_surface_tree(
                        lock_surf.wl_surface(),
                        &surf.output,
                        elapsed,
                        Some(Duration::ZERO),
                        |_, _| Some(surf.output.clone()),
                    );
                }
            } else {
                for win in self.state.space.elements_for_output(&surf.output) {
                    win.send_frame(&surf.output, elapsed, Some(Duration::ZERO), |_, _| {
                        Some(surf.output.clone())
                    });
                }
                let map = layer_map_for_output(&surf.output);
                for layer in map.layers() {
                    layer.send_frame(&surf.output, elapsed, Some(Duration::ZERO), |_, _| {
                        Some(surf.output.clone())
                    });
                }
            }
        }
    }
}

pub fn run(opts: RunOptions) -> Result<(), Box<dyn std::error::Error>> {
    let mut event_loop: EventLoop<'static, DrmRuntime> = EventLoop::try_new()?;
    let loop_handle = event_loop.handle();
    let loop_signal = event_loop.get_signal();

    let (mut session, session_notifier) = LibSeatSession::new()?;
    let seat_name = session.seat();
    info!(seat = %seat_name, "Initialized libseat session");

    let gpu_path = udev::primary_gpu(&seat_name)?
        .ok_or_else(|| format!("No primary DRM GPU found on seat '{seat_name}'"))?;
    info!(gpu = %gpu_path.display(), "Selected primary DRM GPU");

    let raw_fd = session.open(
        &gpu_path,
        OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK,
    )?;
    let drm_fd = DrmDeviceFd::new(DeviceFd::from(raw_fd));

    let (drm_device, drm_notifier) = DrmDevice::new(drm_fd.clone(), true)?;
    let gbm = GbmDevice::new(drm_fd.clone())?;
    let egl_display = unsafe { EGLDisplay::new(gbm.clone())? };
    let egl_context = EGLContext::new(&egl_display)?;
    let mut renderer = unsafe { GlesRenderer::new(egl_context)? };
    let fx = crate::fx::SceneFxShaders::new(&mut renderer)
        .inspect_err(|err| warn!(%err, "Window effects unavailable")).ok();

    let display: Display<NeuzotCompState> = Display::new()?;
    let dh = display.handle();

    let listener = ListeningSocket::bind_auto("neuzot", 0..16)?;
    let socket_name = listener
        .socket_name()
        .and_then(|s| s.to_str())
        .ok_or("Failed to get Wayland socket name")?
        .to_string();

    let xwayland_loop: EventLoop<'static, NeuzotCompState> = EventLoop::try_new()?;
    let mut state = NeuzotCompState::new(
        dh,
        xwayland_loop.handle(),
        socket_name.clone(),
        Size::from((1280, 800)),
        opts.layout,
    );
    let render_node = EGLDevice::device_for_display(renderer.egl_context().display())
        .ok()
        .and_then(|dev| dev.try_get_render_node().ok().flatten());
    state.init_dmabuf(&display.handle(), renderer.dmabuf_formats(), render_node);
    state.init_drm_syncobj(&display.handle(), drm_fd.clone());
    // Remove placeholder nested output before scanning real DRM connectors.
    let placeholder_out = state.output.clone();
    state.space.unmap_output(&placeholder_out);
    // Drop the placeholder's wl_output global as well: leaving it advertised makes
    // screenshot clients (grim) queue a screencopy frame for a 1280x800 output that
    // is never rendered, so they hang forever waiting for `ready`.
    display
        .handle()
        .remove_global::<NeuzotCompState>(state.output_global.clone());

    let keyboard = state
        .seat
        .add_keyboard(Default::default(), 300, 35)
        .expect("failed to initialize keyboard");
    let pointer = state.seat.add_pointer();

    let mut libinput =
        Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(session.clone().into());
    libinput
        .udev_assign_seat(&seat_name)
        .map_err(|_| format!("Failed to assign libinput seat '{seat_name}'"))?;
    let libinput_backend = LibinputInputBackend::new(libinput.clone());

    let udev_backend = UdevBackend::new(&seat_name)?;
    let ipc_server = ipc::IpcServer::bind(ipc::default_ipc_socket_path())?;

    if let Err(err) = xwayland::spawn_xwayland(xwayland_loop.handle(), &display.handle()) {
        warn!(%err, "Failed to start XWayland (continuing Wayland-only)");
    }

    let mut runtime = DrmRuntime {
        state,
        display,
        listener,
        ipc_server,
        xwayland_loop,
        session,
        libinput,
        pointer_devices: pointer_settings::PointerDevices::default(),
        device_buttons: HashMap::new(),
        drm_device,
        gbm,
        fx,
        renderer,
        surfaces: HashMap::new(),
        total_bounds: Size::from((1280, 800)),
        paused: false,
    };

    runtime.pointer_devices.set(runtime.state.settings.pointer);
    runtime.state.pointer_capabilities = runtime.pointer_devices.capabilities();

    // Initial multi-monitor KMS scan.
    runtime.scan_connectors();
    if runtime.surfaces.is_empty() {
        return Err("No connected DRM/KMS display connectors found".into());
    }

    info!(
        backend = "drm-kms",
        outputs = runtime.surfaces.len(),
        socket = %socket_name,
        ipc = %runtime.ipc_server.path().display(),
        layout = runtime.state.layout_mode.as_str(),
        decoration = ?runtime.state.settings.decoration_mode,
        "neuzot-comp DRM/KMS multi-output compositor started — WAYLAND_DISPLAY={}",
        socket_name
    );

    if opts.spawn_kitty {
        runtime.state.spawn_terminal();
    }

    // 1. udev monitor hotplug events
    loop_handle.insert_source(udev_backend, |event, _, rt| match event {
        UdevEvent::Changed { .. } | UdevEvent::Added { .. } | UdevEvent::Removed { .. } => {
            if !rt.paused {
                info!(?event, "udev DRM hotplug event — rescanning connectors");
                rt.scan_connectors();
                rt.render_and_present();
            }
        }
    })?;

    // 2. libseat pause/resume (VT switching)
    loop_handle.insert_source(session_notifier, |event, _, rt| match event {
        SessionEvent::PauseSession => {
            info!("Pausing DRM/libinput session (VT switched away)");
            rt.paused = true;
            rt.device_buttons.clear();
            rt.state.release_all_pointer_buttons_and_grabs(true);
            rt.libinput.suspend();
            rt.drm_device.pause();
        }
        SessionEvent::ActivateSession => {
            info!("Resuming DRM/libinput session");
            if let Err(err) = rt.libinput.resume() {
                error!(?err, "Failed to resume libinput");
            }
            if let Err(err) = rt.drm_device.activate(true) {
                error!(%err, "Failed to reactivate DRM device");
            }
            for surf in rt.surfaces.values_mut() {
                if let Err(err) = surf.compositor.reset_state() {
                    warn!(output = %surf.name, %err, "DRM compositor reset_state failed");
                }
                surf.waiting_vblank = false;
                surf.queued_at = None;
            }
            rt.paused = false;
            rt.scan_connectors();
            rt.render_and_present();
        }
    })?;

    // 3. Per-CRTC DRM VBlank notifications
    loop_handle.insert_source(drm_notifier, |event, metadata, rt| match event {
        DrmEvent::VBlank(crtc_handle) => {
            if let Some(surf) = rt.surfaces.get_mut(&crtc_handle) {
                use smithay::{
                    backend::drm::DrmEventTime,
                    utils::{Clock, Monotonic, Time},
                    wayland::presentation::Refresh,
                };
                match surf.compositor.frame_submitted() {
                    Ok(Some(mut feedback)) => {
                        let mut flags = super::FeedbackKind::Vsync;
                        let time = match metadata.as_ref().map(|m| m.time) {
                            Some(DrmEventTime::Monotonic(t)) => {
                                flags |= super::FeedbackKind::HwClock;
                                Time::<Monotonic>::from(t)
                            }
                            _ => Clock::<Monotonic>::new().now(),
                        };
                        let seq = metadata.as_ref().map_or(0, |m| u64::from(m.sequence));
                        let refresh = surf.output.current_mode().filter(|m| m.refresh > 0)
                            .map_or(Refresh::Unknown, |m| {
                                Refresh::fixed(Duration::from_nanos(1_000_000_000_000 / m.refresh as u64))
                            });
                        feedback.presented(time, refresh, seq, flags);
                    }
                    Ok(None) => {}
                    Err(err) => warn!(output = %surf.name, %err, "DRM frame_submitted failed"),
                }
                surf.waiting_vblank = false;
                surf.queued_at = None;
            }
        }
        DrmEvent::Error(err) => {
            error!(%err, "DRM device error");
        }
    })?;

    // 4. libinput keyboard & pointer events
    let kb_handle = keyboard.clone();
    let ptr_handle = pointer.clone();
    let mut taps = super::gmk70::DoubleTap::default();
    loop_handle.insert_source(libinput_backend, move |event, _, rt| match event {
        InputEvent::Keyboard { event } => {
            rt.state.notify_activity();
            rt.state.preserve_session_input();
            let serial = SERIAL_COUNTER.next_serial();
            let time = event.time_msec();
            let key_state = event.state();
            let pressed = key_state == super::KeyState::Pressed;
            let mut eligible = false;
            let action = kb_handle.input::<CompAction, _>(
                &mut rt.state,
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
                    let inhibited = s.shortcuts_inhibited_for_focused();
                    eligible = !s.locked && !inhibited
                        && handle.modified_sym() == super::Keysym::Super_L
                        && !modifiers.ctrl && !modifiers.shift && !modifiers.alt
                        && matches!(event.device().name(),
                            "HS ZUOYA GMK70" | "HS ZUOYA GMK70 Keyboard"
                                | "HS ZUOYA GMK70 Consumer Control");
                    filter_key_action(
                        s.locked,
                        inhibited,
                        key_state,
                        modifiers,
                        &handle,
                        &s.keybinds,
                    )
                },
            );
            rt.state.finish_browser_binding(key_state);
            let solo = eligible && action.is_none()
                && kb_handle.pressed_keys().len() == usize::from(pressed);
            if taps.update(solo, pressed, time) {
                if let Some(popup) = super::gmk70::action(&rt.state.keybinds) {
                    apply_comp_action(popup, &mut rt.state);
                }
            }
            if let Some(act) = action {
                match act {
                    CompAction::SwitchVt(vt) => {
                        info!(vt, "Switching VT");
                        let _ = rt.session.change_vt(vt);
                    }
                    other => apply_comp_action(other, &mut rt.state),
                }
            }
        }
        InputEvent::PointerMotion { event } => {
            rt.state.notify_activity();
            let delta = event.delta();
            let delta_unaccel = event.delta_unaccel();
            let utime = event.time();

            // Check if the currently focused pointer surface has an active LockedPointer constraint.
            let mut pointer_locked = false;
            if rt.state.active_grab.is_none() {
                let current_under = rt.state.surface_under(rt.state.pointer_location);
                if let Some((ref surf, _)) = current_under {
                    with_pointer_constraint(surf, &ptr_handle, |constraint| {
                        if let Some(constraint) = constraint {
                            if !constraint.is_active() {
                                constraint.activate();
                            }
                            if matches!(&*constraint, PointerConstraint::Locked(_)) {
                                pointer_locked = true;
                            }
                        }
                    });
                }
            }

            if !pointer_locked {
                rt.state.move_pointer_to(rt.pointer_on_output(rt.state.pointer_location + delta));
            }

            let pos = rt.state.pointer_location;
            let serial = SERIAL_COUNTER.next_serial();
            let under = rt.state.surface_under(pos);
            if !pointer_locked {
                ptr_handle.motion(
                    &mut rt.state,
                    under.clone(),
                    &MotionEvent {
                        location: pos,
                        serial,
                        time: event.time_msec(),
                    },
                );
            }
            ptr_handle.relative_motion(
                &mut rt.state,
                under,
                &RelativeMotionEvent {
                    delta: Point::from((delta.x, delta.y)),
                    delta_unaccel: Point::from((delta_unaccel.x, delta_unaccel.y)),
                    utime,
                },
            );
            ptr_handle.frame(&mut rt.state);
        }
        InputEvent::PointerMotionAbsolute { event } => {
            rt.state.notify_activity();
            let pos = rt.pointer_on_output(event.position_transformed(rt.total_bounds));
            rt.state.move_pointer_to(pos);
            let serial = SERIAL_COUNTER.next_serial();
            let under = rt.state.surface_under(pos);
            ptr_handle.motion(
                &mut rt.state,
                under,
                &MotionEvent {
                    location: pos,
                    serial,
                    time: event.time_msec(),
                },
            );
            ptr_handle.frame(&mut rt.state);
        }
        InputEvent::PointerButton { event } => {
            taps.cancel();
            rt.state.notify_activity();
            let button = event.button_code();
            let btn_state = event.state();
            let device = event.device();
            let was_pressed = rt.device_buttons.values().any(|s| s.contains(&button));
            match btn_state {
                ButtonState::Pressed => {
                    rt.device_buttons.entry(device).or_default().insert(button);
                }
                ButtonState::Released => {
                    if let Some(buttons) = rt.device_buttons.get_mut(&device) {
                        buttons.remove(&button);
                    }
                }
            }
            let now_pressed = rt.device_buttons.values().any(|s| s.contains(&button));
            if was_pressed == now_pressed {
                return;
            }
            let serial = SERIAL_COUNTER.next_serial();
            let super_pressed = kb_handle.modifier_state().logo;
            handle_pointer_button(
                &mut rt.state,
                &ptr_handle,
                button,
                btn_state,
                event.time_msec(),
                super_pressed,
                serial,
            );
        }
        InputEvent::PointerAxis { event } => {
            taps.cancel();
            rt.state.notify_activity();
            handle_pointer_axis(&ptr_handle, &mut rt.state, &event);
        }
        InputEvent::DeviceAdded { device } => {
            rt.pointer_devices.add(device);
            rt.state.pointer_capabilities = rt.pointer_devices.capabilities();
        }
        InputEvent::DeviceRemoved { device } => {
            taps.cancel();
            if let Some(released) = rt.device_buttons.remove(&device) {
                let time = rt.state.elapsed_msec();
                for button in released {
                    if !rt.device_buttons.values().any(|s| s.contains(&button)) {
                        handle_pointer_button(
                            &mut rt.state,
                            &ptr_handle,
                            button,
                            ButtonState::Released,
                            time,
                            false,
                            SERIAL_COUNTER.next_serial(),
                        );
                    }
                }
            }
            rt.pointer_devices.remove(&device);
            rt.state.pointer_capabilities = rt.pointer_devices.capabilities();
        },
        _ => {}
    })?;

    // 5. 120Hz tick: Wayland accept/dispatch, IPC, settings reload, render/present
    let signal_clone = loop_signal.clone();
    loop_handle.insert_source(
        Timer::from_duration(Duration::from_millis(8)),
        move |_, _, rt| {
            if rt.state.should_exit {
                signal_clone.stop();
                return TimeoutAction::Drop;
            }

            rt.state.poll_settings_reload();
            rt.pointer_devices.set(rt.state.settings.pointer);
            while let Ok(Some(stream)) = rt.listener.accept() {
                if let Err(err) = rt.state.insert_wayland_client(stream) {
                    warn!(%err, "Failed to insert Wayland client");
                }
            }
            rt.ipc_server.poll(&mut rt.state);
            let _ = rt
                .xwayland_loop
                .dispatch(Some(Duration::ZERO), &mut rt.state);

            rt.state.remove_dead_windows();
            rt.state.popups.cleanup();
            rt.state.space.refresh();
            rt.render_and_present();

            let _ = rt.display.dispatch_clients(&mut rt.state);
            rt.state.finish_client_dispatch();
            let _ = rt.display.flush_clients();

            TimeoutAction::ToDuration(Duration::from_millis(8))
        },
    )?;

    runtime.state.clipboard = crate::clipboard::Bridge::start();
    runtime.render_and_present();
    event_loop.run(None, &mut runtime, |_| {})?;
    runtime.state.finish_session();
    info!("Exiting neuzot-comp (drm-kms)");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pointer_follows_unequal_displays_and_hotplug() {
        let screens = [
            Rectangle::new((0, 0).into(), (1920, 1080).into()),
            Rectangle::new((1920, 0).into(), (1280, 720).into()),
        ];
        let bounds = (3200, 1080).into();
        assert_eq!(
            clamp_pointer((1919.9, 999.0).into(), bounds, screens.into_iter()),
            (1919.9, 999.0).into()
        );
        assert_eq!(
            clamp_pointer((1920.0, 999.0).into(), bounds, screens.into_iter()),
            (1920.0, 719.0).into()
        );
        assert_eq!(
            clamp_pointer(
                (3200.0, 1080.0).into(),
                screens[0].size,
                screens[..1].iter().copied()
            ),
            (1919.0, 1079.0).into()
        );
    }
    #[test]
    fn progressive_resolution_then_refresh() {
        let best = mode_rank((5120, 2160), 120, false, false);
        assert!(best > mode_rank((5120, 2160), 100, false, true));
        assert!(best > mode_rank((3840, 2160), 144, false, true));
        assert!(best > mode_rank((5120, 2160), 144, true, true));
    }

    #[test]
    fn retain_slow_display_refresh_rates() {
        assert_eq!(refresh_mhz(30), 30_000);
        assert_eq!(refresh_mhz(0), 60_000);
        assert_eq!(refresh_mhz(144), 144_000);
    }
}
