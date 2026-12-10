use std::{
    fs,
    process::Command,
    time::{Duration, Instant, SystemTime},
};

use neuzot_proto::CompSettings;
use smithay::{
    backend::{
        allocator::Format,
        drm::DrmNode,
    },
    desktop::{layer_map_for_output, Space, Window},
    input::{Seat, SeatState},
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{
            backend::{ClientData, ClientId, DisconnectReason},
            protocol::wl_surface::WlSurface,
            DisplayHandle,
        },
    },
    utils::{IsAlive, Logical, Point, Rectangle, Serial, Size, Transform, SERIAL_COUNTER},
    wayland::{
        compositor::{CompositorClientState, CompositorState},
        dmabuf::{DmabufFeedbackBuilder, DmabufGlobal, DmabufState},
        input_method::InputMethodManagerState,
        output::OutputManagerState,
        seat::WaylandFocus,
        selection::{data_device::DataDeviceState, wlr_data_control::DataControlState},
        session_lock::{LockSurface, SessionLockManagerState},
        shell::{
            wlr_layer::{KeyboardInteractivity, Layer, WlrLayerShellState},
            xdg::{decoration::XdgDecorationState, XdgShellState},
        },
        shm::ShmState,
        text_input::TextInputManagerState,
        virtual_keyboard::VirtualKeyboardManagerState,
        xwayland_shell::XWaylandShellState,
    },
    xwayland::X11Wm,
};
use tracing::{info, warn};

use crate::{
    config::{
        comp_settings_path, load_comp_settings, resolve_decoration_mode, to_layout_config,
        to_layout_mode,
    },
    layout::{compute_layout_in_area, LayoutConfig, LayoutMode},
};

pub const WORKSPACE_COUNT: usize = 9;

#[derive(Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {}
}

pub struct NeuzotCompState {
    pub _display_handle: DisplayHandle,
    pub start_time: Instant,
    pub socket_name: String,
    pub should_exit: bool,

    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub _xdg_decoration_state: XdgDecorationState,
    pub layer_shell_state: WlrLayerShellState,
    pub xwayland_shell_state: XWaylandShellState,
    pub xwm: Option<X11Wm>,
    pub x11_display: Option<u32>,
    pub shm_state: ShmState,
    pub dmabuf_state: DmabufState,
    pub _dmabuf_global: Option<DmabufGlobal>,
    pub _output_manager_state: OutputManagerState,
    pub seat_state: SeatState<Self>,
    pub data_device_state: DataDeviceState,
    pub data_control_state: DataControlState,

    pub _text_input_state: TextInputManagerState,
    pub _input_method_state: InputMethodManagerState,
    pub _virtual_keyboard_state: VirtualKeyboardManagerState,
    pub session_lock_state: SessionLockManagerState,

    pub locked: bool,
    pub lock_surface: Option<LockSurface>,

    pub seat: Seat<Self>,
    pub space: Space<Window>,
    pub output: Output,
    pub output_size: Size<i32, Logical>,

    pub settings: CompSettings,
    pub settings_mtime: Option<SystemTime>,
    pub last_settings_poll: Instant,

    pub layout_mode: LayoutMode,
    pub layout_config: LayoutConfig,
    /// Workspaces 0..9 (displayed as 1..9); each workspace holds its ordered windows.
    pub workspaces: [Vec<Window>; WORKSPACE_COUNT],
    pub active_ws: usize,
    pub focused_idx: [Option<usize>; WORKSPACE_COUNT],
    pub pointer_location: Point<f64, Logical>,
}

