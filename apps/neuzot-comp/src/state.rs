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
        input::ButtonState,
    },
    desktop::{layer_map_for_output, PopupManager, Space, Window, WindowSurfaceType},
    input::{
        pointer::{
            AxisFrame, ButtonEvent, ClickGrab, CursorImageStatus, Focus, GestureHoldBeginEvent,
            GestureHoldEndEvent, GesturePinchBeginEvent, GesturePinchEndEvent,
            GesturePinchUpdateEvent, GestureSwipeBeginEvent, GestureSwipeEndEvent,
            GestureSwipeUpdateEvent, GrabStartData, MotionEvent, PointerGrab, PointerHandle,
            PointerInnerHandle, RelativeMotionEvent,
        },
        Seat, SeatState,
    },
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::{
        calloop::LoopHandle,
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{
            backend::{ClientData, ClientId, DisconnectReason, GlobalId},
            protocol::{wl_seat, wl_surface::WlSurface},
            DisplayHandle, Resource,
        },
    },
    utils::{
        Clock, IsAlive, Logical, Monotonic, Point, Rectangle, Serial, Size, Transform,
        SERIAL_COUNTER,
    },
    wayland::{
        alpha_modifier::AlphaModifierState,
        compositor::{get_parent, with_states, CompositorClientState, CompositorState},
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
            data_device::{cleanup_data_device_selection, DataDeviceState},
            primary_selection::PrimarySelectionState, wlr_data_control::DataControlState,
            SelectionTarget,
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
    xwayland::{xwm::ResizeEdge as X11ResizeEdge, X11Surface, X11Wm},
};
use tracing::{info, warn};

use crate::{
    config::{
        comp_settings_path, keybinds_path, load_comp_settings, load_keybinds,
        resolve_decoration_mode, to_layout_config, KeyBinding,
    },
    layout::{
        compute_workspace_layout, default_floating_geometry, find_spatial_neighbor, FocusDirection,
        LayoutConfig, LayoutMode, WindowLayoutSpec,
    },
    screencopy::{PendingScreencopy, ScreencopyManagerState},
};

pub use neuzot_proto::command::WORKSPACE_COUNT;
const MIN_WINDOW_W: i32 = 160;
const MIN_WINDOW_H: i32 = 120;
mod resize;
mod session;

#[derive(Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
    pub(crate) desktop: crate::ipc::ClientLease,
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {
        self.desktop.disconnect();
    }
}

#[derive(Clone)]
pub struct ManagedWindow {
    pub id: u64,
    pub window: Window,
    pub floating: bool,
    snap: Option<crate::layout::Snap>,
    pub fullscreen: bool,
    pub maximized: bool,
    pub floating_geo: Option<Rectangle<i32, Logical>>,
    scroll_width: Option<i32>,
    row_weight: f64,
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
            xdg_toplevel::ResizeEdge::Top => Self {
                top: true,
                ..Default::default()
            },
            xdg_toplevel::ResizeEdge::Bottom => Self {
                bottom: true,
                ..Default::default()
            },
            xdg_toplevel::ResizeEdge::Left => Self {
                left: true,
                ..Default::default()
            },
            xdg_toplevel::ResizeEdge::TopLeft => Self {
                top: true,
                left: true,
                ..Default::default()
            },
            xdg_toplevel::ResizeEdge::BottomLeft => Self {
                bottom: true,
                left: true,
                ..Default::default()
            },
            xdg_toplevel::ResizeEdge::Right => Self {
                right: true,
                ..Default::default()
            },
            xdg_toplevel::ResizeEdge::TopRight => Self {
                top: true,
                right: true,
                ..Default::default()
            },
            xdg_toplevel::ResizeEdge::BottomRight | xdg_toplevel::ResizeEdge::None => Self {
                bottom: true,
                right: true,
                ..Default::default()
            },
            _ => Self {
                bottom: true,
                right: true,
                ..Default::default()
            },
        }
    }
}

impl From<X11ResizeEdge> for ResizeEdges {
    fn from(edge: X11ResizeEdge) -> Self {
        match edge {
            X11ResizeEdge::Top => Self {
                top: true,
                ..Default::default()
            },
            X11ResizeEdge::Bottom => Self {
                bottom: true,
                ..Default::default()
            },
            X11ResizeEdge::Left => Self {
                left: true,
                ..Default::default()
            },
            X11ResizeEdge::TopLeft => Self {
                top: true,
                left: true,
                ..Default::default()
            },
            X11ResizeEdge::BottomLeft => Self {
                bottom: true,
                left: true,
                ..Default::default()
            },
            X11ResizeEdge::Right => Self {
                right: true,
                ..Default::default()
            },
            X11ResizeEdge::TopRight => Self {
                top: true,
                right: true,
                ..Default::default()
            },
            X11ResizeEdge::BottomRight => Self {
                bottom: true,
                right: true,
                ..Default::default()
            },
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
    session: Option<session::Session>,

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
    pub primary_activity: PrimaryActivity,
    pub primary_selection_state: PrimarySelectionState,
    pub data_control_state: DataControlState,
    pub(crate) clipboard: crate::clipboard::Bridge,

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

    pub overview: bool,
    pub locked: bool,
    pub lock_watchers: crate::ipc::LockWatchers,
    pub(crate) desktop: crate::ipc::Desktop,
    pub(crate) drawer_focus: Option<WlSurface>,
    pub(crate) pending_browser: Option<(u64, neuzot_proto::browser::BrowserCommand, Instant)>,
    pub lock_surface: Option<LockSurface>,

    pub seat: Seat<Self>,
    pub space: Space<Window>,
    pub output: Output,
    pub output_global: GlobalId,
    pub output_size: Size<i32, Logical>,

    pub settings: CompSettings,
    pub pointer_capabilities: neuzot_proto::PointerCapabilities,
    pub wallpaper: crate::wallpaper::Wallpaper,
    pub settings_mtime: Option<SystemTime>,
    pub keybinds: Vec<KeyBinding>,
    pub wheel_remainder: f64,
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
    scroll_offsets: [i32; WORKSPACE_COUNT],
    column_ratios: [Option<f32>; WORKSPACE_COUNT],
    pub focused_idx: [Option<usize>; WORKSPACE_COUNT],
    pub next_window_id: u64,
    pub pointer_location: Point<f64, Logical>,
    pointer_history: std::collections::VecDeque<(u128, Point<f64, Logical>)>,
    pub cursor_status: CursorImageStatus,
    pub active_grab: Option<InteractiveGrab>,
    pub pressed_buttons: Vec<u32>,
    pub(crate) layout_pending: bool,
}

pub struct InteractivePointerGrab {
    start_data: GrabStartData<NeuzotCompState>,
}

impl InteractivePointerGrab {
    fn end_and_restore_focus(
        &mut self,
        data: &mut NeuzotCompState,
        handle: &mut PointerInnerHandle<'_, NeuzotCompState>,
        serial: Serial,
        time: u32,
    ) {
        handle.unset_grab(self, data, serial, time, false);
        let loc = handle.current_location();
        let under = data.surface_under(loc);
        handle.motion(
            data,
            under,
            &MotionEvent {
                location: loc,
                serial,
                time,
            },
        );
        handle.frame(data);
    }
}

impl PointerGrab<NeuzotCompState> for InteractivePointerGrab {
    fn motion(
        &mut self,
        data: &mut NeuzotCompState,
        handle: &mut PointerInnerHandle<'_, NeuzotCompState>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        if data.active_grab.is_none() || data.locked || data.overview {
            self.end_and_restore_focus(data, handle, event.serial, event.time);
            return;
        }
        data.update_interactive_grab();
        handle.motion(data, None, event);
    }

    fn relative_motion(
        &mut self,
        _data: &mut NeuzotCompState,
        _handle: &mut PointerInnerHandle<'_, NeuzotCompState>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        _event: &RelativeMotionEvent,
    ) {
    }

    fn button(
        &mut self,
        data: &mut NeuzotCompState,
        handle: &mut PointerInnerHandle<'_, NeuzotCompState>,
        event: &ButtonEvent,
    ) {
        if data.active_grab.is_none() {
            self.end_and_restore_focus(data, handle, event.serial, event.time);
            return;
        }
        if event.state == ButtonState::Released {
            let initiating_released = self.start_data.button != 0
                && !handle.current_pressed().contains(&self.start_data.button);
            if handle.current_pressed().is_empty() || initiating_released {
                self.end_and_restore_focus(data, handle, event.serial, event.time);
            }
        }
    }

    fn axis(
        &mut self,
        _data: &mut NeuzotCompState,
        _handle: &mut PointerInnerHandle<'_, NeuzotCompState>,
        _details: AxisFrame,
    ) {
    }

    fn frame(
        &mut self,
        data: &mut NeuzotCompState,
        handle: &mut PointerInnerHandle<'_, NeuzotCompState>,
    ) {
        handle.frame(data);
    }

    fn gesture_swipe_begin(
        &mut self,
        _data: &mut NeuzotCompState,
        _handle: &mut PointerInnerHandle<'_, NeuzotCompState>,
        _event: &GestureSwipeBeginEvent,
    ) {
    }

    fn gesture_swipe_update(
        &mut self,
        _data: &mut NeuzotCompState,
        _handle: &mut PointerInnerHandle<'_, NeuzotCompState>,
        _event: &GestureSwipeUpdateEvent,
    ) {
    }

    fn gesture_swipe_end(
        &mut self,
        _data: &mut NeuzotCompState,
        _handle: &mut PointerInnerHandle<'_, NeuzotCompState>,
        _event: &GestureSwipeEndEvent,
    ) {
    }

    fn gesture_pinch_begin(
        &mut self,
        _data: &mut NeuzotCompState,
        _handle: &mut PointerInnerHandle<'_, NeuzotCompState>,
        _event: &GesturePinchBeginEvent,
    ) {
    }

    fn gesture_pinch_update(
        &mut self,
        _data: &mut NeuzotCompState,
        _handle: &mut PointerInnerHandle<'_, NeuzotCompState>,
        _event: &GesturePinchUpdateEvent,
    ) {
    }

    fn gesture_pinch_end(
        &mut self,
        _data: &mut NeuzotCompState,
        _handle: &mut PointerInnerHandle<'_, NeuzotCompState>,
        _event: &GesturePinchEndEvent,
    ) {
    }

    fn gesture_hold_begin(
        &mut self,
        _data: &mut NeuzotCompState,
        _handle: &mut PointerInnerHandle<'_, NeuzotCompState>,
        _event: &GestureHoldBeginEvent,
    ) {
    }

    fn gesture_hold_end(
        &mut self,
        _data: &mut NeuzotCompState,
        _handle: &mut PointerInnerHandle<'_, NeuzotCompState>,
        _event: &GestureHoldEndEvent,
    ) {
    }

    fn start_data(&self) -> &GrabStartData<NeuzotCompState> {
        &self.start_data
    }

    fn unset(&mut self, data: &mut NeuzotCompState) {
        data.finish_interactive_grab();
    }
}

pub(crate) fn surface_belongs_to_toplevel(focus: &WlSurface, toplevel: &WlSurface) -> bool {
    let mut current = Some(focus.clone());
    for _ in 0..32 {
        let Some(surf) = current else {
            return false;
        };
        if surf == *toplevel {
            return true;
        }
        current = get_parent(&surf);
    }
    false
}

/// Preserve focus by counting surviving predecessors. If the selected
/// window itself vanishes prefer its successor, then the last survivor.
fn retain_focused<T>(
    entries: &mut Vec<T>,
    focus: &mut Option<usize>,
    keep: impl Fn(&T) -> bool,
) -> bool {
    let before = entries.len();
    let selected = focus.unwrap_or(0);
    let mut earlier = 0;
    let mut index = 0;
    entries.retain(|entry| {
        let alive = keep(entry);
        if alive && index < selected {
            earlier += 1;
        }
        index += 1;
        alive
    });
    *focus = entries.len().checked_sub(1).map(|last| earlier.min(last));
    entries.len() != before
}

/// Detach vanished entries without calling back into Wayland. A hidden
/// workspace change must not steal keyboard focus on the visible one.
fn prune_workspaces<T>(
    workspaces: &mut [Vec<T>],
    focused: &mut [Option<usize>],
    active: usize,
    grab: &mut Option<InteractiveGrab>,
    id: impl Fn(&T) -> u64,
    keep: impl Fn(&T) -> bool,
) -> (bool, bool) {
    let mut changed_any = false;
    let mut changed_active = false;
    for (ws, (entries, focus)) in workspaces.iter_mut().zip(focused).enumerate() {
        let changed = retain_focused(entries, focus, &keep);
        changed_any |= changed;
        changed_active |= ws == active && changed;
    }
    if let Some(
        InteractiveGrab::Move { window_id, .. } | InteractiveGrab::Resize { window_id, .. },
    ) = grab
    {
        if !workspaces[active].iter().any(|e| id(e) == *window_id) {
            *grab = None;
        }
    }
    (changed_any, changed_active)
}

/// Map spatial neighbors back to workspace indices, skipping non-tiled slots.
fn tile_neighbor(
    tiles: &[(usize, Rectangle<i32, Logical>)],
    current: usize,
    dir: FocusDirection,
) -> Option<usize> {
    let local = tiles.iter().position(|(index, _)| *index == current)?;
    let rects: Vec<_> = tiles.iter().map(|(_, rect)| *rect).collect();
    let next = find_spatial_neighbor(&rects, local, dir)?;
    Some(tiles[next].0)
}

const HISTORY_LIMIT: usize = 512;

// Each record stores the position immediately before a motion event.
fn press_position(
    history: &std::collections::VecDeque<(u128, Point<f64, Logical>)>,
    current: Point<f64, Logical>,
    at: u128,
) -> Option<Point<f64, Logical>> {
    if history.len() == HISTORY_LIMIT && history.front()?.0 > at {
        return None;
    }
    let i = history.partition_point(|(t, _)| *t <= at);
    Some(history.get(i).map_or(current, |(_, pos)| *pos))
}

struct LayerHit {
    drawer: bool,
    pointer: (WlSurface, Point<f64, Logical>),
    keyboard: Option<WlSurface>,
}

fn deactivate(window: &Window) {
    window.set_activated(false);
    if let Some(toplevel) = window.toplevel() {
        toplevel.send_pending_configure();
    }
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
            Some(Transform::Normal),
            None,
            Some((0, 0).into()),
        );
        output.set_preferred(mode);
        let output_global = output.create_global::<Self>(&dh);

