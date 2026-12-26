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
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface},
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{self, ContentHint, ContentPurpose, ZwpTextInputV3},
};

use crate::services::process::copy_to_clipboard;
use crate::{AppState, PopupOption};
pub(crate) struct WaylandHandles {
    pub(crate) registry_state: RegistryState,
    pub(crate) seat_state: SeatState,
    pub(crate) output_state: OutputState,
    pub(crate) compositor_state: CompositorState,
    pub(crate) layer_shell: LayerShell,

    pub(crate) conn: Connection,
    pub(crate) qh: QueueHandle<AppState>,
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
}

use neuzot_shell_common::keyboard::evdev_to_ascii;

impl AppState {
    fn toggle_popup_details(&mut self) {
        let popup = &mut self.runtime.tr_popup;
        if popup.run.is_none() {
            return;
        }
        popup.details = !popup.details;
        popup.context_editing = false;
        popup.sel = None;
        popup.selecting = false;
        popup.scroll = 0.0;
        popup.hitboxes.clear();
        popup.fit_to_content(&self.runtime.wl.conn);
        popup.dirty = true;
    }

    fn copy_popup_and_close(&mut self) {
        if !self.runtime.tr_popup.ready_to_copy() {
            return;
        }
        let out = self.runtime.tr_popup.result.trim().to_string();
        if !out.is_empty() {
            copy_to_clipboard(&out);
            crate::toast("✓");
        }
        self.runtime.tr_popup.request_close();
    }
}
pub(crate) fn layer_scale(layer: Option<&LayerSurface>) -> i32 {
    layer
        .and_then(|l| {
            l.wl_surface()
                .data::<smithay_client_toolkit::compositor::SurfaceData<()>>()
        })
        .map_or(1, |data| data.scale_factor().max(1))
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
        if self.runtime.tr_popup.matches_surface(surface) {
            self.runtime.tr_popup.resize_scale(scale);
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
        if self.runtime.tr_popup.matches_surface(layer.wl_surface()) {
            self.runtime.tr_popup.request_close();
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
        if self.runtime.tr_popup.matches_surface(layer.wl_surface()) {
            self.runtime.tr_popup.handle_configure(
                layer,
                configure,
                &self.runtime.wl.conn,
                layer_scale(Some(layer)),
                &self.theme,
            );
        }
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
                let wl = &mut state.runtime.wl;
                let popup = &mut state.runtime.tr_popup;
                let commit = wl.ime_pending_commit.take();
                let preedit = wl.ime_pending_preedit.take().unwrap_or_default();
                if popup.is_open() && popup.context_editing {
                    if let Some(text) = commit {
                        popup.context_input.push_str(&text);
                        popup.dirty = true;
                    }
                    if wl.ime_preedit != preedit {
                        wl.ime_preedit = preedit;
                        popup.dirty = true;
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
                if state.runtime.tr_popup.matches_surface(&surface)
                    && state.runtime.tr_popup.is_wiki()
                    && let Some(ref ti) = state.runtime.wl.text_input
                {
                    ti.enable();
                    ti.set_content_type(ContentHint::None, ContentPurpose::Normal);
                    ti.commit();
                }
            }
            wl_keyboard::Event::Leave { surface, .. } => {
                if state.runtime.tr_popup.matches_surface(&surface) {
                    state.runtime.tr_popup.request_close();
                    return;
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
            } if state.runtime.tr_popup.is_open() => {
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
                } else if state.runtime.tr_popup.pending.is_some() {
                    if !state.runtime.wl.ctrl_down
                        && !state.runtime.wl.alt_down
                        && !state.runtime.wl.super_down
                    {
                        match key {
                            2 => state.confirm_popup(false),
                            3 => state.confirm_popup(true),
                            _ => {}
                        }
                    }
                } else if key == 23 && state.runtime.tr_popup.run.is_some() {
                    state.toggle_popup_details();
                } else if state.runtime.tr_popup.details {
                    // Details have no other keyboard actions.
                } else if key == 19 && !state.runtime.tr_popup.error.is_empty() {
                    state.run_popup_translate(state.runtime.tr_popup.source.clone());
                } else if state.runtime.wl.ctrl_down && key == 46 {
                    if !state.runtime.tr_popup.ready_to_copy() {
                        return;
                    }
                    let txt = state
                        .runtime
                        .tr_popup
                        .selected_text()
                        .unwrap_or_else(|| state.runtime.tr_popup.result.trim().to_string());
                    if !txt.is_empty() {
                        copy_to_clipboard(&txt);
                        crate::toast("✓");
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
                    crate::toast(msg);
                } else if is_wiki && key == 35 {
                    // 'H' (35): 선택 구절 제텔카스텐 [[링크]] 하이라이트 + MyDic 저장
                    let added = state.runtime.tr_popup.add_selection_highlight();
                    let msg = match state.runtime.tr_popup.save_to_mydic() {
                        Ok(_) if added => "★ [[Link]] Highlighted & Saved",
                        Ok(_) => "★ Saved to MyDic",
                        Err(_) => "✗ MyDic save failed",
                    };
                    state
                        .runtime
                        .tr_popup
                        .fit_to_content(&state.runtime.wl.conn);
                    crate::toast(msg);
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
                        state.cycle_option(opt);
                    }
                }
            }
            _ => {}
        }
    }
}
impl AppState {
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
                let s = layer_scale(self.runtime.tr_popup.layer_surface.as_ref()) as f32;
                let (px, py) = (event.position.0 as f32, event.position.1 as f32);
                match event.kind {
                    PointerEventKind::Enter { serial } => {
                        self.runtime.wl.pointer_enter_serial = serial;
                        let shape = if is_wiki {
                            Shape::Default
                        } else {
                            Shape::Pointer
                        };
                        self.update_cursor_shape(shape, true);
                    }
                    PointerEventKind::Axis { vertical, .. } => {
                        let popup = &mut self.runtime.tr_popup;
                        let delta = if vertical.discrete != 0 {
                            vertical.discrete as f32 * popup.font_size * 2.5
                        } else {
                            vertical.absolute as f32
                        };
                        popup.scroll = (popup.scroll + delta).clamp(0.0, popup.max_scroll);
                        popup.dirty = true;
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
                                    py * s - ry + self.runtime.tr_popup.scroll * s,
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
                                crate::tr_popup::PopupHitAction::Confirm(save) => {
                                    self.confirm_popup(save)
                                }
                                crate::tr_popup::PopupHitAction::Cancel => {
                                    self.runtime.tr_popup.request_close()
                                }
                                crate::tr_popup::PopupHitAction::Retry => {
                                    self.run_popup_translate(self.runtime.tr_popup.source.clone());
                                }
                                crate::tr_popup::PopupHitAction::Details => {
                                    self.toggle_popup_details()
                                }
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
                                    crate::toast(msg);
                                }
                                crate::tr_popup::PopupHitAction::OpenWikiLink(lidx) => {
                                    if let Some(target) =
                                        self.runtime.tr_popup.highlights.get(lidx).cloned()
                                        && !self.runtime.tr_popup.load_saved_note_into_popup(
                                            &target,
                                            &self.runtime.wl.conn,
                                        )
                                    {
                                        self.runtime.tr_popup.browser_context = None;
                                        self.runtime.tr_popup.source_target = None;
                                        self.run_popup_translate(target);
                                    }
                                }
                            }
                        } else if !is_wiki {
                            self.copy_popup_and_close();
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
                                            py * s - ry + self.runtime.tr_popup.scroll * s,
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
                    PointerEventKind::Release { button: 0x110, .. }
                        if self.runtime.tr_popup.selecting =>
                    {
                        self.runtime.tr_popup.selecting = false;
                        if let Some((a, b)) = self.runtime.tr_popup.sel
                            && a == b
                        {
                            self.runtime.tr_popup.sel = None;
                            self.runtime.tr_popup.dirty = true;
                        }
                    }
                    _ => {}
                }
                continue;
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