impl NeuzotCompState {
    pub fn new(
        dh: DisplayHandle,
        socket_name: String,
        initial_size: Size<i32, Logical>,
        cli_layout_override: Option<LayoutMode>,
    ) -> Self {
        let compositor_state = CompositorState::new::<Self>(&dh);
        let xdg_shell_state = XdgShellState::new::<Self>(&dh);
        let xdg_decoration_state = XdgDecorationState::new::<Self>(&dh);
        let layer_shell_state = WlrLayerShellState::new::<Self>(&dh);
        let xwayland_shell_state = XWaylandShellState::new::<Self>(&dh);
        let shm_state = ShmState::new::<Self>(&dh, vec![]);
        let output_manager_state = OutputManagerState::new_with_xdg_output::<Self>(&dh);
        let mut seat_state = SeatState::new();
        let data_device_state = DataDeviceState::new::<Self>(&dh);
        let data_control_state = DataControlState::new::<Self, _>(&dh, None, |_| true);

        let text_input_state = TextInputManagerState::new::<Self>(&dh);
        let input_method_state = InputMethodManagerState::new::<Self, _>(&dh, |_| true);
        let virtual_keyboard_state = VirtualKeyboardManagerState::new::<Self, _>(&dh, |_| true);
        let session_lock_state = SessionLockManagerState::new::<Self, _>(&dh, |_| true);

        let seat = seat_state.new_wl_seat(&dh, "neuzot-seat0");

        let output = Output::new(
            "neuzot-nested-0".to_string(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "Neuzot".into(),
                model: "Nested-Winit".into(),
            },
        );
        let mode = Mode {
            size: (initial_size.w, initial_size.h).into(),
            refresh: 60_000,
        };
        output.change_current_state(
            Some(mode),
            Some(Transform::Flipped180),
            None,
            Some((0, 0).into()),
        );
        output.set_preferred(mode);
        let _global = output.create_global::<Self>(&dh);

        let mut space = Space::default();
        space.map_output(&output, (0, 0));

        let (settings, settings_mtime) = load_comp_settings();
        let layout_mode =
            cli_layout_override.unwrap_or_else(|| to_layout_mode(settings.default_layout));
        let layout_config = to_layout_config(&settings);

        Self {
            _display_handle: dh,
            start_time: Instant::now(),
            socket_name,
            should_exit: false,
            compositor_state,
            xdg_shell_state,
            _xdg_decoration_state: xdg_decoration_state,
            layer_shell_state,
            xwayland_shell_state,
            xwm: None,
            x11_display: None,
            shm_state,
            dmabuf_state: DmabufState::new(),
            _dmabuf_global: None,
            _output_manager_state: output_manager_state,
            seat_state,
            data_device_state,
            data_control_state,
            _text_input_state: text_input_state,
            _input_method_state: input_method_state,
            _virtual_keyboard_state: virtual_keyboard_state,
            session_lock_state,
            locked: false,
            lock_surface: None,
            seat,
            space,
            output,
            output_size: initial_size,
            settings,
            settings_mtime,
            last_settings_poll: Instant::now(),
            layout_mode,
            layout_config,
            workspaces: std::array::from_fn(|_| Vec::new()),
            active_ws: 0,
            focused_idx: [None; WORKSPACE_COUNT],
            pointer_location: Point::from((
                initial_size.w as f64 / 2.0,
                initial_size.h as f64 / 2.0,
            )),
        }
    }

    pub fn init_dmabuf(
        &mut self,
        dh: &DisplayHandle,
        formats: impl IntoIterator<Item = Format>,
        render_node: Option<DrmNode>,
    ) {
        let formats_vec: Vec<Format> = formats.into_iter().collect();
        let global = if let Some(node) = render_node {
            match DmabufFeedbackBuilder::new(node.dev_id(), formats_vec.clone()).build() {
                Ok(feedback) => {
                    info!(?node, formats = formats_vec.len(), "Enabled zwp_linux_dmabuf_v1 with GPU feedback");
                    self.dmabuf_state
                        .create_global_with_default_feedback::<Self>(dh, &feedback)
                }
                Err(err) => {
                    warn!(?err, "DmabufFeedbackBuilder failed; falling back to basic dmabuf global");
                    self.dmabuf_state.create_global::<Self>(dh, formats_vec)
                }
            }
        } else {
            info!(formats = formats_vec.len(), "Enabled zwp_linux_dmabuf_v1");
            self.dmabuf_state.create_global::<Self>(dh, formats_vec)
        };
        self._dmabuf_global = Some(global);
    }

