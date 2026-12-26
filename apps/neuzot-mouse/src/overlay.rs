use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_dispatch2, delegate_registry,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use wayland_client::{
    Connection, QueueHandle,
    protocol::{wl_output, wl_shm, wl_surface},
};

use crate::context::{IconCache, WindowContext};
use crate::input::OverlayCmd;
use crate::math::GUI_SIZE;
use crate::render::{DialRenderer, PreBufferCache};

fn cursor_monitor_local() -> Option<(i32, i32, String)> {
    use neuzot_shell_common::comp_ipc;
    let ((x, y, name), monitors) = std::thread::scope(|scope| {
        let monitors = scope.spawn(comp_ipc::query_monitors_json);
        Some((comp_ipc::query_cursor_pos()?, monitors.join().ok()??))
    })?;
    let monitor = comp_ipc::monitor_at(&monitors, x, y, name.as_deref())?;
    let dial = GUI_SIZE as i32;
    let local = |point: i32, start: i32, size: i32| {
        (point - start - dial / 2).clamp(0, (size - dial).max(0))
    };
    Some((
        local(x, monitor.x, monitor.width),
        local(y, monitor.y, monitor.height),
        monitor.name.to_owned(),
    ))
}

pub struct OverlayApp {
    pub registry_state: RegistryState,
    pub compositor_state: CompositorState,
    pub output_state: OutputState,
    pub layer_shell: LayerShell,
    pub shm: Shm,
    pub pool: SlotPool,
    pub qh: QueueHandle<Self>,
    pub layer_surface: Option<LayerSurface>,
    pub configured: bool,
    pub visible: bool,
    pub recognized: Option<std::time::Instant>,
    pub active_idx: i32,
    pub context: Option<WindowContext>,
    pub renderer: DialRenderer,
    pub gpu: Option<crate::gpu::DialGpu>,
    pub prebuffer: PreBufferCache,
    pub icon_cache: IconCache,
}

impl OverlayApp {
    pub fn handle_cmd(&mut self, cmd: OverlayCmd, conn: &Connection) {
        match cmd {
            OverlayCmd::Show {
                active_idx,
                recognized,
            } => {
                if self.layer_surface.is_some() {
                    self.visible = true;
                    self.recognized = Some(recognized);
                    self.active_idx = active_idx;
                    if self.configured {
                        self.draw(conn);
                    }
                }
            }
            OverlayCmd::Prepare { pressed_at, dial } => {
                self.hide(conn);
                // Both renderers and the release action use the layout captured on press.
                if self.renderer.dial != dial {
                    self.renderer.dial = dial;
                    self.prebuffer = PreBufferCache::new();
                    if let Some(gpu) = self.gpu.as_mut() {
                        gpu.invalidate();
                    }
                }
                let (placement, context) = std::thread::scope(|scope| {
                    let target = scope.spawn(|| crate::input::press_context(pressed_at));
                    (
                        cursor_monitor_local(),
                        target.join().ok().flatten(),
                    )
                });
                let (Some((local_x, local_y, monitor_name)), Some(context)) = (placement, context) else {
                    return;
                };
                self.active_idx = -1;
                let supports_dial = context.supports_dial();
                self.context = Some(context);
                if !supports_dial && !std::env::args().any(|a| a == "--preview") {
                    return;
                }

                let target_output = self.output_state.outputs().find(|out| {
                    self.output_state
                        .info(out)
                        .and_then(|info| info.name)
                        .is_some_and(|n| n == monitor_name)
                });

                let wl_surf = self.compositor_state.create_surface(&self.qh);
                // Keep the region alive until the surface commit below: the protocol
                // snapshots the region contents at commit time.
                let empty_region = Region::new(&self.compositor_state).ok();
                if let Some(region) = empty_region.as_ref() {
                    wl_surf.set_input_region(Some(region.wl_region()));
                }
                let layer_surface = self.layer_shell.create_layer_surface(
                    &self.qh,
                    wl_surf,
                    Layer::Overlay,
                    Some("neuzot-mouse"),
                    target_output.as_ref(),
                );
                layer_surface.set_anchor(Anchor::TOP | Anchor::LEFT);
                layer_surface.set_size(GUI_SIZE, GUI_SIZE);
                layer_surface.set_exclusive_zone(-1);
                layer_surface.set_keyboard_interactivity(KeyboardInteractivity::None);
                layer_surface.set_margin(local_y, 0, 0, local_x);
                layer_surface.commit();

                self.layer_surface = Some(layer_surface);
                self.configured = false;
                let _ = conn.flush();
            }
            OverlayCmd::Update { active_idx } => {
                if active_idx != self.active_idx {
                    self.active_idx = active_idx;
                    if self.configured {
                        self.draw(conn);
                    }
                }
            }
            OverlayCmd::ExecuteAndHide { .. } => {
                self.hide(conn);
            }
            OverlayCmd::Hide => {
                self.hide(conn);
            }
        }
    }

