use smithay_client_toolkit::{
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

use crate::app::{AppCommand, ClipboardRequestKind, PopupOption};
use crate::renderer::GlassRenderer;
use crate::services::process::copy_to_clipboard;
use crate::state::TabId;
use crate::state::translate_state::TranslateMode;
use crate::ui::ClickAction;
use crate::{AppState, CHEATSHEET_HEIGHT, CHEATSHEET_WIDTH, DRAWER_WIDTH, SurfaceMode};

pub(crate) struct WaylandHandles {
    pub(crate) registry_state: RegistryState,
    pub(crate) seat_state: SeatState,
    pub(crate) output_state: OutputState,
    pub(crate) compositor_state: CompositorState,
    pub(crate) layer_shell: LayerShell,

    pub(crate) conn: Connection,
    pub(crate) qh: QueueHandle<AppState>,
    pub(crate) layer_surface: Option<LayerSurface>,
    pub(crate) pointer: Option<wl_pointer::WlPointer>,
    pub(crate) cursor_shape_manager: Option<CursorShapeManager>,
    pub(crate) cursor_shape_device: Option<WpCursorShapeDeviceV1>,
    pub(crate) pointer_enter_serial: u32,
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

fn evdev_to_ascii(keycode: u32, shift: bool) -> Option<char> {
    let ch = match keycode {
        2 => {
            if shift {
                '!'
            } else {
                '1'
            }
        }
        3 => {
            if shift {
                '@'
            } else {
                '2'
            }
        }
        4 => {
            if shift {
                '#'
            } else {
                '3'
            }
        }
        5 => {
            if shift {
                '$'
            } else {
                '4'
            }
        }
        6 => {
            if shift {
                '%'
            } else {
                '5'
            }
        }
        7 => {
            if shift {
                '^'
            } else {
                '6'
            }
        }
        8 => {
            if shift {
                '&'
            } else {
                '7'
            }
        }
        9 => {
            if shift {
                '*'
            } else {
                '8'
            }
        }
        10 => {
            if shift {
                '('
            } else {
                '9'
            }
        }
        11 => {
            if shift {
                ')'
            } else {
                '0'
            }
        }
        12 => {
            if shift {
                '_'
            } else {
                '-'
            }
        }
        13 => {
            if shift {
                '+'
            } else {
                '='
            }
        }
        16 => 'q',
        17 => 'w',
        18 => 'e',
        19 => 'r',
        20 => 't',
        21 => 'y',
        22 => 'u',
        23 => 'i',
        24 => 'o',
        25 => 'p',
        26 => {
            if shift {
                '{'
            } else {
                '['
            }
        }
        27 => {
            if shift {
                '}'
            } else {
                ']'
            }
        }
        30 => 'a',
        31 => 's',
        32 => 'd',
        33 => 'f',
        34 => 'g',
        35 => 'h',
        36 => 'j',
        37 => 'k',
        38 => 'l',
        39 => {
            if shift {
                ':'
            } else {
                ';'
            }
        }
        40 => {
            if shift {
                '"'
            } else {
                '\''
            }
        }
        41 => {
            if shift {
                '~'
            } else {
                '`'
            }
        }
        43 => {
            if shift {
                '|'
            } else {
                '\\'
            }
        }
        44 => 'z',
        45 => 'x',
        46 => 'c',
        47 => 'v',
        48 => 'b',
        49 => 'n',
        50 => 'm',
        51 => {
            if shift {
                '<'
            } else {
                ','
            }
        }
        52 => {
            if shift {
                '>'
            } else {
                '.'
            }
        }
        53 => {
            if shift {
                '?'
            } else {
                '/'
            }
        }
        57 => ' ',
        _ => return None,
    };
    Some(if shift && ch.is_ascii_alphabetic() {
        ch.to_ascii_uppercase()
    } else {
        ch
    })
}

impl AppState {
    fn copy_popup_and_close(&mut self) {
        let out = self.runtime.tr_popup.result.trim().to_string();
        if !out.is_empty() {
            copy_to_clipboard(&out);
            self.runtime.osd.trigger_toast(
                "✓",
                &self.runtime.wl.compositor_state,
                &self.runtime.wl.layer_shell,
                &self.runtime.wl.qh,
                &self.runtime.wl.conn,
            );
        }
        self.runtime.tr_popup.request_close();
    }
}

impl CompositorHandler for AppState {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        self.domain.drawer.scale = new_factor.max(1);
        if let Some(ref mut r) = self.runtime.renderer {
            r.resize(
                self.domain.drawer.width * self.domain.drawer.scale as u32,
                self.domain.drawer.height * self.domain.drawer.scale as u32,
            );
        }
        self.runtime.osd.resize_scale(self.domain.drawer.scale);
        self.runtime.tr_popup.resize_scale(self.domain.drawer.scale);
        self.runtime.locus_surface.resize_scale(self.domain.drawer.scale);
        self.domain.drawer.dirty = true;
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

impl OutputHandler for AppState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.runtime.wl.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for AppState {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if self.runtime.osd.matches_surface(layer.wl_surface()) {
            self.runtime.osd.request_close();
            return;
        }
        if self.runtime.tr_popup.matches_surface(layer.wl_surface()) {
            self.runtime.tr_popup.request_close();
            return;
        }
        if self.runtime.locus_surface.matches_surface(layer.wl_surface()) {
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
        if self.runtime.osd.matches_surface(layer.wl_surface()) {
            self.runtime.osd.configure(
                &self.runtime.wl.conn,
                layer,
                configure,
                self.domain.drawer.scale,
                &self.domain.theme.theme,
            );
            return;
        }
        if self.runtime.tr_popup.matches_surface(layer.wl_surface()) {
            self.runtime.tr_popup.handle_configure(
                layer,
                configure,
                &self.runtime.wl.conn,
                self.domain.drawer.scale,
                &self.domain.theme.theme,
            );
            return;
        }
        if self.runtime.locus_surface.matches_surface(layer.wl_surface()) {
            self.handle_locus_configure(layer, configure);
            return;
        }
        if self.domain.drawer.surface_mode == SurfaceMode::None {
            return;
        }
        let default_w = match self.domain.drawer.surface_mode {
            SurfaceMode::Cheatsheet => CHEATSHEET_WIDTH,
            SurfaceMode::ControlCenter => crate::state::control_state::CONTROL_WIDTH,
            _ => DRAWER_WIDTH,
        };
        let default_h = match self.domain.drawer.surface_mode {
            SurfaceMode::Cheatsheet => CHEATSHEET_HEIGHT,
            SurfaceMode::ControlCenter => crate::state::control_state::CONTROL_HEIGHT,
            _ => 1080,
        };
        let w = if configure.new_size.0 == 0 {
            default_w
        } else {
            configure.new_size.0
        };
        let h = if configure.new_size.1 == 0 {
            default_h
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
        self.update_layout_and_draw();
    }
}

impl SeatHandler for AppState {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.runtime.wl.seat_state
    }

    fn new_seat(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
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
        if capability == Capability::Pointer && self.runtime.wl.pointer.is_none() {
            if let Ok(pointer) = self.runtime.wl.seat_state.get_pointer(qh, &seat) {
                if let Some(ref mgr) = self.runtime.wl.cursor_shape_manager {
                    self.runtime.wl.cursor_shape_device = Some(mgr.get_shape_device(&pointer, qh));
                }
                self.runtime.wl.pointer = Some(pointer);
            }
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
            pointer.release();
        }
        if capability == Capability::Keyboard
            && let Some(kb) = self.runtime.wl.keyboard.take()
        {
            kb.release();
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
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
                if let Some(committed) = state.runtime.wl.ime_pending_commit.take()
                    && !committed.is_empty()
                {
                    if state.runtime.tr_popup.is_open() && state.runtime.tr_popup.context_editing {
                        state.runtime.tr_popup.context_input.push_str(&committed);
                        state.runtime.tr_popup.dirty = true;
                    } else if state.domain.locus.is_open {
                        state.insert_at_cursor(&committed);
                        state.sync_locus_query();
                        state.runtime.locus_surface.reset_cursor_blink();
                        state.runtime.locus_surface.dirty = true;
                    } else if state.domain.drawer.active_tab == TabId::System
                        && state.domain.kbd.system_tab == crate::state::kbd_state::SystemSubTab::Appearance
                        && state.domain.kbd.color_edit_field.is_some()
                    {
                        state.domain.kbd.color_edit_buf.push_str(&committed);
                        state.domain.drawer.dirty = true;
                    } else if (state.domain.drawer.settings_modal_open
                        || (state.domain.drawer.active_tab == TabId::System
                            && state.domain.kbd.system_tab
                                == crate::state::kbd_state::SystemSubTab::Appearance))
                        && state.domain.drawer.settings_word_focused
                    {
                        state.domain.drawer.settings_word_input.push_str(&committed);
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
                        if state.domain.drawer.active_tab == TabId::Apps {
                            state.domain.apps.reset_selection();
                        }
                        state.domain.drawer.dirty = true;
                    }
                }
                if let Some(pre) = state.runtime.wl.ime_pending_preedit.take() {
                    if state.runtime.tr_popup.is_open() && state.runtime.tr_popup.context_editing {
                        if state.runtime.wl.ime_preedit != pre {
                            state.runtime.wl.ime_preedit = pre;
                            state.runtime.tr_popup.dirty = true;
                        }
                    } else if state.domain.locus.is_open {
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
                    if state.runtime.tr_popup.is_open() && state.runtime.tr_popup.context_editing {
                        state.runtime.tr_popup.dirty = true;
                    } else if state.domain.locus.is_open {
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
                if state.runtime.tr_popup.matches_surface(&surface) {
                    if state.runtime.tr_popup.is_wiki()
                        && let Some(ref ti) = state.runtime.wl.text_input
                    {
                        ti.enable();
                        ti.set_content_type(ContentHint::None, ContentPurpose::Normal);
                        ti.commit();
                    }
                    return;
                }
                if state.domain.drawer.surface_mode == SurfaceMode::Drawer {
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
                if state.runtime.tr_popup.matches_surface(&surface) {
                    state.runtime.tr_popup.request_close();
                    return;
                }
                if state.domain.drawer.surface_mode == SurfaceMode::Drawer {
                    state.domain.drawer.drawer_focused = false;
                    state.domain.drawer.dirty = true;
                }
                if let Some(ref ti) = state.runtime.wl.text_input {
                    ti.disable();
                    ti.commit();
                }
                state.runtime.wl.ime_preedit.clear();
            }
            wl_keyboard::Event::Modifiers { mods_depressed, .. } => {
                state.runtime.wl.shift_down = (mods_depressed & 1) != 0;
                state.runtime.wl.ctrl_down = (mods_depressed & 4) != 0;
                state.runtime.wl.alt_down = (mods_depressed & 8) != 0;
                state.runtime.wl.super_down = (mods_depressed & 64) != 0;
            }
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(wl_keyboard::KeyState::Pressed),
                ..
            } => {
                if state.runtime.tr_popup.is_open() {
                    let is_wiki = state.runtime.tr_popup.is_wiki();
                    if is_wiki && state.runtime.tr_popup.context_editing {
                        match key {
                            1 => {
                                state.runtime.tr_popup.context_editing = false;
                                state.runtime.wl.ime_preedit.clear();
                                state.runtime.tr_popup.dirty = true;
                            }
                            28 | 96 => {
                                if !state.runtime.wl.ime_preedit.is_empty() {
                                    let pre = std::mem::take(&mut state.runtime.wl.ime_preedit);
                                    state.runtime.tr_popup.context_input.push_str(&pre);
                                }
                                state.runtime.tr_popup.context_editing = false;
                                let src = state.runtime.tr_popup.source.clone();
                                if !src.is_empty() {
                                    state.run_popup_translate(src);
                                }
                            }
                            14 => {
                                if !state.runtime.wl.ime_preedit.is_empty() {
                                    state.runtime.wl.ime_preedit.clear();
                                } else {
                                    state.runtime.tr_popup.context_input.pop();
                                }
                                state.runtime.tr_popup.dirty = true;
                            }
                            _ => {
                                if !state.runtime.wl.ctrl_down
                                    && !state.runtime.wl.alt_down
                                    && !state.runtime.wl.super_down
                                    && let Some(ch) = evdev_to_ascii(key, state.runtime.wl.shift_down)
                                {
                                    state.runtime.tr_popup.context_input.push(ch);
                                    state.runtime.tr_popup.dirty = true;
                                }
                            }
                        }
                        return;
                    }

                    if key == 1 {
                        state.runtime.tr_popup.request_close();
                    } else if state.runtime.wl.ctrl_down && key == 46 {
                        let txt =
                            state.runtime.tr_popup.selected_text().unwrap_or_else(|| {
                                state.runtime.tr_popup.result.trim().to_string()
                            });
                        if !txt.is_empty() {
                            copy_to_clipboard(&txt);
                            state.runtime.osd.trigger_toast(
                                "✓",
                                &state.runtime.wl.compositor_state,
                                &state.runtime.wl.layer_shell,
                                &state.runtime.wl.qh,
                                &state.runtime.wl.conn,
                            );
                        }
                    } else if key == 28 || key == 96 || (!is_wiki && key == 46) {
                        state.copy_popup_and_close();
                    } else if is_wiki && (key == 53 || key == 37) {
                        // '/' (53) or 'K' (37): 문맥/키워드 보강 입력 모드 진입
                        state.runtime.tr_popup.context_editing = true;
                        state.runtime.tr_popup.dirty = true;
                    } else if is_wiki && key == 31 {
                        // 'S' (31): MyDic 영구 저장
                        let msg = match state.runtime.tr_popup.save_to_mydic() {
                            Ok(_) => "★ Saved to MyDic",
                            Err(_) => "✗ MyDic save failed",
                        };
                        state.runtime.osd.trigger_toast(
                            msg,
                            &state.runtime.wl.compositor_state,
                            &state.runtime.wl.layer_shell,
                            &state.runtime.wl.qh,
                            &state.runtime.wl.conn,
                        );
                    } else if is_wiki && key == 35 {
                        // 'H' (35): 선택 구절 제텔카스텐 [[링크]] 하이라이트 + MyDic 저장
                        let added = state.runtime.tr_popup.add_selection_highlight();
                        let msg = match state.runtime.tr_popup.save_to_mydic() {
                            Ok(_) if added => "★ [[Link]] Highlighted & Saved",
                            Ok(_) => "★ Saved to MyDic",
                            Err(_) => "✗ MyDic save failed",
                        };
                        state.runtime.tr_popup.fit_to_content(&state.runtime.wl.conn);
                        state.runtime.osd.trigger_toast(
                            msg,
                            &state.runtime.wl.compositor_state,
                            &state.runtime.wl.layer_shell,
                            &state.runtime.wl.qh,
                            &state.runtime.wl.conn,
                        );
                    } else {
                        // M(50): Mode, L(38): Target, T(20): Tone, A(30): Alt
                        let opt = match key {
                            50 => Some(PopupOption::Mode),
                            38 => Some(PopupOption::Target),
                            20 => Some(PopupOption::Tone),
                            30 => Some(PopupOption::Alt),
                            _ => None,
                        };
                        if let Some(opt) = opt {
                            state.dispatch(AppCommand::PopupCycleOption(opt));
                        }
                    }
                    return;
                }
                if state.domain.locus.is_open {
                    state.handle_locus_key(key, evdev_to_ascii(key, state.runtime.wl.shift_down));
                    state.runtime.locus_surface.reset_cursor_blink();
                    return;
                }
                if state.domain.drawer.surface_mode == SurfaceMode::None {
                    return;
                }
                if state.domain.drawer.surface_mode == SurfaceMode::ControlCenter {
                    state.handle_control_key(key);
                    return;
                }
                if state.domain.drawer.surface_mode == SurfaceMode::Cheatsheet {
                    match key {
                        1 => state.close_drawer(),
                        103 => {
                            if state.domain.kbd.cheatsheet_scroll > 0 {
                                state.domain.kbd.cheatsheet_scroll -= 1;
                                state.domain.drawer.dirty = true;
                            }
                        }
                        108 => {
                            if state.domain.kbd.cheatsheet_scroll + 1
                                < state.domain.kbd.cheatsheet_sections.len()
                            {
                                state.domain.kbd.cheatsheet_scroll += 1;
                                state.domain.drawer.dirty = true;
                            }
                        }
                        _ => {}
                    }
                    return;
                }

                if state.domain.drawer.active_tab == TabId::System
                    && state.domain.kbd.system_tab
                        == crate::state::kbd_state::SystemSubTab::Appearance
                    && !state.domain.drawer.info_modal_open
                    && !state.domain.drawer.settings_modal_open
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
                                    && let Some(ch) = evdev_to_ascii(key, state.runtime.wl.shift_down)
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
                                    && let Some(ch) = evdev_to_ascii(key, state.runtime.wl.shift_down)
                                {
                                    state.domain.drawer.settings_word_input.push(ch);
                                    state.domain.drawer.dirty = true;
                                }
                            }
                        }
                        return;
                    }
                }

                if state.domain.drawer.info_modal_open || state.domain.drawer.settings_modal_open {
                    if state.domain.drawer.settings_modal_open
                        && state.domain.drawer.settings_word_focused
                    {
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
                                    && let Some(ch) = evdev_to_ascii(key, state.runtime.wl.shift_down)
                                {
                                    state.domain.drawer.settings_word_input.push(ch);
                                    state.domain.drawer.dirty = true;
                                }
                            }
                        }
                        return;
                    }
                    if key == 1 {
                        state.domain.drawer.info_modal_open = false;
                        state.domain.drawer.settings_modal_open = false;
                        state.domain.drawer.settings_word_focused = false;
                        state.domain.drawer.settings_word_editing = None;
                        state.domain.drawer.dirty = true;
                    }
                    return;
                }
                if state.domain.drawer.menu_open && key == 1 {
                    state.domain.drawer.menu_open = false;
                    state.domain.drawer.dirty = true;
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
                            1 => {
                                state.dispatch(AppCommand::Click(ClickAction::TermToggleSearch));
                            }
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
                                    && let Some(ch) = evdev_to_ascii(key, state.runtime.wl.shift_down)
                                {
                                    state.domain.kbd.term_search_query.push(ch);
                                    state.refresh_term_snapshot();
                                    state.domain.drawer.dirty = true;
                                }
                            }
                        }
                        return;
                    }
                    // Ctrl+Shift+C: copy selected terminal text to clipboard
                    if state.runtime.wl.ctrl_down && state.runtime.wl.shift_down && key == 46 {
                        if let Some((a, b)) = state.domain.kbd.normalized_term_sel() {
                            let text = state.runtime.term_pty.extract_selection(a, b);
                            if !text.is_empty() {
                                copy_to_clipboard(&text);
                                state.domain.kbd.clear_term_selection();
                                state.dispatch(AppCommand::Toast("복사됨".to_string()));
                                state.domain.drawer.dirty = true;
                            }
                        }
                        return;
                    }
                    // Ctrl+Shift+V: paste clipboard into PTY (Bracketed Paste aware)
                    if state.runtime.wl.ctrl_down && state.runtime.wl.shift_down && key == 47 {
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

                if !matches!(key, 28 | 96 | 29 | 42 | 54 | 56 | 97 | 100 | 125 | 126) {
                    state.disarm_submit();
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
                // Ctrl+G (Apps 탭): Grid / List 뷰 모드 토글
                if state.runtime.wl.ctrl_down
                    && !state.runtime.wl.shift_down
                    && key == 34
                    && state.domain.drawer.active_tab == TabId::Apps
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
                    if !state.domain.translate.result.trim().is_empty() {
                        copy_to_clipboard(state.domain.translate.result.trim());
                        state.domain.drawer.set_copied_feedback(None);
                    }
                    return;
                }
                // Ctrl+F: Term 탭 단축키 검색창으로 이동
                if state.runtime.wl.ctrl_down
                    && key == 33
                    && state.domain.drawer.active_tab == TabId::Term
                {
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
                        if state.domain.drawer.active_tab == TabId::Apps {
                            state.domain.apps.reset_selection();
                        }
                        state.domain.drawer.dirty = true;
                    }
                    return;
                }
                if state.runtime.wl.ctrl_down && key == 47 {
                    state.commit_ime_preedit();
                    state.request_clipboard(false, ClipboardRequestKind::PasteIntoActiveInput);
                    return;
                }

                match key {
                    1 if state.runtime.wl.shift_down => state.set_drawer_focus(false),
                    1 if state.domain.drawer.active_tab == TabId::Term
                        && !state.domain.kbd.input.text.is_empty() =>
                    {
                        state.domain.kbd.input.text.clear();
                        state.domain.kbd.input.cursor = 0;
                        state.domain.kbd.term_scroll = 0.0;
                        state.clear_selection();
                        state.domain.drawer.dirty = true;
                    }
                    1 => {
                        if state.domain.drawer.active_tab == TabId::Ai
                            && (state.domain.ai.model_menu_open || state.domain.ai.effort_menu_open)
                        {
                            state.domain.ai.model_menu_open = false;
                            state.domain.ai.effort_menu_open = false;
                            state.domain.drawer.dirty = true;
                        } else if state.domain.drawer.active_tab == TabId::Ai
                            && state.domain.ai.is_cmd_palette_visible()
                        {
                            state.domain.ai.cmd_palette_open = false;
                            if state.domain.ai.input.text.starts_with('/') {
                                state.domain.ai.input.text.clear();
                                state.domain.ai.input.cursor = 0;
                                state.domain.ai.input.sel_anchor = None;
                            }
                            state.domain.drawer.dirty = true;
                        } else {
                            state.set_drawer_focus(false);
                        }
                    }
                    15 => {
                        if state.domain.drawer.active_tab == TabId::Ai
                            && state.domain.ai.is_cmd_palette_visible()
                        {
                            let filtered = state.domain.ai.filtered_slash_commands();
                            if !filtered.is_empty() {
                                let pick = filtered[state.domain.ai.cmd_palette_selected.min(filtered.len() - 1)];
                                state.dispatch(AppCommand::Click(ClickAction::AiQuickPrompt(pick)));
                            }
                        }
                    }
                    103 => match state.domain.drawer.active_tab {
                        TabId::Apps => {
                            let step = if state.domain.apps.view_mode == crate::state::apps_state::AppsViewMode::Grid {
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
                            let len = state.domain.ai.filtered_slash_commands().len();
                            if len > 0 {
                                state.domain.ai.cmd_palette_selected = if state.domain.ai.cmd_palette_selected == 0 {
                                    len - 1
                                } else {
                                    state.domain.ai.cmd_palette_selected - 1
                                };
                                state.domain.drawer.dirty = true;
                            }
                        }
                        TabId::Ai | TabId::Translate => {
                            state.move_cursor_vertical(-1, state.runtime.wl.shift_down);
                            state.domain.drawer.dirty = true;
                        }
                    },
                    108 => match state.domain.drawer.active_tab {
                        TabId::Apps => {
                            let step = if state.domain.apps.view_mode == crate::state::apps_state::AppsViewMode::Grid {
                                state.domain.apps.last_grid_cols.max(1)
                            } else {
                                1
                            };
                            state.domain.apps.follow_selected = true;
                            state.domain.apps.selected = state.domain.apps.selected.saturating_add(step);
                            state.domain.drawer.dirty = true;
                        }
                        TabId::Term | TabId::System => {
                            let step = 48.0 * (state.domain.drawer.scale.max(1) as f32);
                            state.domain.kbd.term_scroll = (state.domain.kbd.term_scroll + step)
                                .min(state.domain.kbd.term_max_scroll);
                            state.domain.drawer.dirty = true;
                        }
                        TabId::Ai if state.domain.ai.is_cmd_palette_visible() => {
                            let len = state.domain.ai.filtered_slash_commands().len();
                            if len > 0 {
                                state.domain.ai.cmd_palette_selected =
                                    (state.domain.ai.cmd_palette_selected + 1) % len;
                                state.domain.drawer.dirty = true;
                            }
                        }
                        TabId::Ai | TabId::Translate => {
                            state.move_cursor_vertical(1, state.runtime.wl.shift_down);
                            state.domain.drawer.dirty = true;
                        }
                    },
                    105 => {
                        if state.domain.drawer.active_tab == TabId::Apps
                            && state.domain.apps.view_mode == crate::state::apps_state::AppsViewMode::Grid
                            && state.domain.apps.input.text.is_empty()
                        {
                            state.domain.apps.follow_selected = true;
                            state.domain.apps.selected = state.domain.apps.selected.saturating_sub(1);
                        } else if state.runtime.wl.ctrl_down {
                            state.move_cursor_word_left(state.runtime.wl.shift_down);
                        } else {
                            state.move_cursor_left(state.runtime.wl.shift_down);
                        }
                        state.domain.drawer.dirty = true;
                    }
                    106 => {
                        if state.domain.drawer.active_tab == TabId::Apps
                            && state.domain.apps.view_mode == crate::state::apps_state::AppsViewMode::Grid
                            && state.domain.apps.input.text.is_empty()
                        {
                            state.domain.apps.follow_selected = true;
                            state.domain.apps.selected = state.domain.apps.selected.saturating_add(1);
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
                            if state.domain.drawer.active_tab == TabId::Apps {
                                state.domain.apps.reset_selection();
                            }
                            state.domain.drawer.dirty = true;
                        }
                    }
                    28 | 96 => match state.domain.drawer.active_tab {
                        TabId::Ai if state.domain.ai.is_cmd_palette_visible() && !state.runtime.wl.ctrl_down => {
                            let filtered = state.domain.ai.filtered_slash_commands();
                            if !filtered.is_empty() {
                                let pick = filtered[state.domain.ai.cmd_palette_selected.min(filtered.len() - 1)];
                                state.dispatch(AppCommand::Click(ClickAction::AiQuickPrompt(pick)));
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
                        TabId::Apps => {
                            state.disarm_submit();
                            state.launch_selected_app();
                        }
                        TabId::Term | TabId::System => {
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
                            if state.domain.drawer.active_tab == TabId::Apps {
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
                            && let Some(ch) = evdev_to_ascii(key, state.runtime.wl.shift_down)
                        {
                            let mut tmp = [0u8; 4];
                            let s_ch = ch.encode_utf8(&mut tmp);
                            state.insert_at_cursor(s_ch);
                            if state.domain.drawer.active_tab == TabId::Apps {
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
            || self.domain.drawer.menu_open
            || self.domain.drawer.info_modal_open
            || self.domain.drawer.settings_modal_open
        {
            return false;
        }
        let s = self.domain.drawer.scale.max(1) as f32;
        let x = px * s;
        let y = py * s;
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
            x >= b.left - 4.0 * s
                && x <= b.left + b.width + 4.0 * s
                && y >= vis_top
                && y <= vis_bot
        })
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
            if self.runtime.tr_popup.matches_surface(&event.surface) {
                let is_wiki = self.runtime.tr_popup.is_wiki();
                let s = self.domain.drawer.scale.max(1) as f32;
                let (px, py) = (event.position.0 as f32, event.position.1 as f32);
                match event.kind {
                    PointerEventKind::Enter { serial } => {
                        self.runtime.wl.pointer_enter_serial = serial;
                        let shape = if is_wiki { Shape::Default } else { Shape::Pointer };
                        self.update_cursor_shape(shape, true);
                    }
                    PointerEventKind::Motion { .. } => {
                        if !is_wiki {
                            self.update_cursor_shape(Shape::Pointer, false);
                        } else {
                            let [rx, ry, rw, rbot] = self.runtime.tr_popup.res_box;
                            if self.runtime.tr_popup.selecting
                                && let Some((anchor, focus)) = self.runtime.tr_popup.sel
                                && let Some(ref mut r) = self.runtime.tr_popup.renderer
                            {
                                let body = self.runtime.tr_popup.result.trim();
                                let pos = r.hit_test_cursor(
                                    body,
                                    rw,
                                    100_000.0,
                                    self.runtime.tr_popup.font_size * s,
                                    px * s - rx,
                                    py * s - ry,
                                );
                                if pos != focus {
                                    self.runtime.tr_popup.sel = Some((anchor, pos));
                                    self.runtime.tr_popup.dirty = true;
                                }
                            }
                            let over_hb = self.runtime.tr_popup.hitboxes.iter().any(
                                |&(hx, hy, hw, hh, _)| {
                                    px >= hx && px <= hx + hw && py >= hy && py <= hy + hh
                                },
                            );
                            let over_res =
                                px * s >= rx && px * s <= rx + rw && py * s >= ry && py * s <= rbot;
                            let shape = if over_hb {
                                Shape::Pointer
                            } else if over_res || self.runtime.tr_popup.selecting {
                                Shape::Text
                            } else {
                                Shape::Default
                            };
                            self.update_cursor_shape(shape, false);
                        }
                    }
                    PointerEventKind::Press { button: 0x110, .. } => {
                        if !is_wiki {
                            self.copy_popup_and_close();
                        } else {
                            let hit = self
                                .runtime
                                .tr_popup
                                .hitboxes
                                .iter()
                                .rev()
                                .find(|&&(hx, hy, hw, hh, _)| {
                                    px >= hx && px <= hx + hw && py >= hy && py <= hy + hh
                                })
                                .map(|h| h.4);
                            if let Some(act) = hit {
                                match act {
                                    crate::tr_popup::PopupHitAction::ToggleTag(idx) => {
                                        self.runtime.tr_popup.toggle_wiki_tag(idx);
                                        let src = self.runtime.tr_popup.source.clone();
                                        if !src.is_empty() {
                                            self.run_popup_translate(src);
                                        }
                                    }
                                    crate::tr_popup::PopupHitAction::FocusContextInput => {
                                        self.runtime.tr_popup.context_editing = true;
                                        self.runtime.tr_popup.sel = None;
                                        self.runtime.tr_popup.dirty = true;
                                    }
                                    crate::tr_popup::PopupHitAction::SaveMyDic => {
                                        let had_sel = self.runtime.tr_popup.selected_text().is_some();
                                        let msg = match self.runtime.tr_popup.save_to_mydic() {
                                            Ok(_) if had_sel => "★ [[Link]] Highlighted & Saved",
                                            Ok(_) => "★ Saved to MyDic",
                                            Err(_) => "✗ MyDic save failed",
                                        };
                                        self.runtime.tr_popup.fit_to_content(&self.runtime.wl.conn);
                                        self.runtime.osd.trigger_toast(
                                            msg,
                                            &self.runtime.wl.compositor_state,
                                            &self.runtime.wl.layer_shell,
                                            &self.runtime.wl.qh,
                                            &self.runtime.wl.conn,
                                        );
                                    }
                                    crate::tr_popup::PopupHitAction::OpenWikiLink(lidx) => {
                                        if let Some(target) =
                                            self.runtime.tr_popup.highlights.get(lidx).cloned()
                                            && !self.runtime.tr_popup.load_saved_note_into_popup(
                                                &target,
                                                &self.runtime.wl.conn,
                                            )
                                        {
                                            self.run_popup_translate(target);
                                        }
                                    }
                                }
                            } else {
                                let [rx, ry, rw, rbot] = self.runtime.tr_popup.res_box;
                                self.runtime.tr_popup.context_editing = false;
                                if px * s >= rx
                                    && px * s <= rx + rw
                                    && py * s >= ry
                                    && py * s <= rbot
                                    && !self.runtime.tr_popup.result.trim().is_empty()
                                {
                                    let body = self.runtime.tr_popup.result.trim();
                                    let pos = self
                                        .runtime
                                        .tr_popup
                                        .renderer
                                        .as_mut()
                                        .map(|r| {
                                            r.hit_test_cursor(
                                                body,
                                                rw,
                                                100_000.0,
                                                self.runtime.tr_popup.font_size * s,
                                                px * s - rx,
                                                py * s - ry,
                                            )
                                        })
                                        .unwrap_or(0);
                                    self.runtime.tr_popup.sel = Some((pos, pos));
                                    self.runtime.tr_popup.selecting = true;
                                    self.runtime.tr_popup.dirty = true;
                                } else {
                                    self.runtime.tr_popup.sel = None;
                                    self.runtime.tr_popup.selecting = false;
                                    self.runtime.tr_popup.dirty = true;
                                }
                            }
                        }
                    }
                    PointerEventKind::Release { button: 0x110, .. } => {
                        if self.runtime.tr_popup.selecting {
                            self.runtime.tr_popup.selecting = false;
                            if let Some((a, b)) = self.runtime.tr_popup.sel
                                && a == b
                            {
                                self.runtime.tr_popup.sel = None;
                                self.runtime.tr_popup.dirty = true;
                            }
                        }
                    }
                    _ => {}
                }
                continue;
            }
            if self.runtime.locus_surface.matches_surface(&event.surface) {
                let s = self.domain.drawer.scale.max(1) as f32;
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
                        if let Some(ref mut r) = self.runtime.locus_surface.renderer {
                            if (r.pointer_pos[0] - px).abs() > 1.5
                                || (r.pointer_pos[1] - py).abs() > 1.5
                            {
                                r.pointer_pos = [px, py];
                                self.runtime.locus_surface.dirty = true;
                            }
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
            match event.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                    let is_enter = if let PointerEventKind::Enter { serial } = event.kind {
                        self.runtime.wl.pointer_enter_serial = serial;
                        true
                    } else {
                        false
                    };
                    let (px, py) = (event.position.0 as f32, event.position.1 as f32);
                    let s = self.domain.drawer.scale.max(1) as f32;
                    let sel_buf_copy = if self.domain.drawer.mouse_selecting {
                        self.active_input_with_cursor()
                            .map(|(b, _)| b.to_string())
                    } else {
                        None
                    };
                    let mut dragged_pos = None;
                    if let Some(ref mut renderer) = self.runtime.renderer {
                        let new_pos = [px * s, py * s];
                        if (renderer.pointer_pos[0] - new_pos[0]).abs() > 1.5
                            || (renderer.pointer_pos[1] - new_pos[1]).abs() > 1.5
                        {
                            renderer.pointer_pos = new_pos;
                            self.domain.drawer.dirty = true;
                        }
                        if let (Some(buf_copy), Some((bx, by, bw, _bh, bfs))) =
                            (sel_buf_copy.as_ref(), self.domain.drawer.active_input_box)
                        {
                            let in_scroll = match self.domain.drawer.active_tab {
                                TabId::Ai => self.domain.ai.input_scroll,
                                TabId::Translate => self.domain.translate.input_scroll,
                                TabId::Apps | TabId::Term | TabId::System => 0.0,
                            };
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
                        self.domain.kbd.term_sel = Some((anchor, cell));
                        self.domain.drawer.dirty = true;
                    }
                    if self.domain.drawer.active_tab == TabId::Apps
                        && self.domain.apps.scrollbar_dragging
                    {
                        if self.domain.apps.set_scroll_from_pointer_y(py * s) {
                            self.domain.drawer.dirty = true;
                        }
                    }
                    let sb_hovered = self.domain.drawer.active_tab == TabId::Apps
                        && !self.domain.drawer.menu_open
                        && !self.domain.drawer.info_modal_open
                        && !self.domain.drawer.settings_modal_open
                        && self.domain.apps.scrollbar_rect.is_some_and(|[sx, sy, sw, sh]| {
                            let pxs = px * s;
                            let pys = py * s;
                            pxs >= sx && pxs <= sx + sw && pys >= sy && pys <= sy + sh
                        });
                    if sb_hovered != self.domain.apps.scrollbar_hovered {
                        self.domain.apps.scrollbar_hovered = sb_hovered;
                        self.domain.drawer.dirty = true;
                    }
                    let next_hover = if sb_hovered || self.domain.apps.scrollbar_dragging {
                        None
                    } else {
                        self.domain
                            .drawer
                            .hitboxes
                            .iter()
                            .rev()
                            .find(|hb| hb.contains(px, py))
                            .map(|hb| hb.action)
                    };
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
                    } else if sb_hovered
                        || self.domain.apps.scrollbar_dragging
                        || matches!(next_hover, Some(act) if act != ClickAction::ModalCard)
                    {
                        Shape::Pointer
                    } else {
                        Shape::Default
                    };
                    self.update_cursor_shape(desired_shape, is_enter);
                }
                PointerEventKind::Leave { .. } => {
                    self.runtime.wl.current_cursor_shape = Shape::Default;
                    if let Some(ref mut renderer) = self.runtime.renderer {
                        renderer.pointer_pos = [-1000.0, -1000.0];
                        self.domain.drawer.dirty = true;
                    }
                    if self.domain.apps.scrollbar_hovered {
                        self.domain.apps.scrollbar_hovered = false;
                        self.domain.drawer.dirty = true;
                    }
                    if self.domain.drawer.hovered_action.is_some() {
                        self.domain.drawer.hovered_action = None;
                        self.domain.drawer.anim_hover_t = 0.0;
                        self.domain.drawer.anim_last_tick = std::time::Instant::now();
                        self.domain.drawer.dirty = true;
                    }
                }
                PointerEventKind::Axis { vertical, .. } => {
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
                        if self.is_term_cli_active() {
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
                PointerEventKind::Press { button: 272, .. } => {
                    if self.domain.drawer.surface_mode == SurfaceMode::Drawer
                        && !self.domain.drawer.drawer_focused
                    {
                        self.set_drawer_focus(true);
                    }
                    let (px, py) = (event.position.0 as f32, event.position.1 as f32);
                    let s = self.domain.drawer.scale.max(1) as f32;
                    let has_hitbox = self
                        .domain
                        .drawer
                        .hitboxes
                        .iter()
                        .rev()
                        .find(|hb| hb.contains(px, py))
                        .map(|hb| hb.action);
                    if has_hitbox.is_none()
                        && (self.domain.drawer.menu_open
                            || self.domain.drawer.info_modal_open
                            || self.domain.drawer.settings_modal_open
                            || self.domain.ai.model_menu_open
                            || self.domain.ai.effort_menu_open)
                    {
                        self.dispatch(AppCommand::DismissOverlays);
                        continue;
                    }
                    if has_hitbox.is_none()
                        && !self.domain.drawer.menu_open
                        && !self.domain.drawer.info_modal_open
                        && !self.domain.drawer.settings_modal_open
                        && self.domain.drawer.active_tab == TabId::Apps
                        && let Some([sx, sy, sw, sh]) = self.domain.apps.scrollbar_rect
                        && px * s >= sx
                        && px * s <= sx + sw
                        && py * s >= sy
                        && py * s <= sy + sh
                    {
                        self.domain.apps.scrollbar_dragging = true;
                        self.domain.apps.set_scroll_from_pointer_y(py * s);
                        self.domain.drawer.dirty = true;
                        continue;
                    }
                    if has_hitbox.is_none()
                        && !self.domain.drawer.menu_open
                        && !self.domain.drawer.info_modal_open
                        && !self.domain.drawer.settings_modal_open
                        && self.is_term_cli_active()
                        && self.domain.kbd.term_viewport.contains_px(px * s, py * s)
                        && let Some(cell) = self.domain.kbd.term_viewport.cell_from_px(px * s, py * s)
                    {
                        if self.domain.kbd.term_snapshot.mouse_reporting && !self.runtime.wl.shift_down {
                            self.runtime.term_pty.send_mouse_sgr(0, cell.1, cell.0, true);
                            self.refresh_term_snapshot();
                        } else {
                            self.domain.kbd.term_sel = Some((cell, cell));
                            self.domain.kbd.term_selecting = true;
                        }
                        self.domain.drawer.dirty = true;
                        continue;
                    }
                    if has_hitbox.is_none()
                        && !self.domain.drawer.menu_open
                        && !self.domain.drawer.info_modal_open
                        && !self.domain.drawer.settings_modal_open
                        && let Some((bx, by, bw, bh, bfs)) = self.domain.drawer.active_input_box
                        && px * s >= bx - 6.0 * s
                        && px * s <= bx + bw + 6.0 * s
                        && py * s >= by - 6.0 * s
                        && py * s <= by + bh + 6.0 * s
                    {
                        self.commit_ime_preedit();
                        let buf_copy = self
                            .active_input_with_cursor()
                            .map(|(b, _)| b.to_string())
                            .unwrap_or_default();
                        let in_scroll = match self.domain.drawer.active_tab {
                            TabId::Ai => self.domain.ai.input_scroll,
                            TabId::Translate => self.domain.translate.input_scroll,
                            TabId::Apps | TabId::Term | TabId::System => 0.0,
                        };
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
                        && !self.domain.drawer.menu_open
                        && !self.domain.drawer.info_modal_open
                        && !self.domain.drawer.settings_modal_open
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
                        self.dispatch(AppCommand::Click(action));
                    }
                }
                PointerEventKind::Press { button: 273, .. } => {
                    // Windows PowerShell / Terminal style right-click: copy if selected, else paste
                    if self.is_term_cli_active() {
                        let (px, py) = (event.position.0 as f32, event.position.1 as f32);
                        let s = self.domain.drawer.scale.max(1) as f32;
                        if self.domain.kbd.term_viewport.contains_px(px * s, py * s) {
                            if !self.domain.drawer.drawer_focused {
                                self.set_drawer_focus(true);
                            }
                            if let Some((a, b)) = self.domain.kbd.normalized_term_sel() {
                                let text = self.runtime.term_pty.extract_selection(a, b);
                                if !text.is_empty() {
                                    copy_to_clipboard(&text);
                                    self.domain.kbd.clear_term_selection();
                                    self.dispatch(AppCommand::Toast("복사됨".to_string()));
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
                    if self.is_term_cli_active()
                        && self.domain.kbd.term_snapshot.mouse_reporting
                        && !self.domain.kbd.term_selecting
                    {
                        let (px, py) = (event.position.0 as f32, event.position.1 as f32);
                        let s = self.domain.drawer.scale.max(1) as f32;
                        if let Some((row, col)) = self.domain.kbd.term_viewport.cell_from_px(px * s, py * s) {
                            self.runtime.term_pty.send_mouse_sgr(0, col, row, false);
                            self.refresh_term_snapshot();
                            self.domain.drawer.dirty = true;
                        }
                    }
                    if self.domain.kbd.term_selecting {
                        self.domain.kbd.term_selecting = false;
                        if self.domain.kbd.normalized_term_sel().is_none() {
                            self.domain.kbd.term_sel = None;
                        }
                        self.domain.drawer.dirty = true;
                    }
                    if self.domain.apps.scrollbar_dragging {
                        self.domain.apps.scrollbar_dragging = false;
                        self.domain.drawer.dirty = true;
                    }
                    if self.domain.drawer.mouse_selecting {
                        self.domain.drawer.mouse_selecting = false;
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