    pub fn active_windows(&self) -> &[Window] {
        &self.workspaces[self.active_ws]
    }

    pub fn focused_window(&self) -> Option<&Window> {
        let ws = self.active_ws;
        self.focused_idx[ws].and_then(|i| self.workspaces[ws].get(i))
    }

    pub fn total_window_count(&self) -> usize {
        self.workspaces.iter().map(Vec::len).sum()
    }

    pub fn find_window_by_surface(&self, surface: &WlSurface) -> Option<Window> {
        self.workspaces
            .iter()
            .flat_map(|ws| ws.iter())
            .find(|w| w.wl_surface().is_some_and(|s| s.as_ref() == surface))
            .cloned()
    }

    pub fn poll_settings_reload(&mut self) {
        if self.last_settings_poll.elapsed() < Duration::from_millis(500) {
            return;
        }
        self.last_settings_poll = Instant::now();
        let Some(path) = comp_settings_path() else {
            return;
        };
        let cur_mtime = fs::metadata(&path).and_then(|m| m.modified()).ok();
        if cur_mtime != self.settings_mtime {
            self.reload_settings();
        }
    }

    pub fn reload_settings(&mut self) {
        let (new_settings, mtime) = load_comp_settings();
        self.settings_mtime = mtime;
        if new_settings == self.settings {
            return;
        }
        let deco_changed = new_settings.decoration_mode != self.settings.decoration_mode;
        self.settings = new_settings;
        self.layout_config = to_layout_config(&self.settings);

        if deco_changed {
            let mode = resolve_decoration_mode(self.settings.decoration_mode, None);
            for ws in &self.workspaces {
                for win in ws {
                    if let Some(toplevel) = win.toplevel() {
                        toplevel.with_pending_state(|s| {
                            s.decoration_mode = Some(mode);
                        });
                        toplevel.send_configure();
                    }
                }
            }
        }
        self.retile();
    }

    pub fn update_output_size(&mut self, new_size: Size<i32, Logical>) {
        if new_size.w <= 0 || new_size.h <= 0 || new_size == self.output_size {
            return;
        }
        self.output_size = new_size;
        let mode = Mode {
            size: (new_size.w, new_size.h).into(),
            refresh: 60_000,
        };
        self.output.change_current_state(Some(mode), None, None, None);
        self.output.set_preferred(mode);
        if let Some(ref lock_surf) = self.lock_surface {
            lock_surf.with_pending_state(|state| {
                state.size = Some((new_size.w as u32, new_size.h as u32).into());
            });
            lock_surf.send_configure();
        }
        self.arrange_layers();
        self.retile();
    }

    pub fn arrange_layers(&mut self) {
        let mut map = layer_map_for_output(&self.output);
        map.arrange();
    }

    pub fn non_exclusive_zone(&self) -> Rectangle<i32, Logical> {
        let map = layer_map_for_output(&self.output);
        let zone = map.non_exclusive_zone();
        if zone.size.w > 0 && zone.size.h > 0 {
            zone
        } else {
            Rectangle::from_size(self.output_size)
        }
    }

    pub fn add_window(&mut self, window: Window) {
        if let Some(toplevel) = window.toplevel() {
            let mode = resolve_decoration_mode(self.settings.decoration_mode, None);
            toplevel.with_pending_state(|state| {
                state.decoration_mode = Some(mode);
            });
        }
        let ws = self.active_ws;
        self.workspaces[ws].push(window);
        self.focused_idx[ws] = Some(self.workspaces[ws].len() - 1);
        self.retile();
    }

    pub fn switch_workspace(&mut self, target: usize) {
        if target >= WORKSPACE_COUNT || target == self.active_ws {
            return;
        }
        for elem in self.space.elements().cloned().collect::<Vec<_>>() {
            self.space.unmap_elem(&elem);
        }
        self.active_ws = target;
        if self.focused_idx[target].is_none() && !self.workspaces[target].is_empty() {
            self.focused_idx[target] = Some(0);
        }
        info!(workspace = target + 1, "Switched workspace");
        self.retile();
    }