    pub fn selected_action(
        &self,
        active_idx: i32,
    ) -> Option<(crate::actions::ActionKind, Option<u64>)> {
        let ctx = self.context.as_ref()?;
        let slots = crate::actions::slots_for_settings(
            ctx.category,
            self.renderer.language,
            &self.renderer.dial,
        );
        Some((slots.get(active_idx as usize)?.kind, ctx.window_id))
    }

    pub fn hide(&mut self, conn: &Connection) {
        if let Some(gpu) = self.gpu.as_mut() {
            gpu.hide();
        }
        self.visible = false;
        self.recognized = None;
        self.context = None;
        self.layer_surface = None;
        self.configured = false;
        let _ = conn.flush();
    }

    pub fn refresh_language(&mut self, conn: &Connection) {
        if self.visible && self.configured && self.renderer.language != neuzot_ui::UiLanguage::current() {
            self.draw(conn);
        }
    }

    fn draw(&mut self, conn: &Connection) {
        if !self.visible {
            return;
        }
        let Some(ref layer) = self.layer_surface else {
            return;
        };
        self.renderer.language = neuzot_ui::UiLanguage::current();
        let Some(ctx) = self.context.as_ref() else { return; };
        let category = ctx.category;
        let app_id = &ctx.app_id;
        let icon = if !app_id.is_empty() && self.active_idx < 0 {
            self.icon_cache.get_or_load(app_id)
        } else {
            None
        };
        if let Some(gpu) = self.gpu.as_mut() {
            match gpu.draw(conn, layer, &mut self.renderer, ctx, icon, self.active_idx) {
                Ok(()) => {
                    let _ = conn.flush();
                    self.report_latency();
                    return;
                }
                Err(e) => {
                    eprintln!("[neuzot-mouse] GPU presentation failed: {e}, using SHM");
                    self.gpu = None;
                }
            }
        }
        let title = crate::context::format_display_name(app_id, category, self.renderer.language);
        let frame = self.prebuffer.frame_for(
            &mut self.renderer,
            app_id,
            &title,
            category,
            icon,
            self.active_idx,
        );

        let w = GUI_SIZE as i32;
        let h = GUI_SIZE as i32;
        let stride = w * 4;
        if let Ok((buffer, canvas)) =
            self.pool
                .create_buffer(w, h, stride, wl_shm::Format::Argb8888)
        {
            let n = frame.len().min(canvas.len());
            canvas[..n].copy_from_slice(&frame[..n]);
            let wl_surf = layer.wl_surface();
            if buffer.attach_to(wl_surf).is_ok() {
                wl_surf.damage_buffer(0, 0, w, h);
                wl_surf.commit();
                let _ = conn.flush();
                self.report_latency();
            }
        }
    }

    fn report_latency(&mut self) {
        if let Some(start) = self.recognized.take() {
            let elapsed = start.elapsed();
            if elapsed >= std::time::Duration::from_millis(20) {
                eprintln!("[neuzot-mouse] slow dial: recognition to submit {elapsed:?}");
            }
        }
    }
}

impl CompositorHandler for OverlayApp {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for OverlayApp {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl ShmHandler for OverlayApp {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl LayerShellHandler for OverlayApp {
    fn closed(&mut self, conn: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if self.layer_surface.as_ref() == Some(layer) {
            self.hide(conn);
        }
    }

    fn configure(
        &mut self,
        conn: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        _: LayerSurfaceConfigure,
        _: u32,
    ) {
        // Ignore a stale configure for a surface we already dropped.
        if self.layer_surface.as_ref() != Some(layer) {
            return;
        }
        // Allocate the swapchain during the hold threshold, without presenting.
        if !self.configured
            && !self.visible
            && let Some(gpu) = self.gpu.as_mut()
            && let Err(e) = gpu.attach(conn, layer)
        {
            eprintln!("[neuzot-mouse] GPU preparation failed: {e}, using SHM");
            self.gpu = None;
        }
        self.configured = true;
        self.draw(conn);
    }
}

impl ProvidesRegistryState for OverlayApp {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState];
}

delegate_dispatch2!(OverlayApp);
delegate_registry!(OverlayApp);
