use std::{
    fs,
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime},
};

use neuzot_proto::CompSettings;
use smithay::{
    backend::{
        allocator::Format,
        drm::{DrmDeviceFd, DrmNode},
    },
    desktop::{layer_map_for_output, PopupManager, Space, Window, WindowSurfaceType},
    input::{pointer::CursorImageStatus, Seat, SeatState},
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::{
        calloop::LoopHandle,
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{
            backend::{ClientData, ClientId, DisconnectReason, GlobalId},
            protocol::wl_surface::WlSurface,
            DisplayHandle, Resource,
        },
    },
    utils::{
        Clock, IsAlive, Logical, Monotonic, Point, Rectangle, Serial, Size, Transform, SERIAL_COUNTER,
    },
    wayland::{
        alpha_modifier::AlphaModifierState,
        compositor::{with_states, CompositorClientState, CompositorState},
        cursor_shape::CursorShapeManagerState,
        dmabuf::{DmabufFeedbackBuilder, DmabufGlobal, DmabufState},
        drm_syncobj::{supports_syncobj_eventfd, DrmSyncobjState},
        fractional_scale::FractionalScaleManagerState,
        idle_inhibit::IdleInhibitManagerState,
        idle_notify::IdleNotifierState,
        input_method::InputMethodManagerState,
        keyboard_shortcuts_inhibit::{KeyboardShortcutsInhibitState, KeyboardShortcutsInhibitor},
        output::OutputManagerState,
        pointer_constraints::PointerConstraintsState,
        presentation::PresentationState,
        relative_pointer::RelativePointerManagerState,
        seat::WaylandFocus,
        selection::{
            data_device::DataDeviceState, primary_selection::PrimarySelectionState,
            wlr_data_control::DataControlState,
        },
        session_lock::{LockSurface, SessionLockManagerState},
        shell::{
            wlr_layer::{KeyboardInteractivity, Layer, WlrLayerShellState},
            xdg::{decoration::XdgDecorationState, XdgShellState, XdgToplevelSurfaceData},
        },
        shm::ShmState,
        single_pixel_buffer::SinglePixelBufferState,
        text_input::TextInputManagerState,
        viewporter::ViewporterState,
        virtual_keyboard::VirtualKeyboardManagerState,
        xdg_activation::XdgActivationState,
        xwayland_shell::XWaylandShellState,
    },
    xwayland::{xwm::ResizeEdge as X11ResizeEdge, X11Wm},
};
use tracing::{info, warn};

use crate::{
    config::{
        comp_settings_path, keybinds_path, load_comp_settings, load_keybinds,
        resolve_decoration_mode, to_layout_config, to_layout_mode, KeyBinding,
    },
    layout::{
        compute_workspace_layout, default_floating_geometry, find_spatial_neighbor, FocusDirection,
        LayoutConfig, LayoutMode, WindowLayoutSpec,
    },
    screencopy::{PendingScreencopy, ScreencopyManagerState},
};

pub const WORKSPACE_COUNT: usize = 9;
const MIN_WINDOW_W: i32 = 160;
const MIN_WINDOW_H: i32 = 120;

#[derive(Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {}
}