    pub fn move_focused_to_workspace(&mut self, target: usize) {
        if target >= WORKSPACE_COUNT || target == self.active_ws {
            return;
        }
        let cur = self.active_ws;
        let Some(idx) = self.focused_idx[cur] else {
            return;
        };
        if idx >= self.workspaces[cur].len() {
            return;
        }
        let win = self.workspaces[cur].remove(idx);
        self.space.unmap_elem(&win);
        if self.workspaces[cur].is_empty() {
            self.focused_idx[cur] = None;
        } else if idx >= self.workspaces[cur].len() {
            self.focused_idx[cur] = Some(self.workspaces[cur].len() - 1);
        }
        self.workspaces[target].push(win);
        self.focused_idx[target] = Some(self.workspaces[target].len() - 1);
        info!(from = cur + 1, to = target + 1, "Moved window to workspace");
        self.retile();
    }

    pub fn remove_dead_windows(&mut self) {
        let mut changed_active = false;
        for ws in 0..WORKSPACE_COUNT {
            let before = self.workspaces[ws].len();
            self.workspaces[ws].retain(|w| w.alive());
            if self.workspaces[ws].len() != before {
                if ws == self.active_ws {
                    changed_active = true;
                }
                if self.workspaces[ws].is_empty() {
                    self.focused_idx[ws] = None;
                } else if let Some(idx) = self.focused_idx[ws] {
                    if idx >= self.workspaces[ws].len() {
                        self.focused_idx[ws] = Some(self.workspaces[ws].len() - 1);
                    }
                }
            }
        }
        if changed_active {
            for elem in self.space.elements().cloned().collect::<Vec<_>>() {
                if !elem.alive() {
                    self.space.unmap_elem(&elem);
                }
            }
            self.retile();
        }
    }

    pub fn retile(&mut self) {
        let zone = self.non_exclusive_zone();
        let ws = self.active_ws;
        let rects = compute_layout_in_area(
            self.layout_mode,
            zone,
            self.workspaces[ws].len(),
            self.layout_config,
        );

        let focused = self.focused_idx[ws];
        for (i, (win, rect)) in self.workspaces[ws].iter().zip(rects.iter()).enumerate() {
            let is_focused = focused == Some(i);
            if let Some(toplevel) = win.toplevel() {
                toplevel.with_pending_state(|state| {
                    state.size = Some(rect.size);
                    state.states.set(xdg_toplevel::State::TiledLeft);
                    state.states.set(xdg_toplevel::State::TiledRight);
                    state.states.set(xdg_toplevel::State::TiledTop);
                    state.states.set(xdg_toplevel::State::TiledBottom);
                    if is_focused {
                        state.states.set(xdg_toplevel::State::Activated);
                    } else {
                        state.states.unset(xdg_toplevel::State::Activated);
                    }
                });
                toplevel.send_configure();
            } else if let Some(x11) = win.x11_surface() {
                let _ = x11.configure(*rect);
                let _ = x11.set_activated(is_focused);
            }
            self.space.map_element(win.clone(), rect.loc, false);
        }

        self.sync_keyboard_focus(SERIAL_COUNTER.next_serial());
    }

    fn exclusive_layer_keyboard_target(&self) -> Option<WlSurface> {
        let map = layer_map_for_output(&self.output);
        for layer_kind in [Layer::Overlay, Layer::Top] {
            for layer in map.layers_on(layer_kind) {
                if layer.cached_state().keyboard_interactivity == KeyboardInteractivity::Exclusive {
                    return Some(layer.wl_surface().clone());
                }
            }
        }
        None
    }

