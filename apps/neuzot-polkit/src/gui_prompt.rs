//! Native Raycast-inspired Liquid Glass Wayland authentication dialog for `neuzot-polkit`.
//!
//! Powered by the shared `neuzot-ui` (`glass-renderer`) `wgpu` + `glyphon` +
//! `liquid_glass.wgsl` engine.

use std::ffi::c_void;
use std::fs;

use glyphon::Color as TextColor;
use neuzot_ui::glass::{
    CapsuleInstance, GlassRenderer, GlassSurfaceTheme, IconItem, TextAlign, TextItem, TextMeasurer,
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_dispatch2, delegate_registry,
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
    },
};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface},
};

use crate::prompt::PromptCliArgs;

const PROMPT_WIDTH: u32 = 520;
const PROMPT_HEIGHT: u32 = 276;

#[derive(Debug, Clone, Copy)]
struct ObsidianGlassTheme;

impl GlassSurfaceTheme for ObsidianGlassTheme {
    fn specular_strength(&self) -> f32 {
        0.28
    }

    fn is_light(&self) -> f32 {
        0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClickAction {
    Submit,
    Cancel,
}

#[derive(Debug, Clone)]
struct HitBox {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    action: ClickAction,
}

impl HitBox {
    fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

struct PromptBuffer {
    secret: String,
    echo_on: bool,
}

impl PromptBuffer {
    fn new(echo_on: bool) -> Self {
        Self {
            secret: String::new(),
            echo_on,
        }
    }

    fn push_str(&mut self, s: &str) {
        self.secret.push_str(s);
    }

    fn pop(&mut self) {
        self.secret.pop();
    }

    fn clear(&mut self) {
        self.zeroize();
    }

    fn display_text(&self) -> String {
        if self.echo_on {
            self.secret.clone()
        } else {
            "●".repeat(self.secret.chars().count())
        }
    }

    fn zeroize(&mut self) {
        // SAFETY: overwriting UTF-8 string bytes with ASCII NUL before clearing.
        unsafe {
            for b in self.secret.as_bytes_mut() {
                std::ptr::write_volatile(b, 0);
            }
        }
        self.secret.clear();
    }
}

impl Drop for PromptBuffer {
    fn drop(&mut self) {
        self.zeroize();
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if max_chars <= 1 {
        return String::new();
    }
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars - 1).collect();
        out.push('…');
        out
    }
}

fn push_rect(
    out: &mut Vec<CapsuleInstance>,
    rect: [f32; 4],
    radius: f32,
    border_w: f32,
    bg: [f32; 4],
    border: [f32; 4],
    accent: [f32; 4],
) {
    out.push(CapsuleInstance {
        rect,
        params: [radius, border_w, 0.0, 0.0],
        bg_color: bg,
        border_color: border,
        accent_color: accent,
    });
}

fn push_text(
    out: &mut Vec<TextItem>,
    text: impl Into<String>,
    [left, top, width, height]: [f32; 4],
    (font_size, color): (f32, TextColor),
    bold: bool,
    align: TextAlign,
) {
    out.push(TextItem {
        text: text.into(),
        spans: Vec::new(),
        left,
        top,
        width: width.max(4.0),
        height: height.max(4.0),
        font_size,
        color,
        bold,
        align,
        clip_y: None,
    });
}

struct PromptScene {
    capsules: Vec<CapsuleInstance>,
    icons: Vec<IconItem>,
    texts: Vec<TextItem>,
    hitboxes: Vec<HitBox>,
}

fn build_prompt_scene(
    args: &PromptCliArgs,
    buf: &PromptBuffer,
    width: u32,
    height: u32,
    scale: i32,
    hovered: Option<ClickAction>,
    measurer: &mut dyn TextMeasurer,
) -> PromptScene {
    let lang = neuzot_ui::UiLanguage::current();
    let s = scale.max(1) as f32;
    let w = (width as f32) * s;
    let h = (height as f32) * s;

    let pal = neuzot_ui::GlassPalette::raycast_dark();
    let bg_main = pal.surface_main;
    let border_outer = pal.border_outer;
    let divider_col = pal.divider;
    let input_bg = pal.input_bg;
    let pill_bg = pal.pill_bg;
    let footer_bg = pal.footer_bg;
    let accent = [0.83, 0.71, 0.45, 1.0];
    let danger_bg = [0.75, 0.14, 0.18, 0.22];
    let danger_bd = [0.85, 0.22, 0.28, 0.45];
    let text_pri = TextColor::rgba(0xEA, 0xE8, 0xE3, 0xFF);
    let text_sec = TextColor::rgba(0x8E, 0x8E, 0x93, 0xFF);
    let text_acc = TextColor::rgba(0xEB, 0xDB, 0xB2, 0xFF);
    let text_err = TextColor::rgba(0xFF, 0x9E, 0xA6, 0xFF);

    let mut capsules = Vec::new();
    let mut icons = Vec::new();
    let mut texts = Vec::new();
    let mut hitboxes = Vec::new();

    // Outer panel
    push_rect(
        &mut capsules,
        [0.0, 0.0, w, h],
        14.0 * s,
        1.0 * s,
        bg_main,
        border_outer,
        accent,
    );

    let pad_x = 18.0 * s;
    let header_h = 48.0 * s;
    let footer_h = 46.0 * s;

    // Header divider
    push_rect(
        &mut capsules,
        [1.0 * s, header_h - 1.0 * s, w - 2.0 * s, 1.0 * s],
        0.0,
        0.0,
        divider_col,
        [0.0; 4],
        accent,
    );

    // Header left: icon + title
    let ic_sz = 16.0 * s;
    icons.push(IconItem::lucide(
        "command",
        text_acc,
        pad_x,
        (header_h - ic_sz) * 0.5,
        ic_sz,
    ));
    push_text(
        &mut texts,
        lang.pick("인증 필요", "Authentication Required"),
        [
            pad_x + ic_sz + 10.0 * s,
            (header_h - 14.5 * s * 1.25) * 0.5,
            240.0 * s,
            24.0 * s,
        ],
        (14.5 * s, text_pri),
        true,
        TextAlign::Left,
    );

    // Header right: User pill
    let user_lbl = format!(
        "◆ {}",
        if args.user.is_empty() {
            "root"
        } else {
            args.user.as_str()
        }
    );
    let uw = ((user_lbl.chars().count() as f32 * 6.8) + 18.0).clamp(56.0, 140.0) * s;
    let uh = 24.0 * s;
    let ux = w - pad_x - uw;
    let uy = (header_h - uh) * 0.5;
    push_rect(
        &mut capsules,
        [ux, uy, uw, uh],
        7.0 * s,
        1.0 * s,
        [accent[0], accent[1], accent[2], 0.06],
        [accent[0], accent[1], accent[2], 0.16],
        accent,
    );
    push_text(
        &mut texts,
        user_lbl,
        [ux, uy + (uh - 11.5 * s * 1.25) * 0.5, uw, uh],
        (11.5 * s, text_acc),
        true,
        TextAlign::Center,
    );

    // Body
    let mut y = header_h + 16.0 * s;
    let content_w = w - pad_x * 2.0;

    let msg = args.message_label(lang);
    push_text(
        &mut texts,
        truncate_chars(msg, 72),
        [pad_x, y, content_w, 22.0 * s],
        (13.5 * s, text_pri),
        false,
        TextAlign::Left,
    );
    y += 22.0 * s;

    if !args.action.is_empty() {
        push_text(
            &mut texts,
            truncate_chars(&args.action, 68),
            [pad_x, y, content_w, 18.0 * s],
            (11.0 * s, text_sec),
            false,
            TextAlign::Left,
        );
        y += 22.0 * s;
    } else {
        y += 10.0 * s;
    }

    if !args.notice.is_empty() {
        let nh = 26.0 * s;
        push_rect(
            &mut capsules,
            [pad_x, y, content_w, nh],
            7.0 * s,
            1.0 * s,
            danger_bg,
            danger_bd,
            accent,
        );
        push_text(
            &mut texts,
            truncate_chars(&args.notice, 64),
            [
                pad_x + 10.0 * s,
                y + (nh - 11.5 * s * 1.25) * 0.5,
                content_w - 20.0 * s,
                nh,
            ],
            (11.5 * s, text_err),
            true,
            TextAlign::Left,
        );
        y += nh + 12.0 * s;
    } else {
        y += 8.0 * s;
    }

    // Prompt label + password field
    let prompt_lbl = args.prompt_label(lang);
    push_text(
        &mut texts,
        prompt_lbl,
        [pad_x, y, content_w, 18.0 * s],
        (11.5 * s, text_sec),
        true,
        TextAlign::Left,
    );
    y += 20.0 * s;

    let box_h = 38.0 * s;
    push_rect(
        &mut capsules,
        [pad_x, y, content_w, box_h],
        8.0 * s,
        1.0 * s,
        input_bg,
        [accent[0], accent[1], accent[2], 0.24],
        accent,
    );

    let disp = buf.display_text();
    let input_fs = 14.5 * s;
    let text_x = pad_x + 12.0 * s;
    let text_w = content_w - 24.0 * s;
    let text_y = y + (box_h - input_fs * 1.28) * 0.5;
    if disp.is_empty() {
        push_text(
            &mut texts,
            lang.pick("비밀번호 입력…", "Enter password..."),
            [text_x, text_y, text_w, box_h],
            (13.5 * s, text_sec),
            false,
            TextAlign::Left,
        );
    } else {
        push_text(
            &mut texts,
            &disp,
            [text_x, text_y, text_w, box_h],
            (input_fs, text_pri),
            false,
            TextAlign::Left,
        );
    }
    let caret_x = text_x
        + measurer
            .measure_cursor_offset(&disp, disp.len(), text_w, box_h, input_fs)
            .0
            .min(text_w - 2.0 * s);
    push_rect(
        &mut capsules,
        [caret_x, y + 9.0 * s, 1.8 * s, box_h - 18.0 * s],
        1.0 * s,
        0.0,
        accent,
        [0.0; 4],
        accent,
    );

    // Footer bar
    let footer_y = h - footer_h;
    push_rect(
        &mut capsules,
        [1.0 * s, footer_y, w - 2.0 * s, footer_h - 1.0 * s],
        0.0,
        0.0,
        footer_bg,
        [0.0; 4],
        accent,
    );
    push_rect(
        &mut capsules,
        [1.0 * s, footer_y, w - 2.0 * s, 1.0 * s],
        0.0,
        0.0,
        divider_col,
        [0.0; 4],
        accent,
    );

    push_text(
        &mut texts,
        "Neuzot 0S Polkit",
        [
            pad_x,
            footer_y + (footer_h - 11.5 * s * 1.25) * 0.5,
            140.0 * s,
            20.0 * s,
        ],
        (11.5 * s, text_sec),
        false,
        TextAlign::Left,
    );

    // Buttons on right
    let btn_h = 28.0 * s;
    let btn_y = footer_y + (footer_h - btn_h) * 0.5;
    let auth_w = 126.0 * s;
    let auth_x = w - pad_x - auth_w;
    let auth_bg = if hovered == Some(ClickAction::Submit) {
        [0.92, 0.80, 0.54, 1.0]
    } else {
        accent
    };
    push_rect(
        &mut capsules,
        [auth_x, btn_y, auth_w, btn_h],
        7.0 * s,
        0.0,
        auth_bg,
        [0.0; 4],
        accent,
    );
    push_text(
        &mut texts,
        lang.pick("인증 ↵", "Authenticate ↵"),
        [
            auth_x,
            btn_y + (btn_h - 12.0 * s * 1.25) * 0.5,
            auth_w,
            btn_h,
        ],
        (12.0 * s, TextColor::rgba(0x14, 0x14, 0x16, 0xFF)),
        true,
        TextAlign::Center,
    );
    hitboxes.push(HitBox {
        x: auth_x,
        y: btn_y,
        w: auth_w,
        h: btn_h,
        action: ClickAction::Submit,
    });

    let cancel_w = 88.0 * s;
    let cancel_x = auth_x - cancel_w - 8.0 * s;
    let cancel_bg = if hovered == Some(ClickAction::Cancel) {
        [1.0, 1.0, 1.0, 0.10]
    } else {
        pill_bg
    };
    push_rect(
        &mut capsules,
        [cancel_x, btn_y, cancel_w, btn_h],
        7.0 * s,
        1.0 * s,
        cancel_bg,
        divider_col,
        accent,
    );
    push_text(
        &mut texts,
        lang.pick("취소", "Cancel"),
        [
            cancel_x,
            btn_y + (btn_h - 12.0 * s * 1.25) * 0.5,
            cancel_w,
            btn_h,
        ],
        (12.0 * s, text_pri),
        false,
        TextAlign::Center,
    );
    hitboxes.push(HitBox {
        x: cancel_x,
        y: btn_y,
        w: cancel_w,
        h: btn_h,
        action: ClickAction::Cancel,
    });

    PromptScene {
        capsules,
        icons,
        texts,
        hitboxes,
    }
}

struct WaylandPromptApp {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,

    conn: Connection,
    layer_surface: Option<LayerSurface>,
    renderer: Option<GlassRenderer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,

    width: u32,
    height: u32,
    scale: i32,
    configured: bool,
    dirty: bool,
    modifiers: Modifiers,
    pointer_pos: (f32, f32),
    hovered: Option<ClickAction>,
    hitboxes: Vec<HitBox>,

    args: PromptCliArgs,
    buf: PromptBuffer,
    outcome: Option<bool>, // None = running, Some(true) = submit, Some(false) = cancel
}

impl WaylandPromptApp {
    fn redraw(&mut self) {
        if !self.configured || !self.dirty {
            return;
        }
        let Some(mut renderer) = self.renderer.take() else {
            return;
        };
        let scene = build_prompt_scene(
            &self.args,
            &self.buf,
            self.width,
            self.height,
            self.scale,
            self.hovered,
            &mut renderer,
        );
        self.hitboxes = scene.hitboxes;
        match renderer.render(
            &ObsidianGlassTheme,
            &scene.capsules,
            &scene.icons,
            &scene.texts,
        ) {
            Ok(true) => self.dirty = false,
            Ok(false) => {}
            Err(e) => {
                eprintln!("[neuzot-polkit] gui render error: {e}");
                self.dirty = false;
            }
        }
        self.renderer = Some(renderer);
    }
}

impl CompositorHandler for WaylandPromptApp {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        if let Some(ref layer) = self.layer_surface
            && layer.wl_surface() == surface
        {
            self.scale = new_factor.max(1);
            surface.set_buffer_scale(self.scale);
            if let Some(ref mut r) = self.renderer {
                r.resize(
                    self.width * self.scale as u32,
                    self.height * self.scale as u32,
                );
            }
            self.dirty = true;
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

impl OutputHandler for WaylandPromptApp {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for WaylandPromptApp {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.outcome = Some(false);
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        self.width = if configure.new_size.0 == 0 {
            PROMPT_WIDTH
        } else {
            configure.new_size.0
        };
        self.height = if configure.new_size.1 == 0 {
            PROMPT_HEIGHT
        } else {
            configure.new_size.1
        };
        let phys_w = self.width * self.scale.max(1) as u32;
        let phys_h = self.height * self.scale.max(1) as u32;

        if let Some(ref mut r) = self.renderer {
            r.resize(phys_w, phys_h);
        } else {
            let display_ptr = self.conn.backend().display_ptr() as *mut c_void;
            let surface_ptr = layer.wl_surface().id().as_ptr() as *mut c_void;
            layer.wl_surface().set_buffer_scale(self.scale.max(1));
            match GlassRenderer::new(display_ptr, surface_ptr, phys_w, phys_h) {
                Ok(r) => self.renderer = Some(r),
                Err(e) => {
                    eprintln!("[neuzot-polkit] GlassRenderer init failed: {e}");
                    self.outcome = Some(false);
                    return;
                }
            }
        }
        self.configured = true;
        self.dirty = true;
        self.redraw();
    }
}

impl SeatHandler for WaylandPromptApp {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard
            && let Some(kb) = self.keyboard.take()
        {
            kb.release();
        }
        if capability == Capability::Pointer
            && let Some(pt) = self.pointer.take()
        {
            pt.release();
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for WaylandPromptApp {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        let ctrl = self.modifiers.ctrl;
        match event.keysym {
            Keysym::Escape => self.outcome = Some(false),
            Keysym::Return | Keysym::KP_Enter => self.outcome = Some(true),
            Keysym::BackSpace => {
                self.buf.pop();
                self.dirty = true;
            }
            Keysym::u | Keysym::U if ctrl => {
                self.buf.clear();
                self.dirty = true;
            }
            _ => {
                if !ctrl
                    && let Some(ref txt) = event.utf8
                    && !txt.is_empty()
                    && txt.chars().all(|c| !c.is_control())
                {
                    self.buf.push_str(txt);
                    self.dirty = true;
                }
            }
        }
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
        self.modifiers = modifiers;
    }

    fn repeat_key(
        &mut self,
        conn: &Connection,
        qh: &QueueHandle<Self>,
        kb: &wl_keyboard::WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        self.press_key(conn, qh, kb, serial, event);
    }
}

impl PointerHandler for WaylandPromptApp {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        let s = self.scale.max(1) as f32;
        for ev in events {
            match ev.kind {
                PointerEventKind::Motion { .. } | PointerEventKind::Enter { .. } => {
                    let px = (ev.position.0 as f32) * s;
                    let py = (ev.position.1 as f32) * s;
                    self.pointer_pos = (px, py);
                    let hov = self
                        .hitboxes
                        .iter()
                        .rev()
                        .find(|hb| hb.contains(px, py))
                        .map(|hb| hb.action);
                    if hov != self.hovered {
                        self.hovered = hov;
                        self.dirty = true;
                    }
                }
                PointerEventKind::Press { button: 272, .. } => {
                    let (px, py) = self.pointer_pos;
                    if let Some(act) = self
                        .hitboxes
                        .iter()
                        .rev()
                        .find(|hb| hb.contains(px, py))
                        .map(|hb| hb.action)
                    {
                        match act {
                            ClickAction::Submit => self.outcome = Some(true),
                            ClickAction::Cancel => self.outcome = Some(false),
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

delegate_registry!(WaylandPromptApp);
delegate_dispatch2!(WaylandPromptApp);

impl ProvidesRegistryState for WaylandPromptApp {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

pub fn run_gui_prompt(args: PromptCliArgs) -> Result<bool, String> {
    let conn =
        Connection::connect_to_env().map_err(|e| format!("Wayland connection failed: {e}"))?;
    let (globals, mut event_queue) =
        registry_queue_init(&conn).map_err(|e| format!("Wayland registry init failed: {e}"))?;
    let qh = event_queue.handle();

    let compositor_state =
        CompositorState::bind(&globals, &qh).map_err(|e| format!("wl_compositor: {e}"))?;
    let layer_shell =
        LayerShell::bind(&globals, &qh).map_err(|e| format!("wlr_layer_shell: {e}"))?;

    let surface = compositor_state.create_surface(&qh);
    let layer_surface = layer_shell.create_layer_surface(
        &qh,
        surface,
        Layer::Overlay,
        Some("neuzot-polkit-prompt"),
        None,
    );
    layer_surface.set_anchor(Anchor::empty());
    layer_surface.set_size(PROMPT_WIDTH, PROMPT_HEIGHT);
    layer_surface.set_exclusive_zone(-1);
    layer_surface.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
    layer_surface.commit();

    let echo_on = args.echo_on;
    let out_file = args.out_file.clone();

    let mut app = WaylandPromptApp {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        conn,
        layer_surface: Some(layer_surface),
        renderer: None,
        keyboard: None,
        pointer: None,
        width: PROMPT_WIDTH,
        height: PROMPT_HEIGHT,
        scale: 1,
        configured: false,
        dirty: true,
        modifiers: Modifiers::default(),
        pointer_pos: (0.0, 0.0),
        hovered: None,
        hitboxes: Vec::new(),
        args,
        buf: PromptBuffer::new(echo_on),
        outcome: None,
    };

    while app.outcome.is_none() {
        if app.dirty && app.renderer.as_ref().is_some_and(|r| r.needs_frame_retry()) {
            event_queue.flush().map_err(|e| e.to_string())?;
            if event_queue
                .dispatch_pending(&mut app)
                .map_err(|e| e.to_string())?
                > 0
                || !neuzot_ui::glass::GlassRenderer::input_ready_before_retry(&app.conn)?
            {
                if app.outcome.is_none() {
                    app.redraw();
                }
                continue;
            }
        }
        event_queue
            .blocking_dispatch(&mut app)
            .map_err(|e| format!("Wayland dispatch failed: {e}"))?;
        if app.outcome.is_none() && app.dirty {
            app.redraw();
        }
    }

    // Drop GPU surface before Wayland surface
    app.renderer = None;
    app.layer_surface = None;
    let _ = app.conn.flush();

    let submitted = app.outcome == Some(true);
    if submitted {
        fs::write(&out_file, format!("{}\n", app.buf.secret))
            .map_err(|e| format!("failed to write secret file: {e}"))?;
    }
    app.buf.zeroize();
    Ok(submitted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_buffer_masks_and_zeroizes() {
        let mut buf = PromptBuffer::new(false);
        buf.push_str("s3cr3t");
        assert_eq!(buf.display_text(), "●●●●●●");
        buf.pop();
        assert_eq!(buf.display_text(), "●●●●●");
        buf.clear();
        assert!(buf.display_text().is_empty());
    }

    #[test]
    fn prompt_buffer_echo_mode_shows_plain_text() {
        let mut buf = PromptBuffer::new(true);
        buf.push_str("123456");
        assert_eq!(buf.display_text(), "123456");
    }
}