        let mut space = Space::default();
        space.map_output(&output, (0, 0));

        let (settings, settings_mtime) = load_comp_settings(None);
        let (keybinds, keybinds_mtime) = load_keybinds(&[]);
        let layout_mode = cli_layout_override.unwrap_or(settings.default_layout);
        let layout_config = to_layout_config(&settings);

        Self {
            display_handle: dh,
            loop_handle,
            start_time: Instant::now(),
            socket_name,
            should_exit: false,
            session: None,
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
            primary_activity: PrimaryActivity::default(),
            primary_selection_state,
            data_control_state,
            clipboard: Default::default(),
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
            overview: false,
            locked: false,
            lock_watchers: Default::default(),
            desktop: Default::default(),
            drawer_focus: None,
            pending_browser: None,
            lock_surface: None,
            seat,
            space,
            output,
            output_global,
            output_size: initial_size,
            settings,
            pointer_capabilities: neuzot_proto::PointerCapabilities::default(),
            wallpaper: crate::wallpaper::Wallpaper::new(),
            settings_mtime,
            keybinds,
            wheel_remainder: 0.0,
            keybinds_mtime,
            last_settings_poll: Instant::now(),
            layout_mode,
            layout_config,
            layout_zone: None,
            workspaces: std::array::from_fn(|_| Vec::new()),
            active_ws: 0,
            scroll_offsets: [0; WORKSPACE_COUNT],
            column_ratios: [None; WORKSPACE_COUNT],
            focused_idx: [None; WORKSPACE_COUNT],
            next_window_id: 1,
            pointer_history: Default::default(),
            pointer_location: Point::from((
                initial_size.w as f64 / 2.0,
                initial_size.h as f64 / 2.0,
            )),
            cursor_status: CursorImageStatus::default_named(),
            active_grab: None,
            pressed_buttons: Vec::new(),
            layout_pending: false,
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
        let Some(focused) = self.seat.get_keyboard().and_then(|kb| kb.current_focus()) else {
            return false;
        };
        self.active_shortcut_inhibitors.iter().any(|inh| {
            inh.is_active() && inh.wl_surface().is_alive() && *inh.wl_surface() == focused
        })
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
                    info!(
                        ?node,
                        formats = formats_vec.len(),
                        "Enabled zwp_linux_dmabuf_v1 with GPU feedback"
                    );
                    self.dmabuf_state
                        .create_global_with_default_feedback::<Self>(dh, &feedback)
                }
                Err(err) => {
                    warn!(
                        ?err,
                        "DmabufFeedbackBuilder failed; falling back to basic dmabuf global"
                    );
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
        } else {
            self.wallpaper.poll();
        }
    }

    pub fn reload_settings(&mut self) {
        self.wallpaper.poll();
        let (new_keybinds, kb_mtime) = load_keybinds(&self.keybinds);
        self.keybinds = new_keybinds;
        self.keybinds_mtime = kb_mtime;

        let (new_settings, mtime) = load_comp_settings(Some(&self.settings));
        self.settings_mtime = mtime;
        if new_settings == self.settings {
            return;
        }
        let deco_changed = new_settings.decoration_mode != self.settings.decoration_mode;
        if self.settings.default_layout != new_settings.default_layout {
            self.apply_layout(new_settings.default_layout);
        }
        if self.settings.master_ratio != new_settings.master_ratio {
            self.column_ratios.fill(None);
        }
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
        self.output
            .change_current_state(Some(mode), None, None, None);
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
        self.manage_window(window, false, false);
    }

    fn manage_window(&mut self, window: Window, maximized: bool, fullscreen: bool) {
        if let Some(toplevel) = window.toplevel() {
            let mode = resolve_decoration_mode(self.settings.decoration_mode, None);
            toplevel.with_pending_state(|state| {
                state.decoration_mode = Some(mode);
            });
        }
        let id = self.next_window_id;
        self.next_window_id += 1;
        let ws = self.active_ws;
        let zone = self.non_exclusive_zone();
        let mut initial = default_floating_geometry(zone);
        let offset = (self.workspaces[ws].len() % 5) as i32 * 32;
        initial.loc += Point::from((offset, offset));
        let entry = ManagedWindow {
            id,
            window,
            floating: self.layout_mode == LayoutMode::Floating,
            snap: None,
            fullscreen,
            maximized,
            floating_geo: Some(crate::layout::fit_float(initial, zone)),
            scroll_width: None,
            row_weight: 1.0,
            last_geo: Rectangle::default(),
        };
        if let Some(slot) = self.restore_slot(&entry) {
            self.place_restored(entry, slot);
            return;
        }
        self.workspaces[ws].push(entry);
        self.focused_idx[ws] = Some(self.workspaces[ws].len() - 1);
        self.retile();
    }

    pub fn switch_workspace(&mut self, target: usize) {
        if target >= WORKSPACE_COUNT || target == self.active_ws {
            return;
        }
        self.end_interactive_grab();
        if let Some(window) = self.focused_window() {
            deactivate(window);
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

    /// Drop onto a tile to exchange positions, or onto a row to append.
    /// Resolve both IDs before changing any workspace, since the map is asynchronous.
    pub fn map_drop(&mut self, id: u64, target: usize, anchor: Option<u64>) -> bool {
        if target >= WORKSPACE_COUNT || self.locked || self.active_grab.is_some() {
            return false;
        }
        let Some((source, from)) = self.workspaces.iter().enumerate().find_map(|(ws, entries)| {
            entries.iter().position(|e| e.id == id).map(|pos| (ws, pos))
        }) else { return false };
        let to = match anchor {
            Some(other) => {
                let Some(index) = self.workspaces[target].iter().position(|e| e.id == other)
                else { return false };
                index
            }
            None => self.workspaces[target].len(),
        };
        let focused = self.focused_idx[source].and_then(|i| self.workspaces[source].get(i)).map(|e| e.id);
        if source == target {
            if to == self.workspaces[source].len() {
                let entry = self.workspaces[source].remove(from);
                self.workspaces[source].push(entry);
            } else {
                self.workspaces[source].swap(from, to);
            }
        } else {
            let mut entry = self.workspaces[source].remove(from);
            if source == self.active_ws {
                deactivate(&entry.window);
                self.space.unmap_elem(&entry.window);
            }
            entry.fullscreen = false;
            entry.maximized = false;
            let keep = self.focused_idx[target].map(|idx| idx + usize::from(idx >= to));
            self.workspaces[target].insert(to, entry);
            self.focused_idx[target] = keep.or(Some(to));
        }
        let remaining = &self.workspaces[source];
        self.focused_idx[source] = remaining.iter().position(|e| Some(e.id) == focused)
            .or_else(|| (!remaining.is_empty()).then(|| from.min(remaining.len() - 1)));
        if source == self.active_ws || target == self.active_ws {
            self.retile();
        } else {
            self.desktop.changed();
        }
        true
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
        self.end_interactive_grab();
        let entry = self.workspaces[cur].remove(idx);
        deactivate(&entry.window);
        self.space.unmap_elem(&entry.window);
        if self.workspaces[cur].is_empty() {
            self.focused_idx[cur] = None;
        } else if idx >= self.workspaces[cur].len() {
            self.focused_idx[cur] = Some(self.workspaces[cur].len() - 1);
        }
        for other in &mut self.workspaces[target] {
            other.fullscreen = false;
            other.maximized = false;
        }
        self.workspaces[target].push(entry);
        self.focused_idx[target] = Some(self.workspaces[target].len() - 1);
        info!(from = cur + 1, to = target + 1, "Moved window to workspace");
        self.retile();
    }

    // During wl_client_destroy the client may already be gone while sibling
    // resources still report is_alive(). Do not send focus/configure events
    // or walk output/popup trees from the xdg_toplevel destructor.
    pub(crate) fn detach_toplevel(&mut self, id: u64) {
        self.prune_windows(Some(id));
    }

    pub fn remove_window_by_id(&mut self, id: u64) {
        // XWayland unmaps can arrive before the X11 handle is destroyed.
        if let Some(entry) = self.active_windows().iter().find(|e| e.id == id) {
            let window = entry.window.clone();
            self.space.unmap_elem(&window);
        }
        self.prune_windows(Some(id));
        self.finish_destroyed_windows();
    }

    pub fn remove_dead_windows(&mut self) {
        self.prune_windows(None);
        self.finish_destroyed_windows();
        self.refresh_idle_inhibit();
        self.active_shortcut_inhibitors
            .retain(|inh| inh.wl_surface().is_alive());
    }

    fn prune_windows(&mut self, removed: Option<u64>) {
        let (changed, active) = prune_workspaces(
            &mut self.workspaces,
            &mut self.focused_idx,
            self.active_ws,
            &mut self.active_grab,
            |e| e.id,
            |e| Some(e.id) != removed && e.window.alive(),
        );
        self.layout_pending |= active;
        if changed {
            self.desktop.changed();
        }
    }

    pub(crate) fn mirror_selection(&mut self, ty: SelectionTarget, types: Option<Vec<String>>) {
        if let Some(xwm) = self.xwm.as_mut() {
            if let Err(err) = xwm.new_selection(ty, types) {
                warn!(?err, ?ty, "Failed to mirror selection to XWayland");
            }
        }
    }

    // An implicit owner exit can make a confirmed copy eligible. An
    // explicit clear goes through SelectionHandler and revokes eligibility.
    pub(crate) fn finish_client_dispatch(&mut self) {
        if cleanup_data_device_selection(&self.display_handle, &self.seat) {
            self.clipboard_owner_gone(crate::clipboard::Origin::Wayland);
        }
        self.dispatch_clipboard();
        self.finish_destroyed_windows();
        self.poll_session();
        self.flush_desktop();
    }

    fn finish_destroyed_windows(&mut self) {
        if !std::mem::take(&mut self.layout_pending) {
            return;
        }
        self.popups.cleanup();
        let dead: Vec<_> = self
            .space
            .elements()
            .filter(|w| !w.alive())
            .cloned()
            .collect();
        for window in dead {
            self.space.unmap_elem(&window);
        }
        if let Some(keyboard) = self.seat.get_keyboard() {
            if keyboard
                .grab_start_data()
                .and_then(|g| g.focus)
                .is_some_and(|s| !s.is_alive())
            {
                keyboard.unset_grab(self);
            }
        }
        if let Some(pointer) = self.seat.get_pointer() {
            let dead_focus = pointer
                .grab_start_data()
                .and_then(|g| g.focus)
                .is_some_and(|(s, _)| !s.is_alive());
            let orphaned_interactive = self.active_grab.is_none()
                && pointer
                    .with_grab(|_, g| g.is::<InteractivePointerGrab>())
                    .unwrap_or(false);
            if dead_focus || orphaned_interactive {
                pointer.unset_grab(self, SERIAL_COUNTER.next_serial(), self.elapsed_msec());
            }
        }
        self.retile();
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
            entry.maximized = false;
            entry.floating = !entry.floating;
            if entry.floating && entry.floating_geo.is_none() {
                entry.floating_geo = Some(default_floating_geometry(zone));
            }
            info!(id = entry.id, floating = entry.floating, "Toggled floating");
        }
        self.retile();
    }

    pub fn toggle_maximized(&mut self) {
        let ws = self.active_ws;
        let Some(entry) = self.focused_idx[ws].and_then(|idx| self.workspaces[ws].get_mut(idx))
        else {
            return;
        };
        entry.fullscreen = false;
        entry.maximized = !entry.maximized;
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
            for entry in self.workspaces[ws].iter_mut() {
                entry.fullscreen = false;
            }
        }
        info!(
            id = self.workspaces[ws][idx].id,
            fullscreen = target_fs,
            "Toggled fullscreen"
        );
        self.retile();
    }

    pub fn set_window_fullscreen(&mut self, surface: &WlSurface, fullscreen: bool) {
        if self.defer_window_state(surface, None, Some(fullscreen)) {
            return;
        }
        self.set_window_state(surface, fullscreen, |e| &mut e.fullscreen);
    }

    pub fn set_window_maximized(&mut self, surface: &WlSurface, maximized: bool) {
        if self.defer_window_state(surface, Some(maximized), None) {
            return;
        }
        self.set_window_state(surface, maximized, |e| &mut e.maximized);
    }

    fn set_window_state(
        &mut self,
        surface: &WlSurface,
        enabled: bool,
        flag: fn(&mut ManagedWindow) -> &mut bool,
    ) {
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
        if enabled {
            self.focused_idx[ws_idx] = Some(idx);
            for (i, entry) in self.workspaces[ws_idx].iter_mut().enumerate() {
                if i != idx {
                    entry.fullscreen = false;
                    entry.maximized = false;
                }
            }
        }
        let entry = &mut self.workspaces[ws_idx][idx];
        *flag(entry) = enabled;
        if ws_idx == self.active_ws {
            let id = entry.id;
            self.retile_with_ack(Some(id));
        } else if let Some(toplevel) = entry.window.toplevel() {
            // Acknowledge the request even when the workspace is hidden.
            toplevel.send_configure();
        }
    }

    pub(crate) fn elapsed_msec(&self) -> u32 {
        self.start_time.elapsed().as_millis() as u32
    }

    pub fn record_pointer_button(&mut self, button: u32, state: ButtonState) {
        match state {
            ButtonState::Pressed => {
                if !self.pressed_buttons.contains(&button) {
                    self.pressed_buttons.push(button);
                }
            }
            ButtonState::Released => {
                self.pressed_buttons.retain(|b| *b != button);
            }
        }
    }

    pub fn release_all_pointer_buttons_and_grabs(&mut self, clear_focus: bool) {
        let time = self.elapsed_msec();
        let pressed = std::mem::take(&mut self.pressed_buttons);
        if let Some(pointer) = self.seat.get_pointer() {
            for button in &pressed {
                pointer.button(
                    self,
                    &ButtonEvent {
                        serial: SERIAL_COUNTER.next_serial(),
                        time,
                        button: *button,
                        state: ButtonState::Released,
                    },
                );
            }
            if !pressed.is_empty() {
                pointer.frame(self);
            }
            let focus = if clear_focus {
                None
            } else {
                self.surface_under(self.pointer_location)
            };
            pointer.motion(
                self,
                focus,
                &MotionEvent {
                    location: self.pointer_location,
                    serial: SERIAL_COUNTER.next_serial(),
                    time,
                },
            );
            pointer.frame(self);
            if pointer.is_grabbed() {
                pointer.unset_grab(self, SERIAL_COUNTER.next_serial(), time);
            }
        }
        self.finish_interactive_grab();
    }

    pub fn validate_wayland_grab(
        &self,
        wl_seat: &wl_seat::WlSeat,
        surface: &WlSurface,
        serial: Serial,
    ) -> Option<(PointerHandle<Self>, GrabStartData<Self>)> {
        if self.locked || self.overview || self.active_grab.is_some() {
            return None;
        }
        let seat = Seat::<Self>::from_resource(wl_seat)?;
        if seat != self.seat {
            return None;
        }
        let pointer = seat.get_pointer()?;
        if !pointer.has_grab(serial) {
            return None;
        }
        let start_data = pointer
            .with_grab(|_, grab| grab.is::<ClickGrab<Self>>().then(|| grab.start_data().clone()))
            .flatten()?;
        if !self.pressed_buttons.contains(&start_data.button) {
            return None;
        }
        let (focus_surf, _) = start_data.focus.as_ref()?;
        if !surface_belongs_to_toplevel(focus_surf, surface) {
            return None;
        }
        Some((pointer, start_data))
    }

    pub fn validate_x11_grab(
        &self,
        window: &X11Surface,
        x11_button: u32,
    ) -> Option<(PointerHandle<Self>, Serial, GrabStartData<Self>)> {
        if self.locked || self.overview || self.active_grab.is_some() {
            return None;
        }
        let win_surface = window.wl_surface()?;
        let pointer = self.seat.get_pointer()?;
        let (serial, mut start_data) = pointer
            .with_grab(|serial, grab| {
                grab.is::<ClickGrab<Self>>()
                    .then(|| (serial, grab.start_data().clone()))
            })
            .flatten()?;
        if x11_button == 0 {
            if !self.pressed_buttons.contains(&start_data.button) {
                return None;
            }
        } else {
            let evdev_btn = crate::xwayland::x11_button_to_evdev(x11_button)?;
            if !self.pressed_buttons.contains(&evdev_btn) {
                return None;
            }
            start_data.button = evdev_btn;
        }
        let (focus_surf, _) = start_data.focus.as_ref()?;
        if !surface_belongs_to_toplevel(focus_surf, &win_surface) {
            return None;
        }
        Some((pointer, serial, start_data))
    }

    pub fn begin_interactive_move(
        &mut self,
        window_id: u64,
        pointer: &PointerHandle<Self>,
        serial: Serial,
        start_data: GrabStartData<Self>,
    ) -> bool {
        if self.locked || self.overview {
            return false;
        }
        let ws = self.active_ws;
        let Some(idx) = self.workspaces[ws].iter().position(|e| e.id == window_id) else {
            return false;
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
        entry.maximized = false;
        if !entry.floating {
            entry.floating = true;
            entry.floating_geo = Some(if current_geo.size.w > 0 && current_geo.size.h > 0 {
                current_geo
            } else {
                default_floating_geometry(zone)
            });
        }
        let mut initial_geo = crate::layout::fit_float(entry.floating_geo.unwrap_or(current_geo), zone);
        if entry.snap.take().is_some() || initial_geo != entry.last_geo {
            initial_geo.loc.x = self.pointer_location.x as i32 - initial_geo.size.w / 2;
            initial_geo.loc.y = self.pointer_location.y as i32 - 24;
            entry.floating_geo = Some(initial_geo);
        }
        self.focused_idx[ws] = Some(idx);
        self.active_grab = Some(InteractiveGrab::Move {
            window_id,
            initial_pointer: self.pointer_location,
            initial_geo,
        });
        self.retile();
        pointer.set_grab(
            self,
            InteractivePointerGrab { start_data },
            serial,
            Focus::Clear,
        );
        true
    }

    pub fn begin_interactive_resize(
        &mut self,
        window_id: u64,
        edges: ResizeEdges,
        pointer: &PointerHandle<Self>,
        serial: Serial,
        start_data: GrabStartData<Self>,
    ) -> bool {
        if self.locked || self.overview {
            return false;
        }
        let ws = self.active_ws;
        let Some(idx) = self.workspaces[ws].iter().position(|e| e.id == window_id) else {
            return false;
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
        entry.maximized = false;
        if !entry.floating && self.layout_mode != LayoutMode::Scroller {
            entry.floating = true;
            entry.floating_geo = Some(if current_geo.size.w > 0 && current_geo.size.h > 0 {
                current_geo
            } else {
                default_floating_geometry(zone)
            });
        }
        let initial_geo = if entry.floating {
            entry.snap = None;
            entry.last_geo
        } else {
            entry.last_geo
        };
        self.focused_idx[ws] = Some(idx);
        self.active_grab = Some(InteractiveGrab::Resize {
            window_id,
            initial_pointer: self.pointer_location,
            initial_geo,
            edges,
        });
        self.retile();
        pointer.set_grab(
            self,
            InteractivePointerGrab { start_data },
            serial,
            Focus::Clear,
        );
        true
    }

    pub fn update_interactive_grab(&mut self) -> bool {
        let Some(grab) = self.active_grab.clone() else {
            return false;
        };
        self.desktop.changed();
        let ws = self.active_ws;
        let zone = self.non_exclusive_zone();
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
                    let new_geo = crate::layout::fit_float(new_geo, zone);
                    entry.floating_geo = Some(new_geo);
                    entry.last_geo = new_geo;
                    self.space
                        .map_element(entry.window.clone(), new_geo.loc, true);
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
                    if !entry.floating && self.layout_mode == LayoutMode::Scroller {
                        if edges.left || edges.right {
                            entry.scroll_width = Some(w);
                            self.retile();
                        }
                        return true;
                    }
                    let new_geo = crate::layout::fit_float(new_geo, zone);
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
                    self.space
                        .map_element(entry.window.clone(), new_geo.loc, true);
                }
            }
        }
        true
    }

    fn finish_interactive_grab(&mut self) -> bool {
        let Some(grab) = self.active_grab.take() else {
            return false;
        };
        if let InteractiveGrab::Move { window_id, initial_geo, initial_pointer } = grab {
            use crate::layout::Snap;
            if initial_pointer != self.pointer_location {
                if let Some(snap) = Snap::at(self.non_exclusive_zone(), self.pointer_location) {
                    if let Some(entry) = self.workspaces[self.active_ws].iter_mut().find(|e| e.id == window_id) {
                        entry.floating_geo = Some(initial_geo);
                        entry.maximized = snap == Snap::Maximize;
                        entry.snap = (!entry.maximized).then_some(snap);
                    }
                }
            }
        }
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

    pub fn end_interactive_grab(&mut self) -> bool {
        let had_grab = self.active_grab.is_some();
        if let Some(pointer) = self.seat.get_pointer() {
            if pointer
                .with_grab(|_, g| g.is::<InteractivePointerGrab>())
                .unwrap_or(false)
            {
                pointer.unset_grab(self, SERIAL_COUNTER.next_serial(), self.elapsed_msec());
                return true;
            }
        }
        if had_grab {
            self.finish_interactive_grab()
        } else {
            false
        }
    }

    pub fn retile(&mut self) {
        self.retile_with_ack(None);
    }

    fn configure_workspace(&mut self, ws: usize, requested: Option<u64>) {
        self.desktop.changed();
        let zone = self.non_exclusive_zone();
        if ws == self.active_ws {
            self.layout_zone = Some(zone);
        }
        let output_rect = Rectangle::from_size(self.output_size);

        // A newly focused client must not receive input behind the old fullscreen surface.
        for (i, entry) in self.workspaces[ws].iter_mut().enumerate() {
            if self.focused_idx[ws] != Some(i) {
                entry.fullscreen = false;
                entry.maximized = false;
            }
        }
        let specs: Vec<WindowLayoutSpec> = self.workspaces[ws]
            .iter()
            .map(|e| WindowLayoutSpec {
                scroll_width: e.scroll_width,
                floating: e.floating,
                fullscreen: e.fullscreen,
                maximized: e.maximized,
                floating_geo: e.snap.map(|snap| snap.rect(zone)).or(e.floating_geo),
            })
            .collect();

        let mut config = self.layout_config;
        if let Some(ratio) = self.column_ratios[ws] {
            config.master_ratio = ratio;
        }
        let mut rects = compute_workspace_layout(
            self.layout_mode,
            zone,
            output_rect,
            &specs,
            self.focused_idx[ws],
            &mut self.scroll_offsets[ws],
            config,
        );
        if self.workspaces[ws].iter().any(|e| e.row_weight != 1.0) {
            resize::fit_rows(self.workspaces[ws].iter().zip(&mut rects)
                .filter(|(e, _)| !e.floating && !e.maximized && !e.fullscreen)
                .map(|(e, rect)| (e.row_weight, rect)));
        }

        let focused = self.focused_idx[ws];
        for (i, (entry, &rect)) in self.workspaces[ws].iter_mut().zip(rects.iter()).enumerate() {
            let is_focused = ws == self.active_ws && focused == Some(i);
            entry.last_geo = rect;

            if let Some(toplevel) = entry.window.toplevel() {
                toplevel.with_pending_state(|state| {
                    state.size = Some(rect.size);
                    let tiled = !entry.floating && !entry.fullscreen && !entry.maximized;
                    for (flag, enabled) in [
                        (xdg_toplevel::State::Maximized, entry.maximized),
                        (xdg_toplevel::State::Fullscreen, entry.fullscreen),
                        (xdg_toplevel::State::TiledLeft, tiled),
                        (xdg_toplevel::State::TiledRight, tiled),
                        (xdg_toplevel::State::TiledTop, tiled),
                        (xdg_toplevel::State::TiledBottom, tiled),
                    ] {
                        if enabled {
                            state.states.set(flag);
                        } else {
                            state.states.unset(flag);
                        }
                    }
                    if is_focused {
                        state.states.set(xdg_toplevel::State::Activated);
                    } else {
                        state.states.unset(xdg_toplevel::State::Activated);
                    }
                });
                if requested == Some(entry.id) {
                    toplevel.send_configure();
                } else {
                    toplevel.send_pending_configure();
                }
            } else if let Some(x11) = entry.window.x11_surface() {
                let _ = x11.configure(rect);
                let _ = x11.set_activated(is_focused);
                let _ = x11.set_fullscreen(entry.fullscreen);
                let _ = x11.set_maximized(entry.maximized);
            }
        }
    }

    fn retile_with_ack(&mut self, requested: Option<u64>) {
        let ws = self.active_ws;
        self.configure_workspace(ws, requested);
        let focused = self.focused_idx[ws];
        // Activation was assigned above. Smithay map_element(..., true) would
        // override it whenever a floating window stacks above a tiled one.
        // Stable order within each group. Elevated fullscreen or maximized
        // windows must cover floating windows as well.
        let stack = &self.workspaces[ws];
        let mut indices: Vec<_> = (0..stack.len()).collect();
        indices.sort_by_key(|&i| {
            let e = &stack[i];
            (e.fullscreen || e.maximized, e.floating, focused == Some(i))
        });
        for i in indices {
            let entry = &stack[i];
            self.space
                .map_element(entry.window.clone(), entry.last_geo.loc, false);
        }

        self.sync_keyboard_focus(SERIAL_COUNTER.next_serial());
    }

    fn exclusive_layer_keyboard_target(&self) -> Option<WlSurface> {
        let map = layer_map_for_output(&self.output);
        for layer_kind in [Layer::Overlay, Layer::Top, Layer::Bottom] {
            for layer in map.layers_on(layer_kind).rev() {
                if layer_kind == Layer::Bottom && layer.namespace() != "rice-shell-drawer" {
                    continue;
                }
                if layer.alive()
                    && layer.cached_state().keyboard_interactivity
                        == KeyboardInteractivity::Exclusive
                {
                    return Some(layer.wl_surface().clone());
                }
            }
        }
        None
    }

    fn layer_keyboard_target(&self) -> Option<WlSurface> {
        self.exclusive_layer_keyboard_target()
            .or_else(|| self.drawer_focus.as_ref().filter(|s| s.is_alive()).cloned())
    }

    fn sync_x11_activation(&self, focused: Option<&WlSurface>) {
        for entry in &self.workspaces[self.active_ws] {
            if let Some(x11) = entry.window.x11_surface() {
                let active = focused
                    .is_some_and(|s| entry.window.wl_surface().as_deref() == Some(s));
                if x11.is_activated() != active {
                    let _ = x11.set_activated(active);
                }
            }
        }
    }

    pub fn sync_keyboard_focus(&mut self, serial: Serial) {
        let target: Option<WlSurface> = if self.locked {
            self.lock_surface.as_ref().map(|l| l.wl_surface().clone())
        } else {
            let ws = self.active_ws;
            self.layer_keyboard_target().or_else(|| {
                self.focused_idx[ws]
                    .and_then(|i| self.workspaces[ws].get(i))
                    .and_then(|e| e.window.wl_surface())
                    .map(|s| s.into_owned())
            })
        };

        let focused = target.filter(|s| s.is_alive() && s.client().is_some());
        self.sync_x11_activation(focused.as_ref());
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.set_focus(self, focused, serial);
        }
    }

    fn layer_hit(&self, pos: Point<f64, Logical>, kinds: [Layer; 2]) -> Option<LayerHit> {
        let map = layer_map_for_output(&self.output);
        for kind in kinds {
            for layer in map.layers_on(kind).rev() {
                let Some(geo) = map.layer_geometry(layer) else {
                    continue;
                };
                let origin = geo.loc - layer.bbox().loc;
                // A bounding box alone ignores empty input regions on overlays,
                // as well as the offsets of nested subsurfaces and popups.
                if let Some((surface, offset)) =
                    layer.surface_under(pos - origin.to_f64(), WindowSurfaceType::ALL)
                {
                    return Some(LayerHit {
                        drawer: kind == Layer::Bottom && layer.namespace() == "rice-shell-drawer",
                        pointer: (surface, (origin + offset).to_f64()),
                        keyboard: layer
                            .can_receive_keyboard_focus()
                            .then(|| layer.wl_surface().clone()),
                    });
                }
            }
        }
        None
    }

    // Scroller columns can extend beyond the viewport. The dock owns input there.
    fn foreground_layer_at(&self, pos: Point<f64, Logical>) -> Option<LayerHit> {
        self.layer_hit(pos, [Layer::Overlay, Layer::Top]).or_else(|| {
            if self.focused_entry().is_some_and(|entry| entry.fullscreen)
                || self.non_exclusive_zone().to_f64().contains(pos) {
                return None;
            }
            self.layer_hit(pos, [Layer::Bottom, Layer::Background]).filter(|hit| hit.drawer)
        })
    }

    pub fn surface_under(
        &self,
        pos: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        if self.locked {
            return self
                .lock_surface
                .as_ref()
                .map(|l| (l.wl_surface().clone(), Point::from((0.0, 0.0))));
        }

        if self.overview { return None; }
        if let Some(hit) = self.foreground_layer_at(pos) {
            return Some(hit.pointer);
        }

        self.space
            .element_under(pos)
            .and_then(|(w, loc)| {
                let local = pos - loc.to_f64();
                w.surface_under(local, WindowSurfaceType::ALL)
                    .map(|(s, surf_loc)| (s, (loc + surf_loc).to_f64()))
                    .or_else(|| w.wl_surface().map(|s| (s.into_owned(), loc.to_f64())))
            })
            .or_else(|| {
                self.layer_hit(pos, [Layer::Bottom, Layer::Background])
                    .map(|hit| hit.pointer)
            })
    }

    pub fn move_pointer_to(&mut self, pos: Point<f64, Logical>) {
        // The mouse daemon timestamps the press before forwarding subsequent motion.
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        if self.pointer_history.len() == HISTORY_LIMIT {
            self.pointer_history.pop_front();
        }
        self.pointer_history.push_back((at, self.pointer_location));
        self.pointer_location = pos;
    }

    pub fn dial_target(&self, at: u128) -> Result<Option<&ManagedWindow>, &'static str> {
        if self.locked {
            return Err("blocked");
        }
        let pos =
            press_position(&self.pointer_history, self.pointer_location, at).ok_or("blocked")?;
        if let Some(hit) = self.foreground_layer_at(pos) {
            return Err(if hit.drawer { "drawer" } else { "blocked" });
        }
        let Some((win, _)) = self.space.element_under(pos) else {

            return Ok(None);
        };
        self.workspaces[self.active_ws]
            .iter()
            .find(|e| &e.window == win)
            .map(Some)
            .ok_or("blocked")
    }

    pub(crate) fn has_client_keyboard_focus(&self) -> bool {
        let focus = self.seat.get_keyboard().and_then(|kb| kb.current_focus());
        focus.is_some()
            && self
                .focused_window()
                .and_then(|w| w.wl_surface())
                .as_deref()
                == focus.as_ref()
    }

    pub fn dial_focus(&mut self, id: u64) -> &'static str {
        if self.locked || !self.workspaces[self.active_ws].iter().any(|e| e.id == id) {
            return "blocked";
        }
        if self.layer_keyboard_target().is_some() {
            return "exclusive";
        }
        if self.focused_entry().is_some_and(|e| e.id == id) {
            self.sync_keyboard_focus(SERIAL_COUNTER.next_serial());
        } else {
            self.focus_by_id(id);
        }
        if self.has_client_keyboard_focus() {
            "ok"
        } else {
            "blocked"
        }
    }

    pub fn window_id_under(&self, pos: Point<f64, Logical>) -> Option<u64> {
        if self.locked || self.foreground_layer_at(pos).is_some() {
            return None;
        }
        let (win, _) = self.space.element_under(pos)?;
        let ws = self.active_ws;
        self.workspaces[ws]
            .iter()
            .find(|e| &e.window == win)
            .map(|e| e.id)
    }

    pub fn focus_surface_at(&mut self, pos: Point<f64, Logical>, serial: Serial) {
        self.preserve_session_input();
        if self.locked {
            self.sync_keyboard_focus(serial);
            return;
        }

        let layer_hit = self
            .foreground_layer_at(pos)
            .or_else(|| {
                if self.space.element_under(pos).is_none() {
                    self.layer_hit(pos, [Layer::Bottom, Layer::Background])
                } else {
                    None
                }
            });
        // Keep the grant across transient exclusive overlays. Only a press
        // changes it; hover, animation commits and retiling must not.
        let exclusive = self.exclusive_layer_keyboard_target();
        let had_drawer = self.drawer_focus.is_some();
        if exclusive.is_none() {
            self.drawer_focus = layer_hit
                .as_ref()
                .filter(|hit| hit.drawer)
                .and_then(|hit| hit.keyboard.clone());
        }
        let released = had_drawer && self.drawer_focus.is_none();
        if let Some(hit) = layer_hit {
            if let (Some(surf), Some(keyboard)) =
                (exclusive.or(hit.keyboard), self.seat.get_keyboard())
            {
                self.sync_x11_activation(Some(&surf));
                keyboard.set_focus(self, Some(surf), serial);
            } else if released {
                self.sync_keyboard_focus(serial);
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
        } else if released {
            self.sync_keyboard_focus(serial);
        }
    }

    pub fn focus_delta(&mut self, delta: isize) {
        self.preserve_session_input();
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

    pub fn move_tile(&mut self, dir: FocusDirection) -> bool {
        let ws = self.active_ws;
        let Some(current) = self.focused_idx[ws] else {
            return false;
        };
        let tiles: Vec<_> = self.workspaces[ws]
            .iter()
            .enumerate()
            .filter(|(_, e)| !e.floating && !e.fullscreen && !e.maximized)
            .map(|(i, e)| (i, e.last_geo))
            .collect();
        let Some(next) = tile_neighbor(&tiles, current, dir) else {
            return false;
        };
        self.workspaces[ws].swap(current, next);
        self.focused_idx[ws] = Some(next);
        self.retile();
        true
    }

    pub fn focus_direction(&mut self, dir: FocusDirection) {
        self.preserve_session_input();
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
                self.focused_idx[ws_idx] = Some(idx);
                if ws_idx != self.active_ws {
                    self.switch_workspace(ws_idx);
                } else {
                    self.retile();
                }
                self.preserve_session_input();
                return;
            }
        }
    }

    fn apply_layout(&mut self, mode: LayoutMode) {
        if mode != self.layout_mode {
            self.column_ratios.fill(None);
            for entry in self.workspaces.iter_mut().flatten() {
                entry.row_weight = 1.0;
            }
        }
        if (mode == LayoutMode::Floating) != (self.layout_mode == LayoutMode::Floating) {
            for entry in self.workspaces.iter_mut().flatten() {
                entry.floating = mode == LayoutMode::Floating;
            }
        }
        self.layout_mode = mode;
    }

    pub fn set_layout(&mut self, mode: LayoutMode) {
        self.apply_layout(mode);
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
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::var_os("PATH").unwrap_or_default();
        let installed = |name: &str| {
            std::env::split_paths(&path).any(|dir| {
                dir.join(name).metadata().is_ok_and(|m| {
                    m.is_file() && m.permissions().mode() & 0o111 != 0
                })
            })
        };
        let use_scope = std::env::var_os("XDG_RUNTIME_DIR")
            .is_some_and(|dir| std::path::Path::new(&dir).join("systemd/private").exists())
            && installed("systemd-run");
        for terminal in ["kitty", "foot"] {
            let mut cmd = if use_scope && installed(terminal) {
                let mut scope = Command::new("systemd-run");
                scope.args(["--user", "--scope", "--quiet", "--slice=app.slice", "--", terminal]);
                scope
            } else {
                Command::new(terminal)
            };
            cmd.env("WAYLAND_DISPLAY", &self.socket_name);
            if let Some(d) = self.x11_display {
                cmd.env("DISPLAY", format!(":{d}"));
            } else {
                cmd.env_remove("DISPLAY");
            }
            match cmd.spawn() {
                Ok(child) => {
                    info!(pid = child.id(), terminal, "Terminal spawned");
                    reap_in_background(child);
                    return;
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound && terminal == "kitty" => {
                    continue;
                }
                Err(err) => {
                    warn!(%err,terminal,"Failed to spawn terminal");
                    return;
                }
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn teardown_preserves_other_workspace_and_cancels_only_lost_grab() {
        let mut windows = [vec![1, 2, 3], vec![4]];
        let mut focus = [Some(1), Some(0)];
        let mut grab = Some(InteractiveGrab::Move {
            window_id: 2,
            initial_pointer: (0.0, 0.0).into(),
            initial_geo: Rectangle::default(),
        });
        let mut remove = |ids: &[u64], grab: &mut Option<InteractiveGrab>| {
            prune_workspaces(
                &mut windows,
                &mut focus,
                0,
                grab,
                |id| *id,
                |id| !ids.contains(id),
            )
        };
        assert_eq!(remove(&[4], &mut grab), (true, false));
        assert!(grab.is_some());
        assert_eq!(remove(&[1, 2], &mut grab), (true, true));
        assert!(grab.is_none());
        assert_eq!(remove(&[2], &mut grab), (false, false));
        assert_eq!(windows, [vec![3], vec![]]);
        assert_eq!(focus, [Some(0), None]);
    }

    #[test]
    fn clipboard_owner_exit_is_observed_without_a_focus_change_or_paste() {
        use smithay::{
            reexports::{
                calloop::EventLoop,
                wayland_server::{Display, ListeningSocket},
            },
            wayland::selection::data_device::{
                current_data_device_selection_userdata, request_data_device_client_selection,
                set_data_device_selection, SelectionRequestError,
            },
        };
        use std::sync::Arc;

        let mut display = Display::<NeuzotCompState>::new().unwrap();
        let event_loop = EventLoop::try_new().unwrap();
        let mut state = NeuzotCompState::new(
            display.handle(),
            event_loop.handle(),
            "clipboard-test".into(),
            (800, 600).into(),
            None,
        );
        // The child can only connect to the test display, even outside the lab.
        let socket_path = std::env::temp_dir()
            .join(format!("neuzot-clipboard-test-{}.sock", std::process::id()));
        let socket = ListeningSocket::bind_absolute(socket_path.clone()).unwrap();
        let mut owner = Command::new("wl-copy")
            .env_clear()
            .env("WAYLAND_DISPLAY", socket_path)
            .stdin(Stdio::null())
            .args(["--foreground", "--type", "text/plain", "example"])
            .spawn()
            .unwrap();
        let seat = state.seat.clone();
        let probe = || {
            request_data_device_client_selection(
                &seat,
                "application/x-missing".into(),
                fs::File::open("/dev/null").unwrap().into(),
            )
        };
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(stream) = socket.accept().unwrap() {
                display
                    .handle()
                    .insert_client(stream, Arc::new(ClientState::default()))
                    .unwrap();
            }
            display.dispatch_clients(&mut state).unwrap();
            state.finish_client_dispatch();
            display.flush_clients().unwrap();
            if matches!(probe(), Err(SelectionRequestError::InvalidMimetype)) {
                break;
            }
            assert!(owner.try_wait().unwrap().is_none());
            assert!(Instant::now() < deadline, "no live clipboard source");
            std::thread::sleep(Duration::from_millis(2));
        }
        owner.kill().unwrap();
        owner.wait().unwrap();
        display.dispatch_clients(&mut state).unwrap();
        state.finish_client_dispatch();
        assert!(matches!(probe(), Err(SelectionRequestError::NoSelection)));

        // A replacement from XWayland is compositor-owned and must survive.
        set_data_device_selection(
            &display.handle(),
            &seat,
            vec!["text/plain".into()],
            crate::clipboard::SelectionData::X11,
        );
        state.finish_client_dispatch();
        assert!(current_data_device_selection_userdata(&seat).is_some());
    }

    #[test]
    fn teardown_defers_layout_until_dispatch_finishes() {
        use smithay::reexports::{calloop::EventLoop, wayland_server::Display};

        let display = Display::<NeuzotCompState>::new().unwrap();
        let event_loop = EventLoop::try_new().unwrap();
        let mut state = NeuzotCompState::new(
            display.handle(),
            event_loop.handle(),
            "test".into(),
            (800, 600).into(),
            None,
        );
        let keyboard = state
            .seat
            .add_keyboard(Default::default(), 300, 35)
            .unwrap();
        state.active_grab = Some(InteractiveGrab::Resize {
            window_id: 7,
            initial_pointer: (0.0, 0.0).into(),
            initial_geo: Rectangle::default(),
            edges: ResizeEdges::default(),
        });
        // Another destroy arrives after the last window has been detached.
        state.layout_pending = true;
        state.detach_toplevel(7);
        assert!(state.active_grab.is_none());
        assert!(state.layout_zone.is_none());
        assert!(state.layout_pending);
        state.finish_destroyed_windows();
        assert!(state.layout_zone.is_some());
        assert!(!state.layout_pending);
        assert!(keyboard.current_focus().is_none());
        state.layout_zone = None;
        state.finish_destroyed_windows();
        assert!(state.layout_zone.is_none());
    }

    #[test]
    fn drag_across_windows_uses_position_at_press() {
        let a = Point::from((10.0, 30.0));
        let b = Point::from((500.0, 20.0));
        let history = [(10, a), (20, b)].into();
        assert_eq!(press_position(&history, a, 9), Some(a));
        assert_eq!(press_position(&history, a, 10), Some(b));
        assert_eq!(press_position(&history, a, 19), Some(b));
        assert_eq!(press_position(&history, a, 20), Some(a));
        let expired = [(10, a); HISTORY_LIMIT].into();
        assert_eq!(press_position(&expired, b, 1), None);
    }

    #[test]
    fn tile_neighbor_uses_geometry_and_skips_floating_indices() {
        let slot = |x| Rectangle::new((x, 0).into(), (100, 100).into());
        let tiles = [(0, slot(100)), (2, slot(0)), (4, slot(200))];
        assert_eq!(tile_neighbor(&tiles, 0, FocusDirection::Left), Some(2));
        assert_eq!(tile_neighbor(&tiles, 0, FocusDirection::Right), Some(4));
        assert_eq!(tile_neighbor(&tiles, 1, FocusDirection::Right), None);
        assert_eq!(tile_neighbor(&tiles, 4, FocusDirection::Right), None);
    }

    #[test]
    fn closing_background_windows_preserves_focus() {
        let mut windows = vec![1, 2, 3, 4, 5];
        let mut focus = Some(2);
        assert!(retain_focused(&mut windows, &mut focus, |id| *id >= 3));
        assert_eq!(windows[focus.unwrap()], 3);
        assert!(!retain_focused(&mut windows, &mut focus, |_| true));
        assert_eq!(focus, Some(0));
    }

    #[test]
    fn removing_focus_selects_neighbor_or_none() {
        let mut windows = vec![1, 2, 3, 4, 5];
        let mut focus = Some(2);
        retain_focused(&mut windows, &mut focus, |id| *id == 1 || *id == 5);
        assert_eq!(windows[focus.unwrap()], 5);
        retain_focused(&mut windows, &mut focus, |id| *id == 1);
        assert_eq!(focus, Some(0));
        retain_focused(&mut windows, &mut focus, |_| false);
        assert_eq!(focus, None);
    }
}


/// PRIMARY can outlive its highlight. Track changes separately from the
/// clipboard so an asynchronous reader can reject a superseded offer.
#[derive(Default)]
pub struct PrimaryActivity {
    pub owner: Option<ClientId>,
    revision: u64,
    active: bool,
}

impl PrimaryActivity {
    pub fn update(&mut self, active: bool) {
        self.revision = self.revision.wrapping_add(1);
        self.active = active;
        self.owner = None;
    }

    pub fn current(&self) -> Option<u64> {
        self.active.then_some(self.revision)
    }
}

#[test]
fn primary_offer_expires_on_deselection_and_replacement() {
    let mut p = PrimaryActivity::default();
    assert_eq!(p.current(), None);
    p.update(true);
    let first = p.current().unwrap();
    p.update(true);
    assert_ne!(p.current(), Some(first));
    p.update(false);
    assert_eq!(p.current(), None);
}

#[cfg(test)]
mod grab_tests {
    use std::{
        io::{Seek, SeekFrom, Write},
        os::fd::AsFd,
        os::unix::net::UnixStream,
        sync::Arc,
    };

    use smithay::{
        backend::input::ButtonState,
        input::pointer::{MotionEvent, PointerHandle},
        reexports::{calloop::EventLoop, wayland_server::Display},
        utils::{Point, Serial, SERIAL_COUNTER},
    };
    use wayland_client::{
        protocol::{
            wl_buffer, wl_compositor, wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool,
            wl_surface,
        },
        Connection, Dispatch, EventQueue, QueueHandle,
    };
    use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

    use super::{ClientState, NeuzotCompState};
    use crate::backend::{handle_pointer_button, BTN_LEFT, BTN_RIGHT};

    #[derive(Default)]
    struct TestClient {
        compositor: Option<wl_compositor::WlCompositor>,
        shm: Option<wl_shm::WlShm>,
        wm_base: Option<xdg_wm_base::XdgWmBase>,
        seat: Option<wl_seat::WlSeat>,
        pointer: Option<wl_pointer::WlPointer>,
        configured: bool,
        enter_count: usize,
        leave_count: usize,
        motion_count: usize,
        button_events: Vec<(u32, u32, bool)>,
    }

    impl Dispatch<wl_registry::WlRegistry, ()> for TestClient {
        fn event(
            state: &mut Self,
            registry: &wl_registry::WlRegistry,
            event: wl_registry::Event,
            _: &(),
            _: &Connection,
            qh: &QueueHandle<Self>,
        ) {
            if let wl_registry::Event::Global {
                name,
                interface,
                version,
            } = event
            {
                match interface.as_str() {
                    "wl_compositor" => {
                        state.compositor =
                            Some(registry.bind(name, version.min(4), qh, ()));
                    }
                    "wl_shm" => {
                        state.shm = Some(registry.bind(name, version.min(1), qh, ()));
                    }
                    "xdg_wm_base" => {
                        state.wm_base = Some(registry.bind(name, version.min(2), qh, ()));
                    }
                    "wl_seat" => {
                        state.seat = Some(registry.bind(name, version.min(5), qh, ()));
                    }
                    _ => {}
                }
            }
        }
    }

    impl Dispatch<wl_compositor::WlCompositor, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &wl_compositor::WlCompositor,
            _: wl_compositor::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<wl_surface::WlSurface, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &wl_surface::WlSurface,
            _: wl_surface::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<wl_shm::WlShm, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &wl_shm::WlShm,
            _: wl_shm::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<wl_shm_pool::WlShmPool, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &wl_shm_pool::WlShmPool,
            _: wl_shm_pool::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<wl_buffer::WlBuffer, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &wl_buffer::WlBuffer,
            _: wl_buffer::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<xdg_wm_base::XdgWmBase, ()> for TestClient {
        fn event(
            _: &mut Self,
            wm_base: &xdg_wm_base::XdgWmBase,
            event: xdg_wm_base::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_wm_base::Event::Ping { serial } = event {
                wm_base.pong(serial);
            }
        }
    }

    impl Dispatch<xdg_surface::XdgSurface, ()> for TestClient {
        fn event(
            state: &mut Self,
            xdg_surface: &xdg_surface::XdgSurface,
            event: xdg_surface::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_surface::Event::Configure { serial } = event {
                xdg_surface.ack_configure(serial);
                state.configured = true;
            }
        }
    }

    impl Dispatch<xdg_toplevel::XdgToplevel, ()> for TestClient {
        fn event(
            _: &mut Self,
            _: &xdg_toplevel::XdgToplevel,
            _: xdg_toplevel::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<wl_seat::WlSeat, ()> for TestClient {
        fn event(
            state: &mut Self,
            seat: &wl_seat::WlSeat,
            event: wl_seat::Event,
            _: &(),
            _: &Connection,
            qh: &QueueHandle<Self>,
        ) {
            if let wl_seat::Event::Capabilities { capabilities } = event {
                if capabilities
                    .into_result()
                    .is_ok_and(|c| c.contains(wl_seat::Capability::Pointer))
                    && state.pointer.is_none()
                {
                    state.pointer = Some(seat.get_pointer(qh, ()));
                }
            }
        }
    }

    impl Dispatch<wl_pointer::WlPointer, ()> for TestClient {
        fn event(
            state: &mut Self,
            _: &wl_pointer::WlPointer,
            event: wl_pointer::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                wl_pointer::Event::Enter { .. } => state.enter_count += 1,
                wl_pointer::Event::Leave { .. } => state.leave_count += 1,
                wl_pointer::Event::Motion { .. } => state.motion_count += 1,
                wl_pointer::Event::Button {
                    serial,
                    button,
                    state: btn_state,
                    ..
                } => {
                    let pressed = btn_state
                        .into_result()
                        .is_ok_and(|s| s == wl_pointer::ButtonState::Pressed);
                    state.button_events.push((serial, button, pressed));
                }
                _ => {}
            }
        }
    }

    struct GrabHarness {
        display: Display<NeuzotCompState>,
        _event_loop: EventLoop<'static, NeuzotCompState>,
        state: NeuzotCompState,
        pointer: PointerHandle<NeuzotCompState>,
        conn: Connection,
        queue: EventQueue<TestClient>,
        client: TestClient,
        toplevel: xdg_toplevel::XdgToplevel,
        _surface: wl_surface::WlSurface,
        _xdg_surface: xdg_surface::XdgSurface,
        _buffer: wl_buffer::WlBuffer,
        _pool: wl_shm_pool::WlShmPool,
        _shm_file: std::fs::File,
    }

    impl GrabHarness {
        fn new() -> Self {
            let mut display = Display::<NeuzotCompState>::new().unwrap();
            let event_loop = EventLoop::try_new().unwrap();
            let mut state = NeuzotCompState::new(
                display.handle(),
                event_loop.handle(),
                "grab-test".into(),
                (1280, 800).into(),
                None,
            );
            let _keyboard = state
                .seat
                .add_keyboard(Default::default(), 300, 35)
                .unwrap();
            let pointer = state.seat.add_pointer();

            let (server_stream, client_stream) = UnixStream::pair().unwrap();
            server_stream.set_nonblocking(true).unwrap();
            client_stream.set_nonblocking(true).unwrap();
            display
                .handle()
                .insert_client(server_stream, Arc::new(ClientState::default()))
                .unwrap();

            let conn = Connection::from_socket(client_stream).unwrap();
            let mut queue = conn.new_event_queue::<TestClient>();
            let qh = queue.handle();
            let _registry = conn.display().get_registry(&qh, ());
            let mut client = TestClient::default();

            Self::pump(&mut display, &mut state, &conn, &mut queue, &mut client);
            assert!(client.compositor.is_some());
            assert!(client.shm.is_some());
            assert!(client.wm_base.is_some());
            assert!(client.seat.is_some());
            assert!(client.pointer.is_some());

            let surface = client.compositor.as_ref().unwrap().create_surface(&qh, ());
            let xdg_surface = client
                .wm_base
                .as_ref()
                .unwrap()
                .get_xdg_surface(&surface, &qh, ());
            let toplevel = xdg_surface.get_toplevel(&qh, ());
            surface.commit();

            Self::pump(&mut display, &mut state, &conn, &mut queue, &mut client);
            assert!(client.configured, "initial xdg_surface configure expected");

            let width: i32 = 400;
            let height: i32 = 300;
            let stride = width * 4;
            let size = (stride * height) as usize;
            let mut shm_file = tempfile_for_shm(size);
            let pool = client
                .shm
                .as_ref()
                .unwrap()
                .create_pool(shm_file.as_fd(), size as i32, &qh, ());
            let buffer = pool.create_buffer(
                0,
                width,
                height,
                stride,
                wl_shm::Format::Argb8888,
                &qh,
                (),
            );
            shm_file.seek(SeekFrom::Start(0)).unwrap();
            surface.attach(Some(&buffer), 0, 0);
            surface.damage(0, 0, width, height);
            surface.commit();

            Self::pump(&mut display, &mut state, &conn, &mut queue, &mut client);
            assert_eq!(state.workspaces[0].len(), 1, "window should be mapped");

            Self {
                display,
                _event_loop: event_loop,
                state,
                pointer,
                conn,
                queue,
                client,
                toplevel,
                _surface: surface,
                _xdg_surface: xdg_surface,
                _buffer: buffer,
                _pool: pool,
                _shm_file: shm_file,
            }
        }

        fn pump(
            display: &mut Display<NeuzotCompState>,
            state: &mut NeuzotCompState,
            conn: &Connection,
            queue: &mut EventQueue<TestClient>,
            client: &mut TestClient,
        ) {
            for _ in 0..8 {
                let _ = conn.flush();
                display.dispatch_clients(state).unwrap();
                state.finish_client_dispatch();
                display.flush_clients().unwrap();
                if let Some(guard) = conn.prepare_read() {
                    let _ = guard.read();
                }
                let _ = queue.dispatch_pending(client);
            }
        }

        fn sync(&mut self) {
            Self::pump(
                &mut self.display,
                &mut self.state,
                &self.conn,
                &mut self.queue,
                &mut self.client,
            );
        }

        fn move_pointer(&mut self, pos: Point<f64, smithay::utils::Logical>) {
            self.state.move_pointer_to(pos);
            let serial = SERIAL_COUNTER.next_serial();
            let time = self.state.elapsed_msec();
            let under = self.state.surface_under(pos);
            self.pointer.motion(
                &mut self.state,
                under,
                &MotionEvent {
                    location: pos,
                    serial,
                    time,
                },
            );
            self.pointer.frame(&mut self.state);
        }

        fn button(&mut self, button: u32, btn_state: ButtonState, super_pressed: bool) -> Serial {
            let serial = SERIAL_COUNTER.next_serial();
            let time = self.state.elapsed_msec();
            handle_pointer_button(
                &mut self.state,
                &self.pointer,
                button,
                btn_state,
                time,
                super_pressed,
                serial,
            );
            serial
        }

        fn window_geo(&self) -> smithay::utils::Rectangle<i32, smithay::utils::Logical> {
            self.state.workspaces[0][0].last_geo
        }

        fn window_center(&self) -> Point<f64, smithay::utils::Logical> {
            let geo = self.window_geo();
            Point::from((
                geo.loc.x as f64 + geo.size.w as f64 / 2.0,
                geo.loc.y as f64 + geo.size.h as f64 / 2.0,
            ))
        }
    }

    fn tempfile_for_shm(size: usize) -> std::fs::File {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "neuzot-grab-test-{}-{id}.shm",
            std::process::id()
        ));
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        let _ = std::fs::remove_file(&path);
        file.write_all(&vec![0u8; size]).unwrap();
        file.flush().unwrap();
        file
    }

    #[test]
    fn click_after_closing_top_window_enters_exposed_window_without_motion() {
        let mut h = GrabHarness::new();
        let bottom = h.state.active_windows()[0].id;

        // Put a second real xdg_toplevel over the harness window.
        let qh = h.queue.handle();
        let surface = h
            .client
            .compositor
            .as_ref()
            .unwrap()
            .create_surface(&qh, ());
        let role = h
            .client
            .wm_base
            .as_ref()
            .unwrap()
            .get_xdg_surface(&surface, &qh, ());
        let top = role.get_toplevel(&qh, ());
        surface.commit();
        h.sync();
        let buffer = h
            ._pool
            .create_buffer(0, 400, 300, 1600, wl_shm::Format::Argb8888, &qh, ());
        surface.attach(Some(&buffer), 0, 0);
        surface.damage(0, 0, 400, 300);
        surface.commit();
        h.sync();
        assert_eq!(h.state.active_windows().len(), 2);
        for entry in &mut h.state.workspaces[0] {
            entry.floating = true;
            entry.floating_geo = Some(smithay::utils::Rectangle::new(
                (100, 100).into(),
                (400, 300).into(),
            ));
        }
        h.state.retile();
        let pos = h.window_center();
        assert_eq!(
            h.state.window_id_under(pos),
            Some(h.state.active_windows()[1].id)
        );
        h.move_pointer(pos);
        h.sync();
        assert_eq!(h.client.enter_count, 1);

        top.destroy();
        role.destroy();
        surface.destroy();
        h.sync();
        assert_eq!(h.state.window_id_under(pos), Some(bottom));
        let exposed = h.state.surface_under(pos).unwrap().0;

        // The first down must reach the newly exposed surface even though
        // the device sent no motion between destruction and this click.
        let down = h.button(BTN_LEFT, ButtonState::Pressed, false);
        h.sync();
        assert_eq!(h.client.enter_count, 2);
        assert_eq!(h.pointer.current_focus(), Some(exposed));
        assert_eq!(h.client.button_events, [(u32::from(down), BTN_LEFT, true)]);
        let up = h.button(BTN_LEFT, ButtonState::Released, false);
        h.sync();
        assert_eq!(
            h.client.button_events,
            [
                (u32::from(down), BTN_LEFT, true),
                (u32::from(up), BTN_LEFT, false)
            ]
        );
        assert!(!h.pointer.is_grabbed());

        // The next click already has matching focus. Refreshing it
        // unconditionally would send a spurious wl_pointer.motion.
        let motions = h.client.motion_count;
        h.button(BTN_LEFT, ButtonState::Pressed, false);
        h.button(BTN_LEFT, ButtonState::Released, false);
        h.sync();
        assert_eq!(h.client.motion_count, motions);
        assert_eq!(h.client.enter_count, 2);
    }

    #[test]
    fn fast_press_release_then_late_xdg_move_and_resize_are_rejected() {
        let mut h = GrabHarness::new();
        let center = h.window_center();
        h.move_pointer(center);
        h.sync();
        let initial_geo = h.window_geo();

        // Press -> Release completes in compositor before client's move request arrives.
        let s1 = h.button(BTN_LEFT, ButtonState::Pressed, false);
        let _s2 = h.button(BTN_LEFT, ButtonState::Released, false);
        h.sync();

        let seat = h.client.seat.as_ref().unwrap().clone();
        h.toplevel._move(&seat, u32::from(s1));
        h.sync();

        assert!(h.state.active_grab.is_none());
        assert!(!h.pointer.is_grabbed());
        assert!(h.state.pressed_buttons.is_empty());

        h.move_pointer(center + Point::from((120.0, 90.0)));
        assert_eq!(h.window_geo(), initial_geo);

        // Same race for xdg_toplevel.resize.
        h.move_pointer(center);
        let s3 = h.button(BTN_LEFT, ButtonState::Pressed, false);
        let _s4 = h.button(BTN_LEFT, ButtonState::Released, false);
        h.sync();

        h.toplevel
            .resize(&seat, u32::from(s3), xdg_toplevel::ResizeEdge::BottomRight);
        h.sync();

        assert!(h.state.active_grab.is_none());
        assert!(!h.pointer.is_grabbed());
        h.move_pointer(center + Point::from((80.0, 60.0)));
        assert_eq!(h.window_geo(), initial_geo);
    }

    #[test]
    fn held_xdg_move_drags_clears_focus_and_ends_on_release() {
        let mut h = GrabHarness::new();
        let center = h.window_center();
        h.move_pointer(center);
        h.sync();

        let s1 = h.button(BTN_LEFT, ButtonState::Pressed, false);
        h.sync();
        let leaves_before = h.client.leave_count;
        let enters_before = h.client.enter_count;

        let seat = h.client.seat.as_ref().unwrap().clone();
        h.toplevel._move(&seat, u32::from(s1));
        h.sync();

        assert!(h.state.active_grab.is_some());
        assert!(h.pointer.is_grabbed());
        assert_eq!(h.client.leave_count, leaves_before + 1);

        let geo_before_drag = h.window_geo();
        let motions_before_drag = h.client.motion_count;
        h.move_pointer(center + Point::from((50.0, 30.0)));
        h.sync();

        assert_ne!(h.window_geo().loc, geo_before_drag.loc);
        assert_eq!(h.client.motion_count, motions_before_drag);

        let _s2 = h.button(BTN_LEFT, ButtonState::Released, false);
        h.sync();

        assert!(h.state.active_grab.is_none());
        assert!(!h.pointer.is_grabbed());
        assert!(h.state.pressed_buttons.is_empty());
        assert_eq!(h.client.enter_count, enters_before + 1);
    }

    #[test]
    fn multi_button_chord_and_stale_serial_race() {
        let mut h = GrabHarness::new();
        let center = h.window_center();
        h.move_pointer(center);
        h.sync();
        let seat = h.client.seat.as_ref().unwrap().clone();

        // 1. Pressing and releasing a secondary button during drag keeps the drag alive.
        let s1 = h.button(BTN_LEFT, ButtonState::Pressed, false);
        h.sync();
        h.toplevel._move(&seat, u32::from(s1));
        h.sync();
        assert!(h.state.active_grab.is_some());

        h.button(BTN_RIGHT, ButtonState::Pressed, false);
        h.button(BTN_RIGHT, ButtonState::Released, false);
        assert!(h.state.active_grab.is_some());
        assert!(h.pointer.is_grabbed());

        h.button(BTN_LEFT, ButtonState::Released, false);
        assert!(h.state.active_grab.is_none());
        assert!(!h.pointer.is_grabbed());

        // 2. Releasing LEFT while RIGHT stays held rejects a late move(LEFT_serial).
        let s_left = h.button(BTN_LEFT, ButtonState::Pressed, false);
        h.button(BTN_RIGHT, ButtonState::Pressed, false);
        h.button(BTN_LEFT, ButtonState::Released, false);
        h.sync();

        h.toplevel._move(&seat, u32::from(s_left));
        h.sync();
        assert!(h.state.active_grab.is_none());

        h.button(BTN_RIGHT, ButtonState::Released, false);
        assert!(h.state.pressed_buttons.is_empty());
    }

    #[test]
    fn super_left_click_drags_without_sending_button_to_client() {
        let mut h = GrabHarness::new();
        let center = h.window_center();
        h.move_pointer(center);
        h.sync();
        h.client.button_events.clear();
        let leaves_before = h.client.leave_count;

        h.button(BTN_LEFT, ButtonState::Pressed, true);
        h.sync();

        assert!(h.state.active_grab.is_some());
        assert!(h.pointer.is_grabbed());
        assert_eq!(h.client.leave_count, leaves_before + 1);
        assert!(h.client.button_events.is_empty());

        h.button(BTN_LEFT, ButtonState::Released, false);
        h.sync();
        assert!(h.state.active_grab.is_none());
        assert!(!h.pointer.is_grabbed());
        assert!(h.client.button_events.is_empty());
    }

    #[test]
    fn lifecycle_safety_clears_active_grab_and_buttons() {
        let mut h = GrabHarness::new();
        let center = h.window_center();
        h.move_pointer(center);
        h.sync();

        // VT pause / winit focus loss drains pressed buttons and cancels active grab.
        h.button(BTN_LEFT, ButtonState::Pressed, true);
        assert!(h.state.active_grab.is_some());
        assert!(h.pointer.is_grabbed());
        assert!(!h.state.pressed_buttons.is_empty());

        h.state.release_all_pointer_buttons_and_grabs(true);
        assert!(h.state.active_grab.is_none());
        assert!(!h.pointer.is_grabbed());
        assert!(h.state.pressed_buttons.is_empty());

        // Orphaned InteractivePointerGrab (active_grab cleared on role-only destroy) is unset.
        h.move_pointer(center);
        h.button(BTN_LEFT, ButtonState::Pressed, true);
        assert!(h.pointer.is_grabbed());
        h.state.active_grab = None;
        h.state.layout_pending = true;
        h.state.finish_destroyed_windows();
        assert!(!h.pointer.is_grabbed());
    }
}