    pub fn sync_keyboard_focus(&mut self, serial: Serial) {
        let target: Option<WlSurface> = if self.locked {
            self.lock_surface
                .as_ref()
                .map(|l| l.wl_surface().clone())
        } else {
            let ws = self.active_ws;
            self.exclusive_layer_keyboard_target().or_else(|| {
                self.focused_idx[ws]
                    .and_then(|i| self.workspaces[ws].get(i))
                    .and_then(|w| w.wl_surface())
                    .map(|s| s.into_owned())
            })
        };

        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.set_focus(self, target, serial);
        }
    }

    pub fn surface_under(&self, pos: Point<f64, Logical>) -> Option<(WlSurface, Point<f64, Logical>)> {
        if self.locked {
            return self
                .lock_surface
                .as_ref()
                .map(|l| (l.wl_surface().clone(), Point::from((0.0, 0.0))));
        }

        let map = layer_map_for_output(&self.output);
        for layer_kind in [Layer::Overlay, Layer::Top] {
            if let Some(layer) = map.layer_under(layer_kind, pos) {
                if let Some(geo) = map.layer_geometry(layer) {
                    return Some((layer.wl_surface().clone(), geo.loc.to_f64()));
                }
            }
        }
        drop(map);

        self.space.element_under(pos).and_then(|(w, loc)| {
            w.wl_surface()
                .map(|s| (s.into_owned(), loc.to_f64()))
        })
    }

    pub fn focus_surface_at(&mut self, pos: Point<f64, Logical>, serial: Serial) {
        if self.locked {
            self.sync_keyboard_focus(serial);
            return;
        }

        let layer_focus: Option<WlSurface> = {
            let map = layer_map_for_output(&self.output);
            [Layer::Overlay, Layer::Top].into_iter().find_map(|kind| {
                map.layer_under(kind, pos).and_then(|layer| {
                    let ki = layer.cached_state().keyboard_interactivity;
                    if ki != KeyboardInteractivity::None {
                        Some(layer.wl_surface().clone())
                    } else {
                        None
                    }
                })
            })
        };

        if let Some(surf) = layer_focus {
            if let Some(keyboard) = self.seat.get_keyboard() {
                keyboard.set_focus(self, Some(surf), serial);
            }
            return;
        }

        let ws = self.active_ws;
        if let Some((win, _)) = self.space.element_under(pos) {
            if let Some(idx) = self.workspaces[ws].iter().position(|w| w == win) {
                if self.focused_idx[ws] != Some(idx) {
                    self.focused_idx[ws] = Some(idx);
                    self.retile();
                } else {
                    self.sync_keyboard_focus(serial);
                }
            }
        }
    }

    pub fn focus_delta(&mut self, delta: isize) {
        let ws = self.active_ws;
        if self.workspaces[ws].is_empty() {
            return;
        }
        let len = self.workspaces[ws].len() as isize;
        let cur = self.focused_idx[ws].unwrap_or(0) as isize;
        let next = (cur + delta).rem_euclid(len) as usize;
        self.focused_idx[ws] = Some(next);
        self.retile();
    }

    pub fn set_layout(&mut self, mode: LayoutMode) {
        self.layout_mode = mode;
        info!(layout = self.layout_mode.as_str(), "Set tiling layout");
        self.retile();
    }

    pub fn cycle_layout(&mut self) {
        self.set_layout(self.layout_mode.next());
    }

    pub fn close_focused(&mut self) {
        let ws = self.active_ws;
        if let Some(win) = self.focused_idx[ws].and_then(|i| self.workspaces[ws].get(i)) {
            if let Some(toplevel) = win.toplevel() {
                toplevel.send_close();
            } else if let Some(x11) = win.x11_surface() {
                let _ = x11.close();
            }
        }
    }

    pub fn spawn_terminal(&self) {
        info!(socket = %self.socket_name, "Spawning kitty inside neuzot-comp");
        match Command::new("kitty")
            .env("WAYLAND_DISPLAY", &self.socket_name)
            .env_remove("DISPLAY")
            .spawn()
        {
            Ok(child) => info!(pid = child.id(), "kitty spawned"),
            Err(err) => warn!(%err, "Failed to spawn kitty"),
        }
    }
}
