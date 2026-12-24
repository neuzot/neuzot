pub(crate) mod memo_transfer;
use smithay_client_toolkit::{
    data_device_manager::{DataDeviceManagerState, data_device::DataDevice},
    compositor::{CompositorHandler, CompositorState},
    delegate_dispatch2, delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::{
        Shape, WpCursorShapeDeviceV1,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        pointer::{
            PointerEvent, PointerEventKind, PointerHandler, cursor_shape::CursorShapeManager,
        },
    },
    shell::{
        WaylandSurface,
        wlr_layer::{LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
    },
};
use std::ffi::c_void;
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface},
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{self, ContentHint, ContentPurpose, ZwpTextInputV3},
};

use crate::app::{AppCommand, ClipboardRequestKind};
use crate::renderer::GlassRenderer;
use crate::services::component_inspector::{ComponentInspector, Press};
use crate::services::process::{copy_to_clipboard, copy_to_clipboard_with_status};
use crate::state::TabId;
use crate::state::memo::{Action as MemoAction, MemoView, Menu as MemoMenu};
use crate::state::files::Action as FileAction;
use crate::state::translate_state::TranslateMode;
use crate::ui::ClickAction;
use crate::{AppState, SurfaceMode};

pub(crate) struct WaylandHandles {
    pub(crate) registry_state: RegistryState,
    pub(crate) seat_state: SeatState,
    pub(crate) data_manager: Option<DataDeviceManagerState>,
    pub(crate) data_device: Option<DataDevice>,
    pub(crate) output_state: OutputState,
    pub(crate) compositor_state: CompositorState,
    pub(crate) layer_shell: LayerShell,

    pub(crate) conn: Connection,
    pub(crate) qh: QueueHandle<AppState>,
    pub(crate) layer_surface: Option<LayerSurface>,
    pub(crate) drawer_pacing: crate::frame_pacing::FramePacing,
    pub(crate) pointer: Option<wl_pointer::WlPointer>,
    pub(crate) cursor_shape_manager: Option<CursorShapeManager>,
    pub(crate) cursor_shape_device: Option<WpCursorShapeDeviceV1>,
    pub(crate) pointer_enter_serial: u32,
    pub(crate) drawer_pointer: crate::ipc::PointerHistory,
    pub(crate) current_cursor_shape: Shape,
    pub(crate) keyboard: Option<wl_keyboard::WlKeyboard>,
    pub(crate) text_input_manager: Option<ZwpTextInputManagerV3>,
    pub(crate) text_input: Option<ZwpTextInputV3>,

    pub(crate) shift_down: bool,
    pub(crate) ctrl_down: bool,
    pub(crate) alt_down: bool,
    pub(crate) super_down: bool,
    pub(crate) ime_preedit: String,
    pub(crate) ime_pending_preedit: Option<String>,
    pub(crate) ime_pending_commit: Option<String>,
    pub(crate) ime_cursor_rect: [i32; 4],
}

use neuzot_shell_common::keyboard::evdev_to_ascii;

// The drawer and Locus may be on different outputs.
pub(crate) fn layer_scale(layer: Option<&LayerSurface>) -> i32 {
    layer
        .and_then(|l| {
            l.wl_surface()
                .data::<smithay_client_toolkit::compositor::SurfaceData<()>>()
        })
        .map_or(1, |data| data.scale_factor().max(1))
}

impl WaylandHandles {
    pub(crate) fn alt_only(&self) -> bool {
        self.alt_down && !self.shift_down && !self.ctrl_down && !self.super_down
    }

    fn matches_drawer(&self, surface: &wl_surface::WlSurface) -> bool {
        self.layer_surface
            .as_ref()
            .is_some_and(|l| l.wl_surface().id() == surface.id())
    }
}

impl CompositorHandler for AppState {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        let scale = new_factor.max(1);
        if self.runtime.locus_surface.matches_surface(surface) {
            self.runtime.locus_surface.resize_scale(scale);
        } else if self.runtime.wl.matches_drawer(surface) {
            self.domain.drawer.scale = scale;
            surface.set_buffer_scale(scale);
            if let Some(ref mut r) = self.runtime.renderer {
                r.resize(
                    self.domain.drawer.width * scale as u32,
                    self.domain.drawer.height * scale as u32,
                );
            }
            self.domain.drawer.dirty = true;
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &wl_surface::WlSurface, _: u32) {
        if self.runtime.wl.matches_drawer(surface) {
            self.runtime.wl.drawer_pacing = Default::default();
        }
    }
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

impl OutputHandler for AppState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.runtime.wl.output_state
    }
    fn new_output(&mut self, conn: &Connection, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.update_output(conn, qh, output);
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        let outputs = &self.runtime.wl.output_state;
        let Some(info) = outputs.info(&output) else { return };
        if info.location != (0, 0) { return; }
        let width = info.logical_size.map(|s| s.0).or_else(|| {
            info.modes.iter().find(|m| m.current).map(|m| m.dimensions.0 / info.scale_factor.max(1))
        });
        let previous = self.domain.drawer.dock_width();
        self.domain.drawer.output_width = width.filter(|w| *w > 0).map(|w| w as u32);
        if previous != self.domain.drawer.dock_width() {
            self.sync_drawer_size();
        }
    }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for AppState {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if self
            .runtime
            .locus_surface
            .matches_surface(layer.wl_surface())
        {
            self.runtime.locus_surface.request_close();
            return;
        }
        if self
            .runtime
            .wl
            .layer_surface
            .as_ref()
            .is_some_and(|l| l.wl_surface().id() == layer.wl_surface().id())
        {
            self.runtime.pending_drawer_close = true;
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        if self
            .runtime
            .locus_surface
            .matches_surface(layer.wl_surface())
        {
            self.handle_locus_configure(layer, configure);
            return;
        }
        // A queued configure can outlive a replaced layer. Never bind a new
        // renderer to a surface the shell no longer owns.
        if self.domain.drawer.surface_mode == SurfaceMode::None
            || self.runtime.pending_drawer_close
            || !self.runtime.wl.matches_drawer(layer.wl_surface())
        {
            return;
        }
        self.domain.drawer.scale = layer_scale(Some(layer));
        let w = if configure.new_size.0 == 0 {
            self.domain.drawer.dock_width()
        } else {
            configure.new_size.0
        };
        let h = if configure.new_size.1 == 0 {
            1080
        } else {
            configure.new_size.1
        };

        self.domain.drawer.width = w;
        self.domain.drawer.height = h;
        self.domain.drawer.configured = true;

        let phys_w = w * self.domain.drawer.scale.max(1) as u32;
        let phys_h = h * self.domain.drawer.scale.max(1) as u32;

        if self.runtime.renderer.is_none() {
            let display_ptr = self.runtime.wl.conn.backend().display_ptr() as *mut c_void;
            let surface_ptr = layer.wl_surface().id().as_ptr() as *mut c_void;
            match GlassRenderer::new(display_ptr, surface_ptr, phys_w, phys_h) {
                Ok(r) => self.runtime.renderer = Some(r),
                Err(e) => {
                    eprintln!("Failed to initialize wgpu GlassRenderer: {e}");
                    self.close_drawer();
                    return;
                }
            }
        } else if let Some(ref mut r) = self.runtime.renderer {
            r.resize(phys_w, phys_h);
        }

        layer
            .wl_surface()
            .set_buffer_scale(self.domain.drawer.scale.max(1));
        self.domain.drawer.dirty = true;
        // A configure may arrive in the same dispatch as a selection change.
        // The immediate resize frame must never pair a new row with old pixels.
        self.sync_file_preview();
        self.update_layout_and_draw();
    }
}

impl SeatHandler for AppState {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.runtime.wl.seat_state
    }

    fn new_seat(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.bind_memo_data(qh, &seat);
        if self.runtime.wl.text_input.is_none()
            && let Some(ref mgr) = self.runtime.wl.text_input_manager
        {
            self.runtime.wl.text_input = Some(mgr.get_text_input(&seat, qh, ()));
        }
    }

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        self.bind_memo_data(qh, &seat);
        if capability == Capability::Pointer
            && self.runtime.wl.pointer.is_none()
            && let Ok(pointer) = self.runtime.wl.seat_state.get_pointer(qh, &seat)
        {
            if let Some(ref mgr) = self.runtime.wl.cursor_shape_manager {
                self.runtime.wl.cursor_shape_device = Some(mgr.get_shape_device(&pointer, qh));
            }
            self.runtime.wl.pointer = Some(pointer);
        }
        if capability == Capability::Keyboard && self.runtime.wl.keyboard.is_none() {
            self.runtime.wl.keyboard = Some(seat.get_keyboard(qh, ()));
        }
        if self.runtime.wl.text_input.is_none()
            && let Some(ref mgr) = self.runtime.wl.text_input_manager
        {
            self.runtime.wl.text_input = Some(mgr.get_text_input(&seat, qh, ()));
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer
            && let Some(pointer) = self.runtime.wl.pointer.take()
        {
            if let Some(dev) = self.runtime.wl.cursor_shape_device.take() {
                dev.destroy();
            }
            self.runtime.inspector = Default::default();
            self.domain.drawer.inspect_once = false;
            self.domain.drawer.dirty = true;
            pointer.release();
        }
        if capability == Capability::Keyboard
            && let Some(kb) = self.runtime.wl.keyboard.take()
        {
            self.runtime.wl.alt_down = false;
            self.domain.drawer.inspect_once = false;
            self.domain.drawer.dirty = true;
            kb.release();
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        if self.runtime.wl.data_device.as_ref().is_some_and(|d| d.data().seat() == &seat) {
            self.runtime.wl.data_device = None;
        }
    }
}

