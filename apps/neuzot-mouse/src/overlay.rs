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
    pub active_idx: i32,
    pub context: Option<WindowContext>,
    pub renderer: DialRenderer,
    pub prebuffer: PreBufferCache,
    pub icon_cache: IconCache,
}

impl OverlayApp {
    pub fn handle_cmd(&mut self, cmd: OverlayCmd, conn: &Connection) {
        match cmd {
            OverlayCmd::Show {
                active_idx,
                local_x,
                local_y,
                monitor_name,
                scale: _,
                context,
            } => {
                self.hide(conn);
                self.active_idx = active_idx;
                self.context = Some(context);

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
                // `mango_ipc::cursor_monitor_local()` already returns the clamped
                // top-left corner of the 380x380 overlay in monitor-local space.
                let margin_left = local_x.max(0);
                let margin_top = local_y.max(0);
                layer_surface.set_margin(margin_top, 0, 0, margin_left);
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

    pub fn hide(&mut self, conn: &Connection) {
        self.layer_surface = None;
        self.configured = false;
        let _ = conn.flush();
    }

    fn draw(&mut self, conn: &Connection) {
        let Some(ref layer) = self.layer_surface else {
            return;
        };
        let (title, category, app_id) = match &self.context {
            Some(ctx) => (ctx.display_name.clone(), ctx.category, ctx.app_id.clone()),
            None => (
                "일반 앱".to_string(),
                crate::context::AppCategory::General,
                String::new(),
            ),
        };
        let icon = if !app_id.is_empty() {
            self.icon_cache.get_or_load(&app_id)
        } else {
            None
        };
        let frame = self.prebuffer.frame_for(
            &mut self.renderer,
            &app_id,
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
            }
        }
        let _ = conn.flush();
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