#[derive(Clone)]
pub struct ManagedWindow {
    pub id: u64,
    pub window: Window,
    pub floating: bool,
    pub fullscreen: bool,
    pub floating_geo: Option<Rectangle<i32, Logical>>,
    pub last_geo: Rectangle<i32, Logical>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ResizeEdges {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

impl From<xdg_toplevel::ResizeEdge> for ResizeEdges {
    fn from(edge: xdg_toplevel::ResizeEdge) -> Self {
        match edge {
            xdg_toplevel::ResizeEdge::Top => Self { top: true, ..Default::default() },
            xdg_toplevel::ResizeEdge::Bottom => Self { bottom: true, ..Default::default() },
            xdg_toplevel::ResizeEdge::Left => Self { left: true, ..Default::default() },
            xdg_toplevel::ResizeEdge::TopLeft => Self { top: true, left: true, ..Default::default() },
            xdg_toplevel::ResizeEdge::BottomLeft => Self { bottom: true, left: true, ..Default::default() },
            xdg_toplevel::ResizeEdge::Right => Self { right: true, ..Default::default() },
            xdg_toplevel::ResizeEdge::TopRight => Self { top: true, right: true, ..Default::default() },
            xdg_toplevel::ResizeEdge::BottomRight | xdg_toplevel::ResizeEdge::None => Self {
                bottom: true,
                right: true,
                ..Default::default()
            },
            _ => Self { bottom: true, right: true, ..Default::default() },
        }
    }
}

impl From<X11ResizeEdge> for ResizeEdges {
    fn from(edge: X11ResizeEdge) -> Self {
        match edge {
            X11ResizeEdge::Top => Self { top: true, ..Default::default() },
            X11ResizeEdge::Bottom => Self { bottom: true, ..Default::default() },
            X11ResizeEdge::Left => Self { left: true, ..Default::default() },
            X11ResizeEdge::TopLeft => Self { top: true, left: true, ..Default::default() },
            X11ResizeEdge::BottomLeft => Self { bottom: true, left: true, ..Default::default() },
            X11ResizeEdge::Right => Self { right: true, ..Default::default() },
            X11ResizeEdge::TopRight => Self { top: true, right: true, ..Default::default() },
            X11ResizeEdge::BottomRight => Self { bottom: true, right: true, ..Default::default() },
        }
    }
}

#[derive(Debug, Clone)]
pub enum InteractiveGrab {
    Move {
        window_id: u64,
        initial_pointer: Point<f64, Logical>,
        initial_geo: Rectangle<i32, Logical>,
    },
    Resize {
        window_id: u64,
        initial_pointer: Point<f64, Logical>,
        initial_geo: Rectangle<i32, Logical>,
        edges: ResizeEdges,
    },
}

pub struct NeuzotCompState {
    pub display_handle: DisplayHandle,
    pub loop_handle: LoopHandle<'static, Self>,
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
    pub drm_syncobj_state: Option<DrmSyncobjState>,
    pub _viewporter_state: ViewporterState,
    pub _fractional_scale_manager_state: FractionalScaleManagerState,
    pub _presentation_state: PresentationState,
    pub _single_pixel_buffer_state: SinglePixelBufferState,
    pub _alpha_modifier_state: AlphaModifierState,
    pub _output_manager_state: OutputManagerState,
    pub seat_state: SeatState<Self>,
    pub data_device_state: DataDeviceState,
    pub primary_selection_state: PrimarySelectionState,
    pub data_control_state: DataControlState,

    pub _text_input_state: TextInputManagerState,
    pub _input_method_state: InputMethodManagerState,
    pub _virtual_keyboard_state: VirtualKeyboardManagerState,
    pub session_lock_state: SessionLockManagerState,
    pub idle_notifier_state: IdleNotifierState<Self>,
    pub _idle_inhibit_manager_state: IdleInhibitManagerState,
    pub idle_inhibitors: Vec<WlSurface>,
    pub xdg_activation_state: XdgActivationState,
    pub _cursor_shape_manager_state: CursorShapeManagerState,
    pub _pointer_constraints_state: PointerConstraintsState,
    pub _relative_pointer_manager_state: RelativePointerManagerState,
    pub keyboard_shortcuts_inhibit_state: KeyboardShortcutsInhibitState,
    pub active_shortcut_inhibitors: Vec<KeyboardShortcutsInhibitor>,
    pub _screencopy_manager_state: ScreencopyManagerState,
    pub pending_screencopies: Vec<PendingScreencopy>,
    pub popups: PopupManager,

    pub locked: bool,
    pub lock_surface: Option<LockSurface>,

    pub seat: Seat<Self>,
    pub space: Space<Window>,
    pub output: Output,
    pub output_global: GlobalId,
    pub output_size: Size<i32, Logical>,

    pub settings: CompSettings,
    pub settings_mtime: Option<SystemTime>,
    pub keybinds: Vec<KeyBinding>,
    pub keybinds_mtime: Option<SystemTime>,
    pub last_settings_poll: Instant,

    pub layout_mode: LayoutMode,
    pub layout_config: LayoutConfig,
    /// Usable zone at the time of the last `retile()`. Layer surfaces commit every
    /// frame while animating (drawer, OSD, translate popup); retiling on those
    /// commits re-sent a configure to every client 120x/s and made app UIs flicker.
    pub layout_zone: Option<Rectangle<i32, Logical>>,
    /// Workspaces 0..9 (displayed as 1..9); each workspace holds its ordered managed windows.
    pub workspaces: [Vec<ManagedWindow>; WORKSPACE_COUNT],
    pub active_ws: usize,
    pub focused_idx: [Option<usize>; WORKSPACE_COUNT],
    pub next_window_id: u64,
    pub pointer_location: Point<f64, Logical>,
    pub cursor_status: CursorImageStatus,
    pub active_grab: Option<InteractiveGrab>,
}

impl NeuzotCompState {
    pub fn new(
        dh: DisplayHandle,
        loop_handle: LoopHandle<'static, Self>,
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
        let viewporter_state = ViewporterState::new::<Self>(&dh);
        let fractional_scale_manager_state = FractionalScaleManagerState::new::<Self>(&dh);
        let presentation_state =
            PresentationState::new::<Self>(&dh, Clock::<Monotonic>::new().id() as u32);
        let single_pixel_buffer_state = SinglePixelBufferState::new::<Self>(&dh);
        let alpha_modifier_state = AlphaModifierState::new::<Self>(&dh);
        let output_manager_state = OutputManagerState::new_with_xdg_output::<Self>(&dh);
        let mut seat_state = SeatState::new();
        let data_device_state = DataDeviceState::new::<Self>(&dh);
        let primary_selection_state = PrimarySelectionState::new::<Self>(&dh);
        let data_control_state =
            DataControlState::new::<Self, _>(&dh, Some(&primary_selection_state), |_| true);

        let text_input_state = TextInputManagerState::new::<Self>(&dh);
        let input_method_state = InputMethodManagerState::new::<Self, _>(&dh, |_| true);
        let virtual_keyboard_state = VirtualKeyboardManagerState::new::<Self, _>(&dh, |_| true);
        let session_lock_state = SessionLockManagerState::new::<Self, _>(&dh, |_| true);
        let idle_notifier_state = IdleNotifierState::new(&dh, loop_handle.clone());
        let idle_inhibit_manager_state = IdleInhibitManagerState::new::<Self>(&dh);
        let xdg_activation_state = XdgActivationState::new::<Self>(&dh);
        let cursor_shape_manager_state = CursorShapeManagerState::new::<Self>(&dh);
        let pointer_constraints_state = PointerConstraintsState::new::<Self>(&dh);
        let relative_pointer_manager_state = RelativePointerManagerState::new::<Self>(&dh);
        let keyboard_shortcuts_inhibit_state = KeyboardShortcutsInhibitState::new::<Self>(&dh);
        let screencopy_manager_state = ScreencopyManagerState::new::<Self>(&dh);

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
        let output_global = output.create_global::<Self>(&dh);

        let mut space = Space::default();
        space.map_output(&output, (0, 0));

        let (settings, settings_mtime) = load_comp_settings();
        let (keybinds, keybinds_mtime) = load_keybinds();
        let layout_mode =
            cli_layout_override.unwrap_or_else(|| to_layout_mode(settings.default_layout));
        let layout_config = to_layout_config(&settings);

        Self {
            display_handle: dh,
            loop_handle,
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
            drm_syncobj_state: None,
            _viewporter_state: viewporter_state,
            _fractional_scale_manager_state: fractional_scale_manager_state,
            _presentation_state: presentation_state,
            _single_pixel_buffer_state: single_pixel_buffer_state,
            _alpha_modifier_state: alpha_modifier_state,
            _output_manager_state: output_manager_state,
            seat_state,
            data_device_state,
            primary_selection_state,
            data_control_state,
            _text_input_state: text_input_state,
            _input_method_state: input_method_state,
            _virtual_keyboard_state: virtual_keyboard_state,
            session_lock_state,
            idle_notifier_state,
            _idle_inhibit_manager_state: idle_inhibit_manager_state,
            idle_inhibitors: Vec::new(),
            xdg_activation_state,
            _cursor_shape_manager_state: cursor_shape_manager_state,
            _pointer_constraints_state: pointer_constraints_state,
            _relative_pointer_manager_state: relative_pointer_manager_state,
            keyboard_shortcuts_inhibit_state,
            active_shortcut_inhibitors: Vec::new(),
            _screencopy_manager_state: screencopy_manager_state,
            pending_screencopies: Vec::new(),
            popups: PopupManager::default(),
            locked: false,
            lock_surface: None,
            seat,
            space,
            output,
            output_global,
            output_size: initial_size,
            settings,
            settings_mtime,
            keybinds,
            keybinds_mtime,
            last_settings_poll: Instant::now(),
            layout_mode,
            layout_config,
            layout_zone: None,
            workspaces: std::array::from_fn(|_| Vec::new()),
            active_ws: 0,
            focused_idx: [None; WORKSPACE_COUNT],
            next_window_id: 1,
            pointer_location: Point::from((
                initial_size.w as f64 / 2.0,
                initial_size.h as f64 / 2.0,
            )),
            cursor_status: CursorImageStatus::default_named(),
            active_grab: None,
        }
    }

    pub fn notify_activity(&mut self) {
        self.idle_notifier_state.notify_activity(&self.seat);
    }

    pub fn refresh_idle_inhibit(&mut self) {
        self.idle_inhibitors.retain(|s| s.is_alive());
        self.idle_notifier_state
            .set_is_inhibited(!self.idle_inhibitors.is_empty());
    }

    pub fn shortcuts_inhibited_for_focused(&self) -> bool {
        let Some(focused) = self
            .seat
            .get_keyboard()
            .and_then(|kb| kb.current_focus())
        else {
            return false;
        };
        self.active_shortcut_inhibitors
            .iter()
            .any(|inh| inh.is_active() && inh.wl_surface().is_alive() && *inh.wl_surface() == focused)
    }

    pub fn init_drm_syncobj(&mut self, dh: &DisplayHandle, device: DrmDeviceFd) {
        if supports_syncobj_eventfd(&device) {
            self.drm_syncobj_state = Some(DrmSyncobjState::new::<Self>(dh, device));
            info!("Enabled wp_linux_drm_syncobj_v1 (Explicit Sync)");
        } else {
            warn!("DRM device does not support syncobj eventfd; wp_linux_drm_syncobj_v1 disabled");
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

    pub fn active_windows(&self) -> &[ManagedWindow] {
        &self.workspaces[self.active_ws]
    }

    pub fn focused_entry(&self) -> Option<&ManagedWindow> {
        let ws = self.active_ws;
        self.focused_idx[ws].and_then(|i| self.workspaces[ws].get(i))
    }

    pub fn focused_window(&self) -> Option<&Window> {
        self.focused_entry().map(|e| &e.window)
    }

    pub fn window_app_id_and_title(&self, win: &Window) -> (String, String) {
        if let Some(toplevel) = win.toplevel() {
            with_states(toplevel.wl_surface(), |states| {
                states
                    .data_map
                    .get::<XdgToplevelSurfaceData>()
                    .map(|d| {
                        let guard = d.lock().unwrap();
                        (
                            guard.app_id.clone().unwrap_or_default(),
                            guard.title.clone().unwrap_or_default(),
                        )
                    })
                    .unwrap_or_default()
            })
        } else if let Some(x11) = win.x11_surface() {
            (x11.class(), x11.title())
        } else {
            (String::new(), String::new())
        }
    }

    pub fn find_window_by_surface(&self, surface: &WlSurface) -> Option<Window> {
        self.workspaces
            .iter()
            .flat_map(|ws| ws.iter())
            .find(|e| e.window.wl_surface().is_some_and(|s| s.as_ref() == surface))
            .map(|e| e.window.clone())
    }

    pub fn find_window_id_by_surface(&self, surface: &WlSurface) -> Option<u64> {
        self.workspaces
            .iter()
            .flat_map(|ws| ws.iter())
            .find(|e| e.window.wl_surface().is_some_and(|s| s.as_ref() == surface))
            .map(|e| e.id)
    }

    pub fn find_window_id_by_x11(&self, x11: &smithay::xwayland::X11Surface) -> Option<u64> {
        self.workspaces
            .iter()
            .flat_map(|ws| ws.iter())
            .find(|e| e.window.x11_surface() == Some(x11))
            .map(|e| e.id)
    }

    pub fn poll_settings_reload(&mut self) {
        if self.last_settings_poll.elapsed() < Duration::from_millis(500) {
            return;
        }
        self.last_settings_poll = Instant::now();

        let settings_changed = comp_settings_path()
            .map(|p| fs::metadata(&p).and_then(|m| m.modified()).ok() != self.settings_mtime)
            .unwrap_or(false);
        let keybinds_changed = keybinds_path()
            .map(|p| fs::metadata(&p).and_then(|m| m.modified()).ok() != self.keybinds_mtime)
            .unwrap_or(false);

        if settings_changed || keybinds_changed {
            self.reload_settings();
        }
    }

    pub fn reload_settings(&mut self) {
        let (new_keybinds, kb_mtime) = load_keybinds();
        self.keybinds = new_keybinds;
        self.keybinds_mtime = kb_mtime;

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
                for entry in ws {
                    if let Some(toplevel) = entry.window.toplevel() {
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
        let id = self.next_window_id;
        self.next_window_id += 1;
        let ws = self.active_ws;
        self.workspaces[ws].push(ManagedWindow {
            id,
            window,
            floating: false,
            fullscreen: false,
            floating_geo: None,
            last_geo: Rectangle::default(),
        });
        self.focused_idx[ws] = Some(self.workspaces[ws].len() - 1);
        self.retile();
    }

    pub fn switch_workspace(&mut self, target: usize) {
        if target >= WORKSPACE_COUNT || target == self.active_ws {
            return;
        }
        self.active_grab = None;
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
        let entry = self.workspaces[cur].remove(idx);
        self.space.unmap_elem(&entry.window);
        if self.workspaces[cur].is_empty() {
            self.focused_idx[cur] = None;
        } else if idx >= self.workspaces[cur].len() {
            self.focused_idx[cur] = Some(self.workspaces[cur].len() - 1);
        }
        self.workspaces[target].push(entry);
        self.focused_idx[target] = Some(self.workspaces[target].len() - 1);
        info!(from = cur + 1, to = target + 1, "Moved window to workspace");
        self.retile();
    }

    pub fn remove_dead_windows(&mut self) {
        let mut changed_active = false;
        for ws in 0..WORKSPACE_COUNT {
            let before = self.workspaces[ws].len();
            self.workspaces[ws].retain(|e| e.window.alive());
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
        if let Some(grab) = &self.active_grab {
            let grab_id = match grab {
                InteractiveGrab::Move { window_id, .. }
                | InteractiveGrab::Resize { window_id, .. } => *window_id,
            };
            let alive = self
                .workspaces
                .iter()
                .flat_map(|ws| ws.iter())
                .any(|e| e.id == grab_id);
            if !alive {
                self.active_grab = None;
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
        self.refresh_idle_inhibit();
        self.active_shortcut_inhibitors
            .retain(|inh| inh.wl_surface().is_alive());
    }

    pub fn toggle_floating(&mut self) {
        let ws = self.active_ws;
        let Some(idx) = self.focused_idx[ws] else {
            return;
        };
        let zone = self.non_exclusive_zone();
        if let Some(entry) = self.workspaces[ws].get_mut(idx) {
            if entry.fullscreen {
                entry.fullscreen = false;
            }
            entry.floating = !entry.floating;
            if entry.floating && entry.floating_geo.is_none() {
                entry.floating_geo = Some(default_floating_geometry(zone));
            }
            info!(id = entry.id, floating = entry.floating, "Toggled floating");
        }
        self.retile();
    }

    pub fn toggle_fullscreen(&mut self) {
        let ws = self.active_ws;
        let Some(idx) = self.focused_idx[ws] else {
            return;
        };
        let target_fs = !self.workspaces[ws][idx].fullscreen;
        if target_fs {
            for (i, entry) in self.workspaces[ws].iter_mut().enumerate() {
                entry.fullscreen = i == idx;
            }
        } else {
            self.workspaces[ws][idx].fullscreen = false;
        }
        info!(
            id = self.workspaces[ws][idx].id,
            fullscreen = target_fs,
            "Toggled fullscreen"
        );
        self.retile();
    }

    pub fn set_window_fullscreen(&mut self, surface: &WlSurface, fullscreen: bool) {
        let mut found = None;
        for (ws_idx, ws) in self.workspaces.iter().enumerate() {
            if let Some(idx) = ws
                .iter()
                .position(|e| e.window.wl_surface().is_some_and(|s| s.as_ref() == surface))
            {
                found = Some((ws_idx, idx));
                break;
            }
        }
        let Some((ws_idx, idx)) = found else {
            return;
        };
        if fullscreen {
            for (i, entry) in self.workspaces[ws_idx].iter_mut().enumerate() {
                entry.fullscreen = i == idx;
            }
        } else {
            self.workspaces[ws_idx][idx].fullscreen = false;
        }
        if ws_idx == self.active_ws {
            self.retile();
        }
    }

    pub fn begin_interactive_move(&mut self, window_id: u64) {
        let ws = self.active_ws;
        let Some(idx) = self.workspaces[ws].iter().position(|e| e.id == window_id) else {
            return;
        };
        let current_geo = self
            .space
            .element_geometry(&self.workspaces[ws][idx].window)
            .unwrap_or(self.workspaces[ws][idx].last_geo);
        let zone = self.non_exclusive_zone();
        let entry = &mut self.workspaces[ws][idx];
        if entry.fullscreen {
            entry.fullscreen = false;
        }
        if !entry.floating {
            entry.floating = true;
            entry.floating_geo = Some(if current_geo.size.w > 0 && current_geo.size.h > 0 {
                current_geo
            } else {
                default_floating_geometry(zone)
            });
        }
        let initial_geo = entry.floating_geo.unwrap_or(current_geo);
        self.focused_idx[ws] = Some(idx);
        self.active_grab = Some(InteractiveGrab::Move {
            window_id,
            initial_pointer: self.pointer_location,
            initial_geo,
        });
        self.retile();
    }

    pub fn begin_interactive_resize(&mut self, window_id: u64, edges: ResizeEdges) {
        let ws = self.active_ws;
        let Some(idx) = self.workspaces[ws].iter().position(|e| e.id == window_id) else {
            return;
        };
        let current_geo = self
            .space
            .element_geometry(&self.workspaces[ws][idx].window)
            .unwrap_or(self.workspaces[ws][idx].last_geo);
        let zone = self.non_exclusive_zone();
        let entry = &mut self.workspaces[ws][idx];
        if entry.fullscreen {
            entry.fullscreen = false;
        }
        if !entry.floating {
            entry.floating = true;
            entry.floating_geo = Some(if current_geo.size.w > 0 && current_geo.size.h > 0 {
                current_geo
            } else {
                default_floating_geometry(zone)
            });
        }
        let initial_geo = entry.floating_geo.unwrap_or(current_geo);
        self.focused_idx[ws] = Some(idx);
        self.active_grab = Some(InteractiveGrab::Resize {
            window_id,
            initial_pointer: self.pointer_location,
            initial_geo,
            edges,
        });
        self.retile();
    }

    pub fn update_interactive_grab(&mut self) -> bool {
        let Some(grab) = self.active_grab.clone() else {
            return false;
        };
        let ws = self.active_ws;
        match grab {
            InteractiveGrab::Move {
                window_id,
                initial_pointer,
                initial_geo,
            } => {
                let dx = (self.pointer_location.x - initial_pointer.x).round() as i32;
                let dy = (self.pointer_location.y - initial_pointer.y).round() as i32;
                let new_geo = Rectangle::new(
                    Point::from((initial_geo.loc.x + dx, initial_geo.loc.y + dy)),
                    initial_geo.size,
                );
                if let Some(entry) = self.workspaces[ws].iter_mut().find(|e| e.id == window_id) {
                    entry.floating_geo = Some(new_geo);
                    entry.last_geo = new_geo;
                    self.space.map_element(entry.window.clone(), new_geo.loc, true);
                    if let Some(x11) = entry.window.x11_surface() {
                        let _ = x11.configure(new_geo);
                    }
                }
            }
            InteractiveGrab::Resize {
                window_id,
                initial_pointer,
                initial_geo,
                edges,
            } => {
                let dx = (self.pointer_location.x - initial_pointer.x).round() as i32;
                let dy = (self.pointer_location.y - initial_pointer.y).round() as i32;

                let mut x = initial_geo.loc.x;
                let mut y = initial_geo.loc.y;
                let mut w = initial_geo.size.w;
                let mut h = initial_geo.size.h;

                if edges.right {
                    w = (initial_geo.size.w + dx).max(MIN_WINDOW_W);
                }
                if edges.left {
                    let new_w = (initial_geo.size.w - dx).max(MIN_WINDOW_W);
                    x = initial_geo.loc.x + (initial_geo.size.w - new_w);
                    w = new_w;
                }
                if edges.bottom {
                    h = (initial_geo.size.h + dy).max(MIN_WINDOW_H);
                }
                if edges.top {
                    let new_h = (initial_geo.size.h - dy).max(MIN_WINDOW_H);
                    y = initial_geo.loc.y + (initial_geo.size.h - new_h);
                    h = new_h;
                }

                let new_geo = Rectangle::new(Point::from((x, y)), Size::from((w, h)));
                if let Some(entry) = self.workspaces[ws].iter_mut().find(|e| e.id == window_id) {
                    entry.floating_geo = Some(new_geo);
                    entry.last_geo = new_geo;
                    if let Some(toplevel) = entry.window.toplevel() {
                        toplevel.with_pending_state(|state| {
                            state.size = Some(new_geo.size);
                            state.states.set(xdg_toplevel::State::Resizing);
                        });
                        toplevel.send_configure();
                    } else if let Some(x11) = entry.window.x11_surface() {
                        let _ = x11.configure(new_geo);
                    }
                    self.space.map_element(entry.window.clone(), new_geo.loc, true);
                }
            }
        }
        true
    }

    pub fn end_interactive_grab(&mut self) -> bool {
        let Some(grab) = self.active_grab.take() else {
            return false;
        };
        if let InteractiveGrab::Resize { window_id, .. } = grab {
            let ws = self.active_ws;
            if let Some(entry) = self.workspaces[ws].iter().find(|e| e.id == window_id) {
                if let Some(toplevel) = entry.window.toplevel() {
                    toplevel.with_pending_state(|state| {
                        state.states.unset(xdg_toplevel::State::Resizing);
                    });
                    toplevel.send_configure();
                }
            }
        }
        self.retile();
        true
    }

    pub fn retile(&mut self) {
        let zone = self.non_exclusive_zone();
        self.layout_zone = Some(zone);
        let output_rect = Rectangle::from_size(self.output_size);
        let ws = self.active_ws;

        let specs: Vec<WindowLayoutSpec> = self.workspaces[ws]
            .iter()
            .map(|e| WindowLayoutSpec {
                floating: e.floating,
                fullscreen: e.fullscreen,
                floating_geo: e.floating_geo,
            })
            .collect();

        let rects = compute_workspace_layout(
            self.layout_mode,
            zone,
            output_rect,
            &specs,
            self.layout_config,
        );

        let focused = self.focused_idx[ws];
        for (i, (entry, &rect)) in self.workspaces[ws].iter_mut().zip(rects.iter()).enumerate() {
            let is_focused = focused == Some(i);
            entry.last_geo = rect;
            if entry.floating && entry.floating_geo.is_none() {
                entry.floating_geo = Some(rect);
            }

            if let Some(toplevel) = entry.window.toplevel() {
                toplevel.with_pending_state(|state| {
                    state.size = Some(rect.size);
                    if entry.fullscreen {
                        state.states.set(xdg_toplevel::State::Fullscreen);
                        state.states.unset(xdg_toplevel::State::TiledLeft);
                        state.states.unset(xdg_toplevel::State::TiledRight);
                        state.states.unset(xdg_toplevel::State::TiledTop);
                        state.states.unset(xdg_toplevel::State::TiledBottom);
                    } else if entry.floating {
                        state.states.unset(xdg_toplevel::State::Fullscreen);
                        state.states.unset(xdg_toplevel::State::TiledLeft);
                        state.states.unset(xdg_toplevel::State::TiledRight);
                        state.states.unset(xdg_toplevel::State::TiledTop);
                        state.states.unset(xdg_toplevel::State::TiledBottom);
                    } else {
                        state.states.unset(xdg_toplevel::State::Fullscreen);
                        state.states.set(xdg_toplevel::State::TiledLeft);
                        state.states.set(xdg_toplevel::State::TiledRight);
                        state.states.set(xdg_toplevel::State::TiledTop);
                        state.states.set(xdg_toplevel::State::TiledBottom);
                    }
                    if is_focused {
                        state.states.set(xdg_toplevel::State::Activated);
                    } else {
                        state.states.unset(xdg_toplevel::State::Activated);
                    }
                });
                toplevel.send_configure();
            } else if let Some(x11) = entry.window.x11_surface() {
                let _ = x11.configure(rect);
                let _ = x11.set_activated(is_focused);
                let _ = x11.set_fullscreen(entry.fullscreen);
            }
        }

        // Map elements in z-order: tiled (bottom) -> floating (middle, focused on top) -> fullscreen (top).
        for entry in &self.workspaces[ws] {
            if !entry.floating && !entry.fullscreen {
                self.space
                    .map_element(entry.window.clone(), entry.last_geo.loc, false);
            }
        }
        for (i, entry) in self.workspaces[ws].iter().enumerate() {
            if entry.floating && !entry.fullscreen && focused != Some(i) {
                self.space
                    .map_element(entry.window.clone(), entry.last_geo.loc, true);
            }
        }
        if let Some(fi) = focused {
            if let Some(entry) = self.workspaces[ws].get(fi) {
                if entry.floating && !entry.fullscreen {
                    self.space
                        .map_element(entry.window.clone(), entry.last_geo.loc, true);
                }
            }
        }
        for entry in &self.workspaces[ws] {
            if entry.fullscreen {
                self.space
                    .map_element(entry.window.clone(), entry.last_geo.loc, true);
            }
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
                    .and_then(|e| e.window.wl_surface())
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
            let local = pos - loc.to_f64();
            w.surface_under(local, WindowSurfaceType::ALL)
                .map(|(s, surf_loc)| (s, (loc + surf_loc).to_f64()))
                .or_else(|| w.wl_surface().map(|s| (s.into_owned(), loc.to_f64())))
        })
    }

    pub fn window_id_under(&self, pos: Point<f64, Logical>) -> Option<u64> {
        let (win, _) = self.space.element_under(pos)?;
        let ws = self.active_ws;
        self.workspaces[ws]
            .iter()
            .find(|e| &e.window == win)
            .map(|e| e.id)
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
            if let Some(idx) = self.workspaces[ws].iter().position(|e| &e.window == win) {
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

    pub fn focus_direction(&mut self, dir: FocusDirection) {
        let ws = self.active_ws;
        if self.workspaces[ws].len() <= 1 {
            return;
        }
        let cur = self.focused_idx[ws].unwrap_or(0);
        let rects: Vec<Rectangle<i32, Logical>> = self.workspaces[ws]
            .iter()
            .map(|e| self.space.element_geometry(&e.window).unwrap_or(e.last_geo))
            .collect();
        if let Some(next) = find_spatial_neighbor(&rects, cur, dir) {
            self.focused_idx[ws] = Some(next);
            self.retile();
        }
    }

    pub fn focus_by_id(&mut self, id: u64) {
        for ws_idx in 0..WORKSPACE_COUNT {
            if let Some(idx) = self.workspaces[ws_idx].iter().position(|e| e.id == id) {
                if ws_idx != self.active_ws {
                    self.switch_workspace(ws_idx);
                }
                self.focused_idx[ws_idx] = Some(idx);
                self.retile();
                return;
            }
        }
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
        if let Some(entry) = self.focused_idx[ws].and_then(|i| self.workspaces[ws].get(i)) {
            if let Some(toplevel) = entry.window.toplevel() {
                toplevel.send_close();
            } else if let Some(x11) = entry.window.x11_surface() {
                let _ = x11.close();
            }
        }
    }

    pub fn spawn_terminal(&self) {
        info!(socket = %self.socket_name, "Spawning kitty inside neuzot-comp");
        let mut cmd = Command::new("kitty");
        cmd.env("WAYLAND_DISPLAY", &self.socket_name);
        if let Some(d) = self.x11_display {
            cmd.env("DISPLAY", format!(":{d}"));
        } else {
            cmd.env_remove("DISPLAY");
        }
        match cmd.spawn() {
            Ok(child) => {
                info!(pid = child.id(), "kitty spawned");
                reap_in_background(child);
            }
            Err(err) => warn!(%err, "Failed to spawn kitty"),
        }
    }

    pub fn spawn_command(&self, cmdline: &str) {
        info!(socket = %self.socket_name, cmd = %cmdline, "Spawning command inside neuzot-comp");
        let mut cmd = Command::new("sh");
        cmd.arg("-c")
            .arg(cmdline)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .env("WAYLAND_DISPLAY", &self.socket_name);
        if let Some(d) = self.x11_display {
            cmd.env("DISPLAY", format!(":{d}"));
        } else {
            cmd.env_remove("DISPLAY");
        }
        match cmd.spawn() {
            Ok(child) => {
                info!(pid = child.id(), cmd = %cmdline, "Command spawned");
                reap_in_background(child);
            }
            Err(err) => warn!(%err, cmd = %cmdline, "Failed to spawn command"),
        }
    }
}

/// Reap a spawned child so IPC-triggered helpers (`neuzot-drawer ipc ...`,
/// short-lived shell commands) do not accumulate as `<defunct>` zombies.
fn reap_in_background(mut child: std::process::Child) {
    std::thread::spawn(move || {
        let _ = child.wait();
    });
}