impl Dispatch<ZwpTextInputManagerV3, ()> for AppState {
    fn event(
        _: &mut Self,
        _: &ZwpTextInputManagerV3,
        _: <ZwpTextInputManagerV3 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpTextInputV3, ()> for AppState {
    fn event(
        state: &mut Self,
        _: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_text_input_v3::Event::PreeditString { text, .. } => {
                state.runtime.wl.ime_pending_preedit = Some(text.unwrap_or_default());
            }
            zwp_text_input_v3::Event::CommitString { text } => {
                state.runtime.wl.ime_pending_commit = text;
            }
            zwp_text_input_v3::Event::Done { .. } => {
                if matches!(state.domain.drawer.active_tab, TabId::Files | TabId::Memo)
                    && !state.domain.locus.is_open && state.domain.active_input().is_none()
                {
                    // A late composition must not become a hidden query or reach the next editor.
                    state.runtime.wl.ime_pending_commit = None;
                    state.runtime.wl.ime_pending_preedit = None;
                    state.runtime.wl.ime_preedit.clear();
                    return;
                }
                if let Some(committed) = state.runtime.wl.ime_pending_commit.take()
                    && !committed.is_empty()
                {
                    if state.domain.locus.is_open {
                        state.insert_at_cursor(&committed);
                        state.sync_locus_query();
                        state.runtime.locus_surface.reset_cursor_blink();
                        state.runtime.locus_surface.dirty = true;
                    } else if state.domain.drawer.active_tab == TabId::System
                        && state.domain.kbd.system_tab
                            == crate::state::kbd_state::SystemSubTab::Appearance
                        && state.domain.kbd.color_edit_field.is_some()
                    {
                        state.domain.kbd.color_edit_buf.push_str(&committed);
                        state.domain.drawer.dirty = true;
                    } else if state.domain.drawer.active_tab == TabId::System
                        && state.domain.kbd.system_tab
                            == crate::state::kbd_state::SystemSubTab::Appearance
                        && state.domain.drawer.settings_word_focused
                    {
                        state.domain.drawer.settings_word_input.push_str(&committed);
                        state.domain.drawer.dirty = true;
                    } else if state.domain.drawer.active_tab == TabId::System
                        && state.domain.kbd.system_tab
                            == crate::state::kbd_state::SystemSubTab::Graphic
                        && state.domain.kbd.wallpaper_focused
                    {
                        state.domain.kbd.wallpaper_path_input.push_str(&committed);
                        state.domain.drawer.dirty = true;
                    } else if state.is_term_cli_active() {
                        if state.domain.kbd.term_search_open {
                            state.domain.kbd.term_search_query.push_str(&committed);
                            state.refresh_term_snapshot();
                        } else {
                            state.runtime.term_pty.write_bytes(committed.as_bytes());
                            state.refresh_term_snapshot();
                        }
                        state.domain.drawer.dirty = true;
                    } else {
                        state.disarm_submit();
                        state.insert_at_cursor(&committed);
                        if state.domain.apps_active() {
                            state.domain.apps.reset_selection();
                        }
                        state.domain.drawer.dirty = true;
                    }
                }
                if let Some(pre) = state.runtime.wl.ime_pending_preedit.take() {
                    if state.domain.locus.is_open {
                        if state.runtime.wl.ime_preedit != pre {
                            state.runtime.wl.ime_preedit = pre;
                            state.runtime.locus_surface.dirty = true;
                        }
                    } else {
                        if !pre.is_empty() {
                            state.disarm_submit();
                        }
                        if state.runtime.wl.ime_preedit != pre {
                            state.runtime.wl.ime_preedit = pre;
                            state.domain.drawer.dirty = true;
                        }
                    }
                } else if !state.runtime.wl.ime_preedit.is_empty() {
                    state.runtime.wl.ime_preedit.clear();
                    if state.domain.locus.is_open {
                        state.runtime.locus_surface.dirty = true;
                    } else {
                        state.domain.drawer.dirty = true;
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for AppState {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Enter { surface, .. } => {
                if state.domain.drawer.surface_mode == SurfaceMode::Drawer
                    && state
                        .runtime
                        .wl
                        .layer_surface
                        .as_ref()
                        .is_some_and(|layer| layer.wl_surface().id() == surface.id())
                {
                    if state.domain.drawer.compact {
                        return;
                    }
                    state.domain.drawer.drawer_focused = true;
                    state.domain.drawer.dirty = true;
                }
                if let Some(ref ti) = state.runtime.wl.text_input {
                    let r = state.runtime.wl.ime_cursor_rect;
                    ti.enable();
                    ti.set_content_type(ContentHint::None, ContentPurpose::Normal);
                    ti.set_cursor_rectangle(r[0], r[1], r[2], r[3]);
                    ti.commit();
                }
            }
            wl_keyboard::Event::Leave { surface, .. } => {
                state.runtime.clipboard_requests.retain(|_, (kind, _)| {
                    *kind != ClipboardRequestKind::PasteIntoActiveInput
                });
                if state.domain.drawer.surface_mode == SurfaceMode::Drawer
                    && state
                        .runtime
                        .wl
                        .layer_surface
                        .as_ref()
                        .is_some_and(|layer| layer.wl_surface().id() == surface.id())
                {
                    state.runtime.wl.alt_down = false;
                    state.domain.drawer.inspect_once = false;
                    state.domain.preserve_drawer_preedit(&state.runtime.wl.ime_preedit);
                    state.domain.files.leave();
                    state.end_git_selection();
                    state.domain.ai.pending_terminal_copy = None;
                    state.domain.drawer.drawer_focused = false;
                    if state.domain.drawer.menu_open {
                        state.dispatch(AppCommand::DismissOverlays);
                    }
                    state.domain.drawer.dirty = true;
                }
                state.deactivate_text_input();
            }
            wl_keyboard::Event::Modifiers { mods_depressed, .. } => {
                let wl = &mut state.runtime.wl;
                let was_alt = wl.alt_only();
                wl.shift_down = (mods_depressed & 1) != 0;
                wl.ctrl_down = (mods_depressed & 4) != 0;
                wl.alt_down = (mods_depressed & 8) != 0;
                wl.super_down = (mods_depressed & 64) != 0;
                state.domain.drawer.dirty |= wl.alt_only() != was_alt;
            }
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(wl_keyboard::KeyState::Pressed),
                ..
            } => {
                if state.domain.locus.is_open {
                    state.handle_locus_key(key, evdev_to_ascii(key, state.runtime.wl.shift_down));
                    state.runtime.locus_surface.reset_cursor_blink();
                    return;
                }
                if state.domain.drawer.surface_mode == SurfaceMode::None {
                    return;
                }
                // Typing again in the draft supersedes a delayed tab switch.
                if !matches!(key, 29 | 42 | 54 | 56 | 97 | 100 | 125 | 126) {
                    state.domain.ai.pending_terminal_copy = None;
                }
                if state.domain.drawer.inspect_once && key == 1 {
                    state.domain.drawer.inspect_once = false;
                    state.domain.drawer.dirty = true;
                    return;
                }
                let menu_key = key == 139 || (key == 68 && state.runtime.wl.shift_down
                    && !state.runtime.wl.ctrl_down && !state.runtime.wl.alt_down
                    && !state.runtime.wl.super_down);
                if state.domain.drawer.menu_open {
                    if key == 1 || menu_key {
                        state.dispatch(AppCommand::DismissOverlays);
                    } else if let Some(action) = state.domain.drawer.menu_key(key) {
                        state.dispatch(AppCommand::Click(action));
                    }
                    return;
                }
                if state.domain.drawer.info_modal_open {
                    if key == 1 {
                        state.dispatch(AppCommand::Click(ClickAction::CloseInfoModal));
                    }
                    return;
                }
                if menu_key && state.domain.drawer.sidebar_open && !state.is_term_cli_active() {
                    state.dispatch(AppCommand::Click(ClickAction::OpenSidebarMenu));
                    return;
                }
                if state.domain.drawer.compact {
                    return;
                }
                if key == 1 && state.runtime.wl.ctrl_down {
                    state.dispatch(AppCommand::Click(ClickAction::ToggleCompact));
                    return;
                }
                if matches!(state.domain.drawer.active_tab, TabId::Ai | TabId::Translate)
                    && !state.runtime.wl.ctrl_down && !state.runtime.wl.alt_down
                    && !state.runtime.wl.super_down
                    && let Some(panel) = state.domain.ai.panel.as_mut()
                {
                    if let Some(action) = panel.key(key, state.runtime.wl.shift_down) {
                        state.dispatch(AppCommand::Click(ClickAction::Request(action)));
                    }
                    state.domain.drawer.dirty = true;
                    return;
                }
                // Plain Tab belongs to the tool, including the terminal.
                if key == 15 && state.runtime.wl.ctrl_down
                    && !state.runtime.wl.alt_down && !state.runtime.wl.super_down
                    && state.domain.drawer.surface_mode == SurfaceMode::Drawer
                {
                    if matches!(state.domain.drawer.active_tab, TabId::Term | TabId::System)
                        && !state.domain.keyboard_search_active()
                        && !state.runtime.wl.ime_preedit.is_empty()
                    {
                        return;
                    }
                    state.dispatch(AppCommand::CycleTab { reverse: state.runtime.wl.shift_down });
                    return;
                }
                if key == 15 && !state.runtime.wl.ctrl_down
                    && !state.runtime.wl.alt_down && !state.runtime.wl.super_down
                    && state.domain.drawer.active_tab == TabId::Files
                    && (state.domain.apps_active() || state.domain.files.editing.is_none())
                {
                    state.dispatch(AppCommand::CycleFileSource { reverse: state.runtime.wl.shift_down });
                    return;
                }
                if state.domain.drawer.active_tab == TabId::Memo
                    && matches!(state.domain.memo.menu, Some(MemoMenu::Formats(..)))
                {
                    if let Some(action) = state.domain.memo.picker_key(key) {
                        state.dispatch(AppCommand::Click(ClickAction::Memo(action)));
                    }
                    state.domain.drawer.dirty = true;
                    return;
                }
                if state.domain.drawer.active_tab == TabId::Memo
                    && state.domain.memo.menu.is_none()
                    && !state.runtime.wl.ctrl_down && !state.runtime.wl.alt_down
                    && !state.runtime.wl.super_down && !state.runtime.wl.shift_down
                {
                    if key == 66 && state.domain.memo.analysis.issue().is_some() {
                        state.dispatch(AppCommand::Click(ClickAction::Memo(crate::state::memo::Action::Diagnostic)));
                        return;
                    }
                    if let Some((_, _, _, page, fs)) = state.domain.drawer.active_input_box
                        && state.domain.memo.scroll_preview(key, page, fs * 1.25)
                    {
                        state.domain.drawer.dirty = true;
                        return;
                    }
                }
                if state.domain.files_active() && state.handle_file_key(key) {
                    return;
                }
                if state.domain.control_active() && !state.runtime.wl.ctrl_down
                    && !state.runtime.wl.alt_down && !state.runtime.wl.super_down
                {
                    state.handle_control_key(key);
                    return;
                }
                if key == 1 {
                    if state.domain.drawer.active_tab == TabId::Ai
                        && (state.domain.ai.selector.is_some() || state.domain.ai.effort_menu_open)
                    {
                        state.domain.ai.close_popups();
                        state.domain.drawer.dirty = true;
                        return;
                    }
                    if state.domain.control.git.is_some() && !state.runtime.wl.ime_preedit.is_empty() {
                        state.reset_ime_input();
                        state.domain.drawer.dirty = true;
                        return;
                    }
                    if let Some(action) = state.domain.tab_escape_action() {
                        state.dispatch(AppCommand::Click(action));
                        return;
                    }
                    if state.domain.drawer.active_tab == TabId::Memo
                        && state.domain.memo.view == crate::state::memo::MemoView::List
                        && (!state.runtime.wl.ime_preedit.is_empty() || !state.domain.memo.search.text.is_empty())
                    {
                        if state.runtime.wl.ime_preedit.is_empty() {
                            state.domain.memo.search = rice_input::InputBuffer::new();
                        }
                        state.reset_ime_input();
                        state.domain.drawer.dirty = true;
                        return;
                    }
                    // Keep the workspace visible while dismissing a search in the tool.
                    if !state.runtime.wl.shift_down
                        && state.domain.comp.drag.is_none()
                        && state.domain.comp.moving.is_none()
                        && (state.domain.apps_active()
                            || state.domain.keyboard_search_active())
                    {
                        if !state.runtime.wl.ime_preedit.is_empty() {
                            state.reset_ime_input();
                            state.domain.drawer.dirty = true;
                            return;
                        }
                        if state.domain.active_input().is_some_and(|input| !input.text.is_empty()) {
                            let clear = if state.domain.apps_active() {
                                ClickAction::AppsClearSearch
                            } else {
                                ClickAction::ClearTermSearch
                            };
                            state.dispatch(AppCommand::Click(clear));
                            return;
                        }
                    }
                }
                if state.domain.drawer.active_tab == TabId::System
                    && state.domain.kbd.system_tab
                        == crate::state::kbd_state::SystemSubTab::Appearance
                {
                    if state.domain.kbd.color_edit_field.is_some() {
                        match key {
                            1 => {
                                state.dispatch(AppCommand::Click(
                                    ClickAction::SettingsUiColorCancel,
                                ));
                            }
                            28 | 96 => {
                                state.dispatch(AppCommand::Click(
                                    ClickAction::SettingsUiColorCommit,
                                ));
                            }
                            14 => {
                                state.domain.kbd.color_edit_buf.pop();
                                state.domain.drawer.dirty = true;
                            }
                            _ => {
                                if !state.runtime.wl.ctrl_down
                                    && !state.runtime.wl.alt_down
                                    && !state.runtime.wl.super_down
                                    && let Some(ch) =
                                        evdev_to_ascii(key, state.runtime.wl.shift_down)
                                {
                                    state.domain.kbd.color_edit_buf.push(ch);
                                    state.domain.drawer.dirty = true;
                                }
                            }
                        }
                        return;
                    }
                    if state.domain.drawer.settings_word_focused {
                        match key {
                            1 => {
                                state.domain.drawer.settings_word_focused = false;
                                state.domain.drawer.settings_word_editing = None;
                                state.domain.drawer.dirty = true;
                            }
                            28 | 96 => {
                                state.dispatch(AppCommand::Click(ClickAction::SettingsWordSave));
                            }
                            14 => {
                                state.domain.drawer.settings_word_input.pop();
                                state.domain.drawer.dirty = true;
                            }
                            _ => {
                                if !state.runtime.wl.ctrl_down
                                    && !state.runtime.wl.alt_down
                                    && !state.runtime.wl.super_down
                                    && let Some(ch) =
                                        evdev_to_ascii(key, state.runtime.wl.shift_down)
                                {
                                    state.domain.drawer.settings_word_input.push(ch);
                                    state.domain.drawer.dirty = true;
                                }
                            }
                        }
                        return;
                    }
                    if state.domain.drawer.active_tab == TabId::System
                        && state.domain.kbd.system_tab == crate::state::kbd_state::SystemSubTab::Graphic
                        && state.domain.kbd.wallpaper_focused
                    {
                        match key {
                            1 => {
                                state.domain.kbd.wallpaper_focused = false;
                                state.domain.drawer.dirty = true;
                            }
                            28 | 96 => {
                                state.dispatch(AppCommand::Click(ClickAction::SettingsWallpaperApply));
                            }
                            14 => {
                                state.domain.kbd.wallpaper_path_input.pop();
                                state.domain.drawer.dirty = true;
                            }
                            _ => {
                                if !state.runtime.wl.ctrl_down
                                    && !state.runtime.wl.alt_down
                                    && !state.runtime.wl.super_down
                                    && let Some(ch) =
                                        evdev_to_ascii(key, state.runtime.wl.shift_down)
                                {
                                    state.domain.kbd.wallpaper_path_input.push(ch);
                                    state.domain.drawer.dirty = true;
                                }
                            }
                        }
                        return;
                    }
                }

                if key == 1 && state.domain.drawer.sidebar_open {
                    if state.domain.comp.drag.is_some() || state.domain.comp.moving.is_some() {
                        state.domain.comp.drag = None;
                        state.domain.comp.moving = None;
                        state.domain.drawer.dirty = true;
                    } else {
                        state.dispatch(AppCommand::Click(ClickAction::ToggleSidebar));
                    }
                    return;
                }

                if key == 1 && state.domain.comp.moving.take().is_some() {
                    state.domain.drawer.dirty = true;
                    return;
                }
                if state.domain.drawer.surface_mode == SurfaceMode::Drawer
                    && state.runtime.wl.alt_down && !state.runtime.wl.ctrl_down
                    && !state.runtime.wl.super_down && (2..=10).contains(&key)
                    && state.runtime.wl.ime_preedit.is_empty() && !state.domain.drawer.menu_open
                {
                    let workspace = (key - 1) as usize;
                    if state.runtime.wl.shift_down && state.domain.comp.moving.is_none() {
                        let Some(win) = state.domain.comp.windows.iter().find(|w| w.is_focused)
                        else { return; };
                        state.dispatch(AppCommand::Click(ClickAction::BeginMove(win.id)));
                        if state.domain.comp.moving.is_none() {
                            return;
                        }
                    }
                    let action = if let Some(id) = state.domain.comp.moving {
                        ClickAction::MoveHere(id, workspace)
                    } else {
                        ClickAction::Workspace(workspace)
                    };
                    state.dispatch(AppCommand::Click(action));
                    return;
                }
                // Ctrl+Shift+0/1/2: 위젯 너비 프리셋 전환
                if state.domain.drawer.surface_mode == SurfaceMode::Drawer
                    && state.runtime.wl.ctrl_down
                    && state.runtime.wl.shift_down
                {
                    match key {
                        11 | 82 => {
                            state.dispatch(AppCommand::SetWidthPreset(0));
                            return;
                        }
                        2 | 79 => {
                            state.dispatch(AppCommand::SetWidthPreset(1));
                            return;
                        }
                        3 | 80 => {
                            state.dispatch(AppCommand::SetWidthPreset(2));
                            return;
                        }
                        _ => {}
                    }
                }

                // Ctrl+= / Ctrl+- / Ctrl+0: UI 요소 크기만 확대/축소/초기화
                if state.runtime.wl.ctrl_down {
                    match key {
                        13 => {
                            state.dispatch(AppCommand::ZoomDelta(1.0));
                            return;
                        }
                        12 => {
                            state.dispatch(AppCommand::ZoomDelta(-1.0));
                            return;
                        }
                        11 if !state.runtime.wl.shift_down => {
                            state.dispatch(AppCommand::ZoomReset);
                            return;
                        }
                        _ => {}
                    }
                }

                // Embedded Term CLI mode: forward keys directly to PTY
                if state.is_term_cli_active() {
                    // Ignore pure modifier keys
                    if matches!(key, 29 | 42 | 54 | 56 | 97 | 100 | 125 | 126) {
                        return;
                    }
                    // Ctrl+Shift+F: toggle terminal search bar
                    if state.runtime.wl.ctrl_down && state.runtime.wl.shift_down && key == 33 {
                        state.dispatch(AppCommand::Click(ClickAction::TermToggleSearch));
                        return;
                    }
                    // Ctrl+Shift+T: open new terminal session tab
                    if state.runtime.wl.ctrl_down && state.runtime.wl.shift_down && key == 20 {
                        state.dispatch(AppCommand::Click(ClickAction::TermNewSession));
                        return;
                    }
                    // Ctrl+Shift+W: close current terminal session tab
                    if state.runtime.wl.ctrl_down && state.runtime.wl.shift_down && key == 17 {
                        let idx = state.domain.kbd.term_snapshot.active_session;
                        state.dispatch(AppCommand::Click(ClickAction::TermCloseSession(idx)));
                        return;
                    }
                    // Route keys to search bar while terminal search is open
                    if state.domain.kbd.term_search_open {
                        match key {
                            14 => {
                                state.domain.kbd.term_search_query.pop();
                                state.refresh_term_snapshot();
                                state.domain.drawer.dirty = true;
                            }
                            28 | 96 => {
                                let len = state.domain.kbd.term_search_matches.len();
                                if len > 0 {
                                    if state.runtime.wl.shift_down {
                                        state.domain.kbd.term_search_idx =
                                            (state.domain.kbd.term_search_idx + len - 1) % len;
                                    } else {
                                        state.domain.kbd.term_search_idx =
                                            (state.domain.kbd.term_search_idx + 1) % len;
                                    }
                                    state.domain.drawer.dirty = true;
                                }
                            }
                            _ => {
                                if !state.runtime.wl.ctrl_down
                                    && !state.runtime.wl.alt_down
                                    && let Some(ch) =
                                        evdev_to_ascii(key, state.runtime.wl.shift_down)
                                {
                                    state.domain.kbd.term_search_query.push(ch);
                                    state.refresh_term_snapshot();
                                    state.domain.drawer.dirty = true;
                                }
                            }
                        }
                        return;
                    }
                    // Ctrl+C: copy selected terminal text; otherwise forward Ctrl+C as SIGINT.
                    if state.runtime.wl.ctrl_down
                        && !state.runtime.wl.shift_down
                        && key == 46
                        && let Some((a, b)) = state.domain.kbd.normalized_term_sel()
                    {
                        let text = state.domain.kbd.term_snapshot.extract_selection(a, b);
                        if !text.is_empty() {
                            state.copy_with_feedback(text, "✓".into());
                            state.domain.kbd.clear_term_selection();
                            state.domain.drawer.dirty = true;
                        }
                        return;
                    }
                    // Ctrl+V: paste clipboard into PTY (Bracketed Paste aware)
                    if state.runtime.wl.ctrl_down && !state.runtime.wl.shift_down && key == 47 {
                        state.request_clipboard(
                            false,
                            crate::app::ClipboardRequestKind::PasteIntoActiveInput,
                        );
                        return;
                    }
                    // Shift+PageUp / Shift+PageDown: scrollback
                    if state.runtime.wl.shift_down && key == 104 {
                        state.runtime.term_pty.scroll_lines(5);
                        state.refresh_term_snapshot();
                        state.domain.drawer.dirty = true;
                        return;
                    }
                    if state.runtime.wl.shift_down && key == 109 {
                        state.runtime.term_pty.scroll_lines(-5);
                        state.refresh_term_snapshot();
                        state.domain.drawer.dirty = true;
                        return;
                    }
                    let ascii = evdev_to_ascii(key, state.runtime.wl.shift_down);
                    let app_cursor = state.domain.kbd.term_snapshot.app_cursor;
                    if let Some(bytes) = crate::services::term_pty::evdev_to_pty_bytes(
                        key,
                        state.runtime.wl.ctrl_down,
                        state.runtime.wl.shift_down,
                        state.runtime.wl.alt_down,
                        app_cursor,
                        ascii,
                    ) {
                        state.domain.kbd.clear_term_selection();
                        state.runtime.term_pty.write_bytes(&bytes);
                        state.refresh_term_snapshot();
                        state.domain.drawer.dirty = true;
                    }
                    return;
                }

                if let Some(panel) = state.domain.translation_panel() {
                    match key {
                        103 | 108 if panel != ClickAction::TranslateToggleSettings => {
                            state.dispatch(AppCommand::ScrollWheel { delta: if key == 103 { -1 } else { 1 } });
                        }
                        _ => {}
                    }
                    return;
                }
                if state.domain.drawer.active_tab == TabId::Ai && state.domain.ai.dashboard_return.is_some() {
                    if state.domain.control.git.is_some() {
                        state.handle_git_key(key);
                        return;
                    }
                    if key == 34 && !state.runtime.wl.ctrl_down && !state.runtime.wl.alt_down && !state.runtime.wl.super_down {
                        let open = crate::state::git_files::Action::Open(None, false);
                        state.dispatch(AppCommand::Click(ClickAction::Git(open)));
                        return;
                    }
                    use crate::state::control_state::DashboardPage as Page;
                    let page = state.domain.control.dashboard_page;
                    if page == Page::Activity {
                        let control = &state.domain.control;
                        let list = control.activity.detail.is_none();
                        let tasks = control.activity.tasks();
                        let index = control.dashboard_offset;
                        let action = match key {
                            14 | 105 => ClickAction::CloseDashboard,
                            28 | 96 | 106 if list && index < tasks.len() => ClickAction::ActivityTask(tasks[index].id),
                            103 if list => ClickAction::DashboardOffset(index.saturating_sub(1)),
                            108 if list && index + 1 < tasks.len() => ClickAction::DashboardOffset(index + 1),
                            104 | 109 | 103 | 108 => {
                                state.dispatch(AppCommand::ScrollWheel { delta: if key < 108 { -1 } else { 1 } });
                                return;
                            }
                            _ => return,
                        };
                        state.dispatch(AppCommand::Click(action));
                        return;
                    }
                    let control = &state.domain.control;
                    let action = match key {
                        103 | 108 if matches!(page, Page::Overview | Page::Usage) => {
                            let count = state.domain.drawer.hitboxes.iter()
                                .filter(|hit| matches!(hit.action, ClickAction::DashboardBucket(_))).count();
                            if count == 0 { return; }
                            let next = match (control.dashboard_bucket, key) {
                                (None, 103) => count - 1,
                                (None, _) => 0,
                                (Some(i), 103) => (i + count - 1) % count,
                                (Some(i), _) => (i + 1) % count,
                            };
                            ClickAction::DashboardBucket(next)
                        }
                        103 | 108 if let Page::Quotas(filter) = page => {
                            let i = filter.map_or(0, |p| p + 1);
                            let next = (i + if key == 103 { 3usize } else { 1 }) % 4;
                            ClickAction::DashboardPage(Page::Quotas(next.checked_sub(1)))
                        }
                        14 | 28 | 96 if let Some(i) = control.dashboard_bucket => ClickAction::DashboardBucket(i),
                        103 | 104 | 108 | 109 => {
                            state.dispatch(AppCommand::ScrollWheel { delta: if key < 108 { -1 } else { 1 } });
                            return;
                        }
                        105 | 106 => ClickAction::DashboardPage(page.step(key == 106)),
                        2..=7 => ClickAction::DashboardPage(crate::state::control_state::DashboardPage::Chart(
                            crate::services::agent_metrics::Metric::ALL[(key - 2) as usize],
                        )),
                        8 => ClickAction::DashboardPage(crate::state::control_state::DashboardPage::Limits),
                        11 | 14 => ClickAction::DashboardPage(Default::default()),
                        17 if !matches!(page, Page::Quotas(_) | Page::Billing) =>
                            ClickAction::DashboardPeriod(!control.dashboard_week),
                        _ => return,
                    };
                    state.dispatch(AppCommand::Click(action));
                    return;
                }
                if state.domain.drawer.active_tab == TabId::Ai && state.domain.ai.history_open {
                    match key {
                        103 | 108 => {
                            state.domain.ai.move_history(if key == 103 { -1 } else { 1 });
                            state.domain.drawer.dirty = true;
                        }
                        28 | 96 => {
                            if let Some(idx) = state.domain.ai.history_selection() {
                                state.dispatch(AppCommand::Click(ClickAction::AiLoadSession(idx)));
                            }
                        }
                        _ => {}
                    }
                    return;
                }
                if !matches!(key, 28 | 96 | 29 | 42 | 54 | 56 | 97 | 100 | 125 | 126) {
                    state.disarm_submit();
                }
                if state.domain.drawer.active_tab == TabId::Ai {
                    use crate::state::ai_state::AiSelector::{Model, Permission, Provider, Plugins};
                    if state.runtime.wl.ctrl_down && key == 50 {
                        state.dispatch(AppCommand::Click(ClickAction::AiToggleSelector(Model)));
                        state.domain.ai.selector_row = state.domain.ai.selector.map(|_| 0);
                        return;
                    }
                    if matches!(key, 104 | 109) && state.domain.ai.is_cmd_palette_visible() {
                        state.dispatch(AppCommand::Click(ClickAction::AiPalettePage(
                            if key == 104 { -1 } else { 1 },
                        )));
                        return;
                    }
                    if let Some(selector) = state.domain.ai.selector {
                        let items = crate::ui::ai_tab::selector_items(&state.domain.ai, selector, state.domain.theme.ui_config.language);
                        let row = state.domain.ai.selector_row.unwrap_or(0).min(items.len() - 1);
                        match key {
                            105 | 106 => {
                                let next = match (selector, key) {
                                    (Model, 105) | (Plugins, 106) => Provider,
                                    (Permission, 106) | (Provider, 105) => Plugins,
                                    (Model, 106) | (Plugins, 105) => Permission,
                                    _ => Model,
                                };
                                state.dispatch(AppCommand::Click(ClickAction::AiToggleSelector(next)));
                                state.domain.ai.selector_row = Some(0);
                            }
                            104 | 109 if selector == Plugins => {
                                state.dispatch(AppCommand::Click(ClickAction::AiPluginsPage(
                                    if key == 104 { -1 } else { 1 }
                                )));
                            }
                            103 => state.domain.ai.selector_row = Some(row.saturating_sub(1)),
                            108 => state.domain.ai.selector_row = Some((row + 1).min(items.len() - 1)),
                            28 | 96 => state.dispatch(AppCommand::Click(items[row].action)),
                            _ => {}
                        }
                        state.domain.drawer.dirty = true;
                        return;
                    }
                }
                if state.runtime.wl.ctrl_down && key == 30 {
                    state.commit_ime_preedit();
                    let has_text = state
                        .active_input_with_cursor_mut()
                        .map(|(buf, cursor)| {
                            if !buf.is_empty() {
                                *cursor = buf.len();
                                true
                            } else {
                                false
                            }
                        })
                        .unwrap_or(false);
                    if has_text {
                        state.domain.drawer.clear_output_selection();
                        state.set_selection_anchor(Some(0));
                        state.domain.drawer.reset_cursor_blink();
                        state.domain.drawer.dirty = true;
                    }
                    return;
                }
                if state.runtime.wl.ctrl_down && !state.runtime.wl.shift_down && key == 46 {
                    state.commit_ime_preedit();
                    if let Some((start, end)) = state.selection_range()
                        && let Some((buf, _)) = state.active_input_with_cursor()
                    {
                        let s = rice_input::clamp_cursor(buf, start);
                        let e = rice_input::clamp_cursor(buf, end);
                        if s < e {
                            copy_to_clipboard(&buf[s..e]);
                        }
                    } else if let Some(sel) = state.domain.drawer.output_sel
                        && !sel.is_empty()
                    {
                        let mut parts: Vec<(usize, String)> = Vec::new();
                        for obox in &state.domain.drawer.output_text_boxes {
                            if let Some((raw_s, raw_e)) =
                                sel.range_for_box(obox.card_idx, obox.text.len())
                            {
                                let s = rice_input::clamp_cursor(&obox.text, raw_s);
                                let e = rice_input::clamp_cursor(&obox.text, raw_e);
                                if s < e {
                                    parts.push((obox.card_idx, obox.text[s..e].to_string()));
                                }
                            }
                        }
                        parts.sort_by_key(|(id, _)| *id);
                        if !parts.is_empty() {
                            let joined: String = parts
                                .into_iter()
                                .map(|(_, txt)| txt)
                                .collect::<Vec<_>>()
                                .join("\n");
                            copy_to_clipboard(&joined);
                        }
                    }
                    return;
                }
                if state.domain.drawer.active_tab == TabId::Memo && state.runtime.wl.ctrl_down
                    && !state.runtime.wl.alt_down && !state.runtime.wl.super_down
                {
                    // Shift+X must reach the Markdown command before the generic cut handler.
                    if let Some(action) = state.domain.memo.shortcut(key, state.runtime.wl.shift_down) {
                        state.dispatch(AppCommand::Click(ClickAction::Memo(action)));
                        return;
                    }
                    // A source language or a Markdown fence has no task command.
                    // Never reinterpret its chord as a destructive cut.
                    if key == 45 && state.runtime.wl.shift_down && state.domain.editing_memo() {
                        return;
                    }
                    let action = match key {
                        _ if state.runtime.wl.shift_down => None,
                        49 => Some(ClickAction::MemoNew),   // Ctrl+N
                        33 => Some(ClickAction::MemoList),  // Ctrl+F
                        31 => Some(ClickAction::MemoRetry), // Ctrl+S
                        _ => None,
                    };
                    if let Some(action) = action {
                        state.dispatch(AppCommand::Click(action));
                        return;
                    }
                }
                // Ctrl+G switches between app layouts.
                if state.runtime.wl.ctrl_down
                    && !state.runtime.wl.shift_down
                    && key == 34
                    && state.domain.apps_active()
                {
                    state.dispatch(AppCommand::AppsToggleViewMode);
                    return;
                }
                // Super+T (Translate 탭): 즉시 번역 실행
                if state.runtime.wl.super_down
                    && key == 20
                    && state.domain.drawer.active_tab == TabId::Translate
                {
                    state.dispatch(AppCommand::TriggerTranslate(None));
                    return;
                }
                // Ctrl+R (Translate 탭): Deep 재번역 실행
                if state.runtime.wl.ctrl_down
                    && key == 19
                    && state.domain.drawer.active_tab == TabId::Translate
                {
                    state.dispatch(AppCommand::TriggerTranslate(Some(TranslateMode::Deep)));
                    return;
                }
                // Ctrl+Shift+C (Translate 탭): 번역 결과 즉시 복사
                if state.runtime.wl.ctrl_down
                    && state.runtime.wl.shift_down
                    && key == 46
                    && state.domain.drawer.active_tab == TabId::Translate
                {
                    state.dispatch(AppCommand::Click(ClickAction::TranslateCopy));
                    return;
                }
                // The shortcut search lives in System > Keyboard. PTYs own Ctrl+F.
                if state.runtime.wl.ctrl_down
                    && key == 33
                    && state.domain.drawer.active_tab == TabId::System
                {
                    state.dispatch(AppCommand::OpenSystemKeyboard);
                    state.domain.kbd.term_scroll = 0.0;
                    state.domain.drawer.dirty = true;
                    return;
                }
                // Ctrl+Z / Ctrl+Y / Ctrl+Shift+Z
                if state.runtime.wl.ctrl_down && key == 44 {
                    let changed = if state.runtime.wl.shift_down {
                        state.redo_active_input()
                    } else {
                        state.undo_active_input()
                    };
                    if changed {
                        state.domain.drawer.dirty = true;
                    }
                    return;
                }
                if state.runtime.wl.ctrl_down && key == 21 {
                    if state.redo_active_input() {
                        state.domain.drawer.dirty = true;
                    }
                    return;
                }
                if state.runtime.wl.ctrl_down && key == 45 {
                    state.commit_ime_preedit();
                    if let Some((start, end)) = state.selection_range() {
                        state.push_undo_snapshot();
                        if let Some((buf, cursor)) = state.active_input_with_cursor_mut() {
                            copy_to_clipboard(&buf[start..end]);
                            buf.drain(start..end);
                            *cursor = start;
                        }
                        state.clear_selection();
                        if state.domain.apps_active() {
                            state.domain.apps.reset_selection();
                        }
                        state.domain.drawer.dirty = true;
                    }
                    return;
                }
                if state.runtime.wl.ctrl_down && key == 47 {
                    state.commit_ime_preedit();
                    if !state.paste_memo_image() {
                        state.request_clipboard(false, ClipboardRequestKind::PasteIntoActiveInput);
                    }
                    return;
                }

                match key {
                    1 => state.set_drawer_focus(false),
                    14 | 111 if state.domain.apps_active() && !state.domain.files.show_search => {}
                    15 if state.domain.editing_memo() && !state.runtime.wl.alt_down && !state.runtime.wl.super_down => {
                        state.commit_ime_preedit();
                        if state.domain.memo.indent_selection(state.runtime.wl.shift_down) {
                            state.domain.drawer.reset_cursor_blink();
                            state.domain.drawer.dirty = true;
                        }
                    }
                    15 => {
                        if state.domain.drawer.active_tab == TabId::Ai
                            && state.domain.ai.is_cmd_palette_visible()
                            && let Some(action) = state.domain.ai.selected_palette_action()
                        {
                            state.dispatch(AppCommand::Click(action));
                        }
                    }
                    103 | 108 if state.domain.drawer.active_tab == TabId::Memo
                        && state.domain.memo.view == crate::state::memo::MemoView::List =>
                    {
                        state.commit_ime_preedit();
                        let memo = &mut state.domain.memo;
                        memo.sync_search();
                        let last = memo.matches().len().saturating_sub(1);
                        let delta = if key == 103 { -1 } else { 1 };
                        memo.highlight = memo.highlight.saturating_add_signed(delta).min(last);
                        let first = (memo.highlight + 1).saturating_sub(memo.list_capacity.max(1));
                        memo.list_offset = memo.list_offset.clamp(first, memo.highlight);
                        state.domain.drawer.dirty = true;
                    }
                    103 => match state.domain.drawer.active_tab {
                        TabId::Files if state.domain.apps_active() => {
                            let step = if state.domain.apps.view_mode
                                == crate::state::apps_state::AppsViewMode::Grid
                            {
                                state.domain.apps.last_grid_cols.max(1)
                            } else {
                                1
                            };
                            state.domain.apps.follow_selected = true;
                            if state.domain.apps.selected >= step {
                                state.domain.apps.selected -= step;
                                state.domain.drawer.dirty = true;
                            } else if state.domain.apps.selected > 0 {
                                state.domain.apps.selected = 0;
                                state.domain.drawer.dirty = true;
                            } else if state.domain.apps.scroll > 0 {
                                state.domain.drawer.dirty = true;
                            }
                        }
                        TabId::Term | TabId::System => {
                            let step = 48.0 * (state.domain.drawer.scale.max(1) as f32);
                            state.domain.kbd.term_scroll =
                                (state.domain.kbd.term_scroll - step).max(0.0);
                            state.domain.drawer.dirty = true;
                        }
                        TabId::Ai if state.domain.ai.is_cmd_palette_visible() => {
                            state.domain.ai.move_in_palette(-1);
                            state.domain.drawer.dirty = true;
                        }
                        TabId::Ai | TabId::Translate | TabId::Files | TabId::Memo => {
                            state.move_cursor_vertical(-1, state.runtime.wl.shift_down);
                            state.domain.drawer.dirty = true;
                        }
                    },
                    108 => match state.domain.drawer.active_tab {
                        TabId::Files if state.domain.apps_active() => {
                            let step = if state.domain.apps.view_mode
                                == crate::state::apps_state::AppsViewMode::Grid
                            {
                                state.domain.apps.last_grid_cols.max(1)
                            } else {
                                1
                            };
                            state.domain.apps.follow_selected = true;
                            state.domain.apps.selected =
                                state.domain.apps.selected.saturating_add(step);
                            state.domain.drawer.dirty = true;
                        }
                        TabId::Term | TabId::System => {
                            let step = 48.0 * (state.domain.drawer.scale.max(1) as f32);
                            state.domain.kbd.term_scroll = (state.domain.kbd.term_scroll + step)
                                .min(state.domain.kbd.term_max_scroll);
                            state.domain.drawer.dirty = true;
                        }
                        TabId::Ai if state.domain.ai.is_cmd_palette_visible() => {
                            state.domain.ai.move_in_palette(1);
                            state.domain.drawer.dirty = true;
                        }
                        TabId::Ai | TabId::Translate | TabId::Files | TabId::Memo => {
                            state.move_cursor_vertical(1, state.runtime.wl.shift_down);
                            state.domain.drawer.dirty = true;
                        }
                    },
                    105 => {
                        if state.domain.apps_active()
                            && state.domain.apps.view_mode
                                == crate::state::apps_state::AppsViewMode::Grid
                            && (!state.domain.files.show_search || state.domain.apps.input.text.is_empty())
                        {
                            state.domain.apps.follow_selected = true;
                            state.domain.apps.selected =
                                state.domain.apps.selected.saturating_sub(1);
                        } else if state.runtime.wl.ctrl_down {
                            state.move_cursor_word_left(state.runtime.wl.shift_down);
                        } else {
                            state.move_cursor_left(state.runtime.wl.shift_down);
                        }
                        state.domain.drawer.dirty = true;
                    }
                    106 => {
                        if state.domain.apps_active()
                            && state.domain.apps.view_mode
                                == crate::state::apps_state::AppsViewMode::Grid
                            && (!state.domain.files.show_search || state.domain.apps.input.text.is_empty())
                        {
                            state.domain.apps.follow_selected = true;
                            state.domain.apps.selected =
                                state.domain.apps.selected.saturating_add(1);
                        } else if state.runtime.wl.ctrl_down {
                            state.move_cursor_word_right(state.runtime.wl.shift_down);
                        } else {
                            state.move_cursor_right(state.runtime.wl.shift_down);
                        }
                        state.domain.drawer.dirty = true;
                    }
                    102 => {
                        state.move_cursor_home(state.runtime.wl.shift_down);
                        state.domain.drawer.dirty = true;
                    }
                    107 => {
                        state.move_cursor_end(state.runtime.wl.shift_down);
                        state.domain.drawer.dirty = true;
                    }
                    111 => {
                        if state.runtime.wl.ime_preedit.is_empty() {
                            if state.runtime.wl.ctrl_down {
                                state.delete_word_forward();
                            } else {
                                state.delete_at_cursor();
                            }
                            if state.domain.apps_active() {
                                state.domain.apps.reset_selection();
                            }
                            state.domain.drawer.dirty = true;
                        }
                    }
                    28 | 96 => match state.domain.drawer.active_tab {
                        TabId::Memo => {
                            state.commit_ime_preedit();
                            if state.domain.memo.editing() {
                                state.domain.memo.insert_newline(state.runtime.wl.shift_down);
                                state.domain.drawer.reset_cursor_blink();
                            } else if state.domain.memo.view == MemoView::List {
                                state.domain.memo.sync_search();
                                if let Some(&index) = state.domain.memo.matches().get(state.domain.memo.highlight) {
                                    state.dispatch(AppCommand::Click(ClickAction::MemoOpen(index)));
                                }
                            }
                            state.domain.drawer.dirty = true;
                        }
                        TabId::Ai
                            if state.domain.ai.is_cmd_palette_visible()
                                && !state.runtime.wl.ctrl_down =>
                        {
                            if let Some(action) = state.domain.ai.selected_palette_action() {
                                state.dispatch(AppCommand::Click(action));
                            }
                        }
                        TabId::Ai | TabId::Translate => {
                            state.commit_ime_preedit();
                            if state.runtime.wl.shift_down && !state.runtime.wl.ctrl_down {
                                state.insert_at_cursor("\n");
                                state.domain.drawer.submit_armed = false;
                                state.domain.drawer.dirty = true;
                            } else {
                                state.dispatch(AppCommand::SubmitActiveInput);
                            }
                        }
                        TabId::Files if state.domain.apps_active() => {
                            state.disarm_submit();
                            state.launch_selected_app();
                        }
                        TabId::Files | TabId::Term | TabId::System => {
                            state.disarm_submit();
                        }
                    },
                    14 => {
                        state.disarm_submit();
                        if !state.runtime.wl.ime_preedit.is_empty() {
                            state.reset_ime_input();
                            state.domain.drawer.dirty = true;
                        } else {
                            if state.runtime.wl.ctrl_down {
                                state.delete_word_backward();
                            } else {
                                state.backspace_at_cursor();
                            }
                            if state.domain.apps_active() {
                                state.domain.apps.reset_selection();
                            }
                            state.domain.drawer.dirty = true;
                        }
                    }
                    _ => {
                        state.disarm_submit();
                        if !state.runtime.wl.ctrl_down
                            && !state.runtime.wl.alt_down
                            && !state.runtime.wl.super_down
                            && (state.domain.drawer.active_tab != TabId::Files || state.domain.active_input().is_some())
                            && let Some(ch) = evdev_to_ascii(key, state.runtime.wl.shift_down)
                        {
                            let mut tmp = [0u8; 4];
                            let s_ch = ch.encode_utf8(&mut tmp);
                            state.insert_at_cursor(s_ch);
                            if state.domain.apps_active() {
                                state.domain.apps.reset_selection();
                            }
                            state.domain.drawer.dirty = true;
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

impl AppState {
    fn is_over_selectable_text(&self, px: f32, py: f32, has_hitbox: bool) -> bool {
        if has_hitbox
            || self.domain.drawer.surface_mode != SurfaceMode::Drawer
            || self.domain.drawer.menu_open
            || self.domain.drawer.info_modal_open
        {
            return false;
        }
        let s = self.domain.drawer.scale.max(1) as f32;
        let x = px * s;
        let y = py * s;
        if let Some(preview) = self.domain.git_preview() {
            return preview.text.borrow().contains(x, y);
        }
        if let Some((bx, by, bw, bh, _)) = self.domain.drawer.active_input_box
            && x >= bx - 6.0 * s
            && x <= bx + bw + 6.0 * s
            && y >= by - 6.0 * s
            && y <= by + bh + 6.0 * s
        {
            return true;
        }
        self.domain.drawer.output_text_boxes.iter().any(|b| {
            let vis_top = b.top.max(b.clip_top);
            let vis_bot = b.bottom.min(b.clip_bottom);
            x >= b.left - 4.0 * s && x <= b.left + b.width + 4.0 * s && y >= vis_top && y <= vis_bot
        })
    }

    fn update_drawer_hover(&mut self, px: f32, py: f32, is_enter: bool) {
        let next_hover = self.domain.drawer.hitboxes.iter().rev()
            .find(|hb| hb.contains(px, py)).map(|hb| hb.action);
        if next_hover != self.domain.drawer.hovered_action {
            self.domain.drawer.hovered_action = next_hover;
            if next_hover.is_some() {
                self.domain.drawer.anim_hover_t = 0.0;
            }
            self.domain.drawer.anim_last_tick = std::time::Instant::now();
            self.domain.drawer.dirty = true;
        }
        let desired_shape = if self.domain.drawer.mouse_selecting
            || self.domain.drawer.output_selecting
            || self.is_over_selectable_text(px, py, next_hover.is_some())
        {
            Shape::Text
        } else if matches!(next_hover, Some(act) if act != ClickAction::ModalCard)
        {
            Shape::Pointer
        } else {
            Shape::Default
        };
        self.update_cursor_shape(desired_shape, is_enter);
    }

    fn update_cursor_shape(&mut self, shape: Shape, force: bool) {
        if !force && self.runtime.wl.current_cursor_shape == shape {
            return;
        }
        if let Some(ref dev) = self.runtime.wl.cursor_shape_device
            && self.runtime.wl.pointer_enter_serial != 0
        {
            dev.set_shape(self.runtime.wl.pointer_enter_serial, shape);
            self.runtime.wl.current_cursor_shape = shape;
        }
    }
}

impl PointerHandler for AppState {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            if self.runtime.locus_surface.matches_surface(&event.surface) {
                let s = layer_scale(self.runtime.locus_surface.layer_surface.as_ref()) as f32;
                let (px, py) = (event.position.0 as f32 * s, event.position.1 as f32 * s);
                match event.kind {
                    PointerEventKind::Enter { serial } => {
                        self.runtime.wl.pointer_enter_serial = serial;
                        if let Some(ref mut r) = self.runtime.locus_surface.renderer {
                            r.pointer_pos = [px, py];
                        }
                        let hovered = self
                            .runtime
                            .locus_surface
                            .hitboxes
                            .iter()
                            .rev()
                            .find(|hb| hb.contains(px, py))
                            .map(|hb| hb.action);
                        if self.runtime.locus_surface.hovered_action != hovered {
                            self.runtime.locus_surface.hovered_action = hovered;
                            self.runtime.locus_surface.dirty = true;
                        }
                    }
                    PointerEventKind::Motion { .. } => {
                        if let Some(ref mut r) = self.runtime.locus_surface.renderer
                            && ((r.pointer_pos[0] - px).abs() > 1.5
                                || (r.pointer_pos[1] - py).abs() > 1.5)
                        {
                            r.pointer_pos = [px, py];
                            self.runtime.locus_surface.dirty = true;
                        }
                        let hovered = self
                            .runtime
                            .locus_surface
                            .hitboxes
                            .iter()
                            .rev()
                            .find(|hb| hb.contains(px, py))
                            .map(|hb| hb.action);
                        if self.runtime.locus_surface.hovered_action != hovered {
                            self.runtime.locus_surface.hovered_action = hovered;
                            self.runtime.locus_surface.dirty = true;
                        }
                    }
                    PointerEventKind::Leave { .. } => {
                        if self.runtime.locus_surface.hovered_action.is_some() {
                            self.runtime.locus_surface.hovered_action = None;
                            self.runtime.locus_surface.dirty = true;
                        }
                    }
                    PointerEventKind::Press { button: 0x110, .. } => {
                        if let Some(act) = self
                            .runtime
                            .locus_surface
                            .hitboxes
                            .iter()
                            .rev()
                            .find(|hb| hb.contains(px, py))
                            .map(|hb| hb.action)
                        {
                            self.dispatch(AppCommand::Click(act));
                        }
                    }
                    PointerEventKind::Axis { vertical, .. } => {
                        let dy = if vertical.discrete != 0 {
                            vertical.discrete as f64
                        } else {
                            vertical.absolute
                        };
                        if dy.abs() > 0.01 {
                            let step: isize = if dy > 0.0 { 1 } else { -1 };
                            let count = self.current_locus_items().len();
                            self.domain.locus.move_selection(step, count);
                            self.runtime.locus_surface.dirty = true;
                        }
                    }
                    _ => {}
                }
                continue;
            }
            if !self.runtime.wl.matches_drawer(&event.surface) || self.runtime.pending_drawer_close
            {
                continue;
            }
            match event.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                    self.runtime.wl.drawer_pointer.record(true);
                    let is_enter = if let PointerEventKind::Enter { serial } = event.kind {
                        self.runtime.wl.pointer_enter_serial = serial;
                        true
                    } else {
                        false
                    };
                    let (px, py) = (event.position.0 as f32, event.position.1 as f32);
                    self.runtime.inspector.set_pointer(Some([px, py]));
                    if self.domain.drag_scrollbar(py) {
                        self.update_cursor_shape(Shape::Pointer, is_enter);
                        continue;
                    }
                    if self.point_git_text(px, py, false) {
                        self.update_cursor_shape(Shape::Text, is_enter);
                        continue;
                    }
                    if self.domain.files.preview.drag_to(px, py) {
                        self.update_cursor_shape(Shape::Grabbing, is_enter);
                        self.domain.drawer.dirty = true;
                        continue;
                    }
                    let s = self.domain.drawer.scale.max(1) as f32;
                    if let Some(last) = self.domain.kbd.term_app_drag
                        && self.is_term_cli_active()
                        && let Some(cell) = self.domain.kbd.term_viewport.cell_from_px(px * s, py * s)
                        && cell != last
                    {
                        self.runtime.term_pty.send_mouse_sgr(32, cell.1, cell.0, true);
                        self.domain.kbd.term_app_drag = Some(cell);
                    }
                    if let Some((anchor, (start_x, start_y))) = self.domain.kbd.term_mouse_pending
                        && (px - start_x).hypot(py - start_y) >= 4.0
                    {
                        self.domain.kbd.term_mouse_pending = None;
                        if let Some(cell) =
                            self.domain.kbd.term_viewport.cell_from_px(px * s, py * s)
                        {
                            self.domain.kbd.drag_term_selection(anchor, cell);
                            self.domain.drawer.dirty = true;
                        }
                    }
                    let memo_drag = self.domain.drawer.mouse_selecting && self.domain.editing_memo();
                    let sel_buf_copy = if self.domain.drawer.mouse_selecting && !memo_drag {
                        self.active_input_with_cursor().map(|(b, _)| b.to_string())
                    } else {
                        None
                    };
                    let mut dragged_pos = None;
                    if memo_drag
                        && let Some((bx, by, _, _, _)) = self.domain.drawer.active_input_box
                    {
                        let memo = &mut self.domain.memo;
                        if memo.layout.current(&memo.editor.text) {
                            dragged_pos = Some(memo.layout.hit(
                                px * s - bx,
                                py * s - by + memo.input_scroll,
                            ));
                        }
                    }
                    if let Some(ref mut renderer) = self.runtime.renderer {
                        let new_pos = [px * s, py * s];
                        if self.runtime.wl.alt_only() || self.domain.drawer.inspect_once
                            || (renderer.pointer_pos[0] - new_pos[0]).abs() > 1.5
                            || (renderer.pointer_pos[1] - new_pos[1]).abs() > 1.5
                        {
                            renderer.pointer_pos = new_pos;
                            self.domain.drawer.dirty = true;
                        }
                        if let (Some(buf_copy), Some((bx, by, bw, _bh, bfs))) =
                            (sel_buf_copy.as_ref(), self.domain.drawer.active_input_box)
                        {
                            let in_scroll = self.domain.input_scroll();
                            dragged_pos = Some(renderer.hit_test_cursor(
                                buf_copy,
                                bw,
                                100_000.0,
                                bfs,
                                px * s - bx,
                                py * s - by + in_scroll,
                            ));
                        }
                    }
                    if let Some(byte_pos) = dragged_pos
                        && let Some((_, cursor)) = self.active_input_with_cursor_mut()
                        && *cursor != byte_pos
                    {
                        *cursor = byte_pos;
                        self.domain.drawer.reset_cursor_blink();
                        self.domain.drawer.dirty = true;
                    } else if self.domain.drawer.output_selecting
                        && let Some(sel) = self.domain.drawer.output_sel
                        && !self.domain.drawer.output_text_boxes.is_empty()
                        && let Some(ref mut renderer) = self.runtime.renderer
                    {
                        let pxs = px * s;
                        let pys = py * s;
                        // Pick the box directly under pointer, or the nearest box vertically when
                        // dragging across gaps between paragraphs / list items.
                        let target_box = self
                            .domain
                            .drawer
                            .output_text_boxes
                            .iter()
                            .find(|b| {
                                let vis_top = b.top.max(b.clip_top);
                                let vis_bot = b.bottom.min(b.clip_bottom);
                                pys >= vis_top && pys <= vis_bot
                            })
                            .or_else(|| {
                                self.domain.drawer.output_text_boxes.iter().min_by(|a, b| {
                                    let dist = |box_item: &crate::OutputTextBox| {
                                        if pys < box_item.top {
                                            box_item.top - pys
                                        } else if pys > box_item.bottom {
                                            pys - box_item.bottom
                                        } else {
                                            0.0
                                        }
                                    };
                                    dist(a)
                                        .partial_cmp(&dist(b))
                                        .unwrap_or(std::cmp::Ordering::Equal)
                                })
                            })
                            .cloned();
                        if let Some(obox) = target_box {
                            let byte_pos = if pys < obox.top {
                                0
                            } else if pys > obox.bottom {
                                obox.text.len()
                            } else {
                                renderer.hit_test_cursor(
                                    &obox.text,
                                    obox.width,
                                    100_000.0,
                                    obox.font_size,
                                    (pxs - obox.left).max(0.0),
                                    pys - obox.top,
                                )
                            };
                            if obox.card_idx != sel.focus_box || byte_pos != sel.focus_byte {
                                self.domain.drawer.output_sel =
                                    Some(crate::state::drawer::OutputSelection {
                                        anchor_box: sel.anchor_box,
                                        anchor_byte: sel.anchor_byte,
                                        focus_box: obox.card_idx,
                                        focus_byte: byte_pos,
                                    });
                                self.domain.drawer.dirty = true;
                            }
                        }
                    } else if self.domain.kbd.term_selecting
                        && self.is_term_cli_active()
                        && let Some((anchor, focus)) = self.domain.kbd.term_sel
                        && let Some(cell) =
                            self.domain.kbd.term_viewport.cell_from_px(px * s, py * s)
                        && cell != focus
                    {
                        self.domain.kbd.drag_term_selection(anchor, cell);
                        self.domain.drawer.dirty = true;
                    }
                    self.update_drawer_hover(px, py, is_enter);
                }
                PointerEventKind::Leave { .. } => {
                    self.domain.comp.drag = None;
                    self.runtime.wl.drawer_pointer.record(false);
                    self.runtime.inspector.set_pointer(None);
                    self.domain.drawer.inspect_once = false;
                    self.runtime.wl.current_cursor_shape = Shape::Default;
                    if let Some(ref mut renderer) = self.runtime.renderer {
                        renderer.pointer_pos = [-1000.0, -1000.0];
                        self.domain.drawer.dirty = true;
                    }
                    self.domain.drawer.scroll_drag = None;
                    self.domain.files.preview.end_drag();
                    self.end_git_selection();
                    if self.domain.drawer.hovered_action.is_some() {
                        self.domain.drawer.hovered_action = None;
                        self.domain.drawer.anim_hover_t = 0.0;
                        self.domain.drawer.anim_last_tick = std::time::Instant::now();
                        self.domain.drawer.dirty = true;
                    }
                }
                PointerEventKind::Axis { vertical, .. } => {
                    if ComponentInspector::active(&self.domain, self.runtime.wl.alt_only()) {
                        continue;
                    }
                    let delta = if vertical.discrete != 0 {
                        vertical.discrete
                    } else if vertical.absolute > 0.0 {
                        1
                    } else if vertical.absolute < 0.0 {
                        -1
                    } else {
                        0
                    };
                    if delta != 0 {
                        let (x, y) = (event.position.0 as f32, event.position.1 as f32);
                        let s = self.domain.drawer.scale.max(1) as f32;
                        if self.domain.drawer.in_sidebar(x) {
                            let drawer = &self.domain.drawer;
                            let over_map = drawer.hitboxes.iter().any(|h| h.contains(x,y)
                                && matches!(h.action, ClickAction::Workspace(_)));
                            if over_map && !drawer.menu_open
                                && !drawer.info_modal_open && self.domain.comp.drag.is_none()
                            {
                                let map = &self.domain.comp;
                                if self.runtime.wl.shift_down {
                                    let row: Vec<_> = map.windows.iter()
                                        .filter(|v| v.workspace == map.active_workspace).collect();
                                    if let Some(i) = row.iter().position(|v| v.is_focused)
                                        && let Some(next) = i.checked_add_signed(delta.signum() as isize)
                                        && let Some(win) = row.get(next)
                                    {
                                        self.dispatch(AppCommand::Click(ClickAction::MapFocus(win.id)));
                                    }
                                } else {
                                    let workspace = (map.active_workspace as i32 + delta.signum()).clamp(1,9);
                                    self.dispatch(AppCommand::Click(ClickAction::Workspace(workspace as usize)));
                                }
                            }
                            continue;
                        }
                        if self.domain.drawer.active_tab == TabId::Ai
                            && !self.domain.drawer.menu_open && !self.domain.drawer.info_modal_open
                        {
                            let page = delta.signum() as isize;
                            if self.domain.ai.selector == Some(crate::state::ai_state::AiSelector::Plugins) {
                                self.dispatch(AppCommand::Click(ClickAction::AiPluginsPage(page)));
                                continue;
                            }
                            if self.domain.ai.is_cmd_palette_visible() {
                                self.dispatch(AppCommand::Click(ClickAction::AiPalettePage(page)));
                                continue;
                            }
                        }
                        if self.domain.drawer.surface_mode == SurfaceMode::Drawer
                            && self.domain.route_editor_wheel(x, y, delta, self.runtime.wl.ime_preedit.len())
                        {
                            continue;
                        }
                        if self.domain.files_active()
                            && self.domain.files.editing.is_none()
                            && self.domain.files.preview.wheel(x, y, delta, self.runtime.wl.ctrl_down)
                        {
                            self.domain.drawer.dirty = true;
                            continue;
                        }
                        if self.is_term_cli_active() {
                            if self.domain.kbd.term_viewport.cell_from_px(x*s,y*s).is_none() {
                                continue;
                            }
                            let snap = &self.domain.kbd.term_snapshot;
                            if snap.mouse_reporting {
                                let (px, py) = (event.position.0 as f32, event.position.1 as f32);
                                let s = self.domain.drawer.scale.max(1) as f32;
                                let (row, col) = self
                                    .domain
                                    .kbd
                                    .term_viewport
                                    .cell_from_px(px * s, py * s)
                                    .unwrap_or((0, 0));
                                let btn = if delta < 0 { 64 } else { 65 };
                                self.runtime.term_pty.send_mouse_sgr(btn, col, row, true);
                            } else if snap.alt_screen {
                                let seq: &[u8] = if delta < 0 { b"\x1b[A" } else { b"\x1b[B" };
                                for _ in 0..3 {
                                    self.runtime.term_pty.write_bytes(seq);
                                }
                            } else {
                                self.runtime.term_pty.scroll_lines((-delta * 3) as isize);
                            }
                            self.refresh_term_snapshot();
                            self.domain.drawer.dirty = true;
                        } else {
                            self.dispatch(AppCommand::ScrollWheel { delta });
                        }
                    }
                }
                PointerEventKind::Press { button: 272, time, .. } => {
                    let (px, py) = (event.position.0 as f32, event.position.1 as f32);
                    match self.runtime.inspector.press(
                        &mut self.domain,
                        self.runtime.wl.alt_only(),
                        [px, py],
                    ) {
                        Press::Pass => {}
                        Press::Consume => continue,
                        Press::Copy(reference) => {
                            let lang = self.domain.theme.ui_config.language;
                            let tx = self.runtime.ipc_tx.clone();
                            copy_to_clipboard_with_status(reference, move |ok| {
                                let message = if ok {
                                    lang.pick("요소 이름 복사됨", "Element name copied")
                                } else {
                                    lang.pick("요소 이름 복사 실패", "Could not copy element name")
                                };
                                let _ = tx.send(crate::ipc::IpcCommand::Toast(message.to_owned()));
                            });
                            continue;
                        }
                    }
                    let has_hitbox = self.domain.drawer.hitboxes.iter().rev()
                        .find(|hb| hb.contains(px, py))
                        .map(|hb| hb.action)
                        .filter(|a| !matches!(a, ClickAction::Memo(MemoAction::Link(_)))
                            || !self.domain.editing_memo() || self.runtime.wl.ctrl_down);
                    if self.domain.drawer.active_tab == TabId::Memo && self.domain.memo.menu.is_some()
                        && !matches!(has_hitbox, Some(ClickAction::Memo(
                            MemoAction::Menu | MemoAction::SetMode(_) | MemoAction::Pick(_) | MemoAction::Choose(_) | MemoAction::Reformat
                            | MemoAction::Markers | MemoAction::Toolbar | MemoAction::SwitchMode)))
                    {
                        self.dispatch(AppCommand::Click(ClickAction::Memo(MemoAction::Menu)));
                        continue;
                    }
                    // Quick actions need no keyboard grant from the active client.
                    if self.domain.drawer.surface_mode == SurfaceMode::Drawer
                        && !self.domain.drawer.drawer_focused
                        && !self.domain.drawer.compact
                        && !matches!(has_hitbox, Some(
                            ClickAction::SidebarPage(_) | ClickAction::Calendar(_)
                            | ClickAction::ToggleLightDark | ClickAction::SidebarNotification(_)
                            | ClickAction::ControlNotification(_)
                        ))
                    {
                        self.set_drawer_focus(true);
                    }
                    let s = self.domain.drawer.scale.max(1) as f32;
                    if self.domain.press_scrollbar(px, py) {
                        self.update_cursor_shape(Shape::Pointer, false);
                        continue;
                    }
                    if self.domain.drawer.menu_open {
                        match has_hitbox {
                            Some(ClickAction::ModalCard) => {}
                            Some(action) => self.dispatch(AppCommand::Click(action)),
                            None => self.dispatch(AppCommand::DismissOverlays),
                        }
                        continue;
                    }
                    if has_hitbox.is_none()
                        && (self.domain.drawer.info_modal_open
                            || self.domain.ai.selector.is_some()
                            || (self.domain.drawer.active_tab == TabId::Ai && self.domain.ai.is_cmd_palette_visible())
                            || self.domain.ai.effort_menu_open)
                    {
                        self.dispatch(AppCommand::DismissOverlays);
                        continue;
                    }
                    if self.domain.drawer.in_sidebar(px) && !self.domain.drawer.info_modal_open {
                        match has_hitbox {
                            Some(ClickAction::MapFocus(id)) => {
                                self.domain.comp.drag = Some((id,px,py));
                                self.domain.drawer.dirty = true;
                            }
                            Some(action) => self.dispatch(AppCommand::Click(action)),
                            None => {}
                        }
                        continue;
                    }
                    if has_hitbox.is_none() && self.point_git_text(px, py, true) {
                        self.update_cursor_shape(Shape::Text, false);
                        continue;
                    }
                    if has_hitbox.is_none()
                        && self.domain.files_active()
                        && self.domain.files.editing.is_none()
                        && self.domain.files.preview.start_drag(px, py)
                    {
                        self.update_cursor_shape(Shape::Grabbing, false);
                        continue;
                    }
                    if has_hitbox.is_none()
                        && !self.domain.drawer.info_modal_open
                        && self.is_term_cli_active()
                        && self.domain.kbd.term_viewport.contains_px(px * s, py * s)
                        && let Some(cell) =
                            self.domain.kbd.term_viewport.cell_from_px(px * s, py * s)
                    {
                        // A TUI with motion tracking owns the entire gesture, including
                        // double clicks. Only it knows the bounds of its text panes.
                        if self.domain.kbd.term_snapshot.mouse_drag && !self.runtime.wl.shift_down {
                            self.domain.kbd.clear_term_selection();
                            self.domain.kbd.term_app_drag = Some(cell);
                            self.runtime.term_pty.send_mouse_sgr(0, cell.1, cell.0, true);
                        } else if self.domain.kbd.begin_term_press(cell, time)
                            && let Some(bounds) = self.domain.kbd.term_snapshot.word_bounds(cell)
                        {
                            self.domain.kbd.select_term_word(bounds);
                        } else if self.domain.kbd.term_snapshot.mouse_reporting
                            && !self.runtime.wl.shift_down
                        {
                            // Delay the app click until release. If the pointer moves,
                            // treat the gesture as terminal text selection instead.
                            self.domain.kbd.term_mouse_pending = Some((cell, (px, py)));
                        } else if self.domain.kbd.term_snapshot.selectable(cell) {
                            self.domain.kbd.term_sel = Some((cell, cell));
                            self.domain.kbd.term_selecting = true;
                        }
                        self.domain.drawer.dirty = true;
                        continue;
                    }
                    if has_hitbox.is_none()
                        && !self.domain.drawer.info_modal_open
                        && let Some((bx, by, bw, bh, bfs)) = self.domain.drawer.active_input_box
                        && px * s >= bx - 6.0 * s
                        && px * s <= bx + bw + 6.0 * s
                        && py * s >= by - 6.0 * s
                        && py * s <= by + bh + 6.0 * s
                    {
                        if self.domain.drawer.active_tab == TabId::Memo
                            && self.domain.memo.view == MemoView::Editor
                        {
                            if self.domain.editing_memo() {
                                let memo = &mut self.domain.memo;
                                let mut at = memo.layout.hit(px * s - bx, py * s - by + memo.input_scroll);
                                let cursor = memo.editor.cursor;
                                let pre = self.runtime.wl.ime_preedit.len();
                                self.commit_ime_preedit();
                                let memo = &mut self.domain.memo;
                                if at > cursor {
                                    at = at.saturating_add(pre);
                                }
                                let at = rice_input::clamp_cursor(&memo.editor.text, at);
                                if !self.runtime.wl.shift_down {
                                    memo.editor.sel_anchor = Some(at);
                                } else {
                                    memo.editor.sel_anchor.get_or_insert(cursor);
                                }
                                memo.editor.cursor = at;
                                self.domain.drawer.clear_output_selection();
                                self.domain.drawer.mouse_selecting = true;
                                self.domain.drawer.reset_cursor_blink();
                                self.domain.drawer.dirty = true;
                            }
                            continue;
                        }
                        self.commit_ime_preedit();
                        let buf_copy = self
                            .active_input_with_cursor()
                            .map(|(b, _)| b.to_string())
                            .unwrap_or_default();
                        let in_scroll = self.domain.input_scroll();
                        let byte_pos = self
                            .runtime
                            .renderer
                            .as_mut()
                            .map(|r| {
                                r.hit_test_cursor(
                                    &buf_copy,
                                    bw,
                                    100_000.0,
                                    bfs,
                                    px * s - bx,
                                    py * s - by + in_scroll,
                                )
                            })
                            .unwrap_or(0);
                        if let Some((_, cursor)) = self.active_input_with_cursor_mut() {
                            *cursor = byte_pos;
                        }
                        self.set_selection_anchor(Some(byte_pos));
                        self.domain.drawer.clear_output_selection();
                        self.domain.drawer.mouse_selecting = true;
                        self.disarm_submit();
                        self.domain.drawer.reset_cursor_blink();
                        self.domain.drawer.dirty = true;
                        continue;
                    }
                    if has_hitbox.is_none()
                        && !self.domain.drawer.info_modal_open
                        && let Some(obox) = self
                            .domain
                            .drawer
                            .output_text_boxes
                            .iter()
                            .find(|b| {
                                let vis_top = b.top.max(b.clip_top);
                                let vis_bot = b.bottom.min(b.clip_bottom);
                                px * s >= b.left - 4.0 * s
                                    && px * s <= b.left + b.width + 4.0 * s
                                    && py * s >= vis_top
                                    && py * s <= vis_bot
                            })
                            .cloned()
                    {
                        let byte_pos = self
                            .runtime
                            .renderer
                            .as_mut()
                            .map(|r| {
                                r.hit_test_cursor(
                                    &obox.text,
                                    obox.width,
                                    100_000.0,
                                    obox.font_size,
                                    px * s - obox.left,
                                    py * s - obox.top,
                                )
                            })
                            .unwrap_or(0);
                        self.clear_selection();
                        self.domain.drawer.mouse_selecting = false;
                        self.domain.drawer.output_sel =
                            Some(crate::state::drawer::OutputSelection {
                                anchor_box: obox.card_idx,
                                anchor_byte: byte_pos,
                                focus_box: obox.card_idx,
                                focus_byte: byte_pos,
                            });
                        self.domain.drawer.output_selecting = true;
                        self.domain.drawer.dirty = true;
                        continue;
                    }
                    if self.domain.drawer.output_sel.is_some() {
                        self.domain.drawer.clear_output_selection();
                        self.domain.drawer.dirty = true;
                    }
                    if let Some(action) = has_hitbox {
                        let action = match action {
                            ClickAction::Files(
                                action @ (FileAction::Select(_) | FileAction::SelectPreview(..)),
                            ) => ClickAction::Files(self.domain.files.click(action, time)),
                            other => other,
                        };
                        self.dispatch(AppCommand::Click(action));
                    }
                }
                PointerEventKind::Press { button: 273, .. } => {
                    if std::mem::take(&mut self.domain.drawer.inspect_once) {
                        self.domain.drawer.dirty = true;
                        continue;
                    }
                    let (px, py) = (event.position.0 as f32, event.position.1 as f32);
                    if self.domain.drawer.in_sidebar(px) {
                        self.dispatch(AppCommand::SidebarMenuAt([px, py]));
                        continue;
                    }
                    if self.domain.drawer.menu_open {
                        self.dispatch(AppCommand::DismissOverlays);
                        continue;
                    }
                    // Windows PowerShell / Terminal style right-click: copy if selected, else paste
                    if self.is_term_cli_active() {
                        let s = self.domain.drawer.scale.max(1) as f32;
                        if self.domain.kbd.term_viewport.contains_px(px * s, py * s) {
                            if !self.domain.drawer.drawer_focused {
                                self.set_drawer_focus(true);
                            }
                            if let Some((a, b)) = self.domain.kbd.normalized_term_sel() {
                                let text = self.domain.kbd.term_snapshot.extract_selection(a, b);
                                if !text.is_empty() {
                                    self.copy_with_feedback(text, "✓".into());
                                    self.domain.kbd.clear_term_selection();
                                    self.domain.drawer.dirty = true;
                                }
                            } else {
                                self.request_clipboard(
                                    false,
                                    crate::app::ClipboardRequestKind::PasteIntoActiveInput,
                                );
                            }
                        }
                    }
                }
                PointerEventKind::Release { button: 272, .. } => {
                    if self.runtime.inspector.release() {
                        continue;
                    }
                    if self.domain.drawer.scroll_drag.take().is_some()
                        || self.domain.files.preview.end_drag()
                        || self.end_git_selection()
                    {
                        let (px, py) = (event.position.0 as f32, event.position.1 as f32);
                        let s = self.domain.drawer.scale.max(1) as f32;
                        if let Some(ref mut renderer) = self.runtime.renderer {
                            renderer.pointer_pos = [px * s, py * s];
                        }
                        self.update_drawer_hover(px, py, false);
                        self.domain.drawer.dirty = true;
                        continue;
                    }
                    if let Some((id,sx,sy)) = self.domain.comp.drag.take() {
                        let (x,y) = (event.position.0 as f32,event.position.1 as f32);
                        self.domain.drawer.dirty = true;
                        let action = self.domain.drawer.hitboxes.iter().rev()
                            .find(|hb| hb.contains(x,y)).map(|hb|hb.action);
                        if (x-sx).hypot(y-sy) < 4.0 {
                            if action == Some(ClickAction::MapFocus(id)) {
                                self.dispatch(AppCommand::Click(ClickAction::MapFocus(id)));
                            }
                        } else {
                            let target = match action {
                                Some(ClickAction::Workspace(workspace)) => Some((workspace,"end".to_string())),
                                Some(ClickAction::MapFocus(other)) if other != id => self.domain.comp.windows.iter()
                                    .find(|win|win.id==other).map(|win|(win.workspace,other.to_string())),
                                _ => None,
                            };
                            if let Some((workspace,anchor)) = target {
                                self.domain.comp.move_failed = crate::comp_ipc::send_comp_ipc(
                                    &format!("map-drop {id} {workspace} {anchor}")).as_deref()!=Some("ok");
                            }
                        }
                        continue;
                    }
                    if let Some(last) = self.domain.kbd.term_app_drag.take()
                        && self.is_term_cli_active()
                    {
                        let s = self.domain.drawer.scale.max(1) as f32;
                        let (x, y) = event.position;
                        let cell = self.domain.kbd.term_viewport
                            .cell_from_px(x as f32 * s, y as f32 * s)
                            .unwrap_or(last);
                        self.runtime.term_pty.send_mouse_sgr(0, cell.1, cell.0, false);
                        self.refresh_term_snapshot();
                        self.domain.drawer.dirty = true;
                    }
                    if self.is_term_cli_active()
                        && let Some((cell, _)) = self.domain.kbd.term_mouse_pending.take()
                    {
                        self.runtime
                            .term_pty
                            .send_mouse_sgr(0, cell.1, cell.0, true);
                        self.runtime
                            .term_pty
                            .send_mouse_sgr(0, cell.1, cell.0, false);
                        self.refresh_term_snapshot();
                        self.domain.drawer.dirty = true;
                    }
                    if self.domain.kbd.term_selecting {
                        self.domain.kbd.term_selecting = false;
                        if self.domain.kbd.normalized_term_sel().is_none() {
                            self.domain.kbd.term_sel = None;
                        }
                        self.domain.drawer.dirty = true;
                    }
                    if self.domain.drawer.mouse_selecting {
                        self.domain.drawer.mouse_selecting = false;
                        self.domain.drawer.dirty |= self.domain.editing_memo();
                        if self.selection_range().is_none() {
                            self.clear_selection();
                        }
                    }
                    if self.domain.drawer.output_selecting {
                        self.domain.drawer.output_selecting = false;
                        if self
                            .domain
                            .drawer
                            .output_sel
                            .is_some_and(|sel| sel.is_empty())
                        {
                            self.domain.drawer.output_sel = None;
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

impl ProvidesRegistryState for AppState {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.runtime.wl.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_dispatch2!(AppState);
delegate_registry!(AppState);
