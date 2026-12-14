use crate::renderer::{CapsuleInstance, GlassRenderer, TextAlign, TextItem};
use crate::theme::Theme;
use smithay_client_toolkit::compositor::CompositorState;
use smithay_client_toolkit::reexports::client::protocol::wl_surface::WlSurface;
use smithay_client_toolkit::reexports::client::{Connection, Proxy, QueueHandle};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerSurface, LayerSurfaceConfigure,
};
use std::ffi::c_void;
use std::process::Command;
use std::time::{Duration, Instant};

pub const OSD_WIDTH: u32 = 320;
pub const OSD_HEIGHT: u32 = 58;
const OSD_HIDE_DELAY: Duration = Duration::from_millis(1600);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeAction {
    Up,
    Down,
    Mute,
    MicMute,
    Show,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsdKind {
    Sink,
    Source,
    Toast,
}

#[derive(Debug, Clone, Copy)]
pub struct VolumeInfo {
    pub kind: OsdKind,
    pub level: f32,
    pub muted: bool,
    pub unavailable: bool,
}

pub struct VolumeOsd {
    // Drop GPU renderer/surface before wl_surface (layer_surface)
    pub renderer: Option<GlassRenderer>,
    pub layer_surface: Option<LayerSurface>,
    pub configured: bool,
    pub pending_close: bool,
    pub width: u32,
    pub height: u32,
    pub dirty: bool,
    pub kind: OsdKind,
    pub target_level: f32,
    pub anim_level: f32,
    pub muted: bool,
    pub unavailable: bool,
    pub toast_text: String,
    pub hide_at: Option<Instant>,
    pub last_tick: Instant,
}

impl VolumeOsd {
    pub fn new() -> Self {
        Self {
            renderer: None,
            layer_surface: None,
            configured: false,
            pending_close: false,
            width: OSD_WIDTH,
            height: OSD_HEIGHT,
            dirty: false,
            kind: OsdKind::Sink,
            target_level: 0.0,
            anim_level: 0.0,
            muted: false,
            unavailable: false,
            toast_text: String::new(),
            hide_at: None,
            last_tick: Instant::now(),
        }
    }

    pub fn request_close(&mut self) {
        self.hide_at = None;
        self.dirty = false;
        if self.layer_surface.is_some() {
            self.pending_close = true;
        }
    }

    pub fn matches_surface(&self, wl_surface: &WlSurface) -> bool {
        self.layer_surface
            .as_ref()
            .is_some_and(|l| l.wl_surface().id() == wl_surface.id())
    }

    pub fn remaining_timeout(&self) -> Option<Duration> {
        let until = self.hide_at?;
        let now = Instant::now();
        if now >= until {
            Some(Duration::ZERO)
        } else {
            Some((until - now).min(Duration::from_millis(100)))
        }
    }

    fn query_cursor_margin(toast_w: u32, toast_h: u32) -> Option<(i32, i32)> {
        let p = crate::mango_ipc::query_cursor_placement(toast_w, toast_h, 14, 8)?;
        Some((p.margin_left, p.margin_top))
    }

    fn ensure_surface(
        &mut self,
        compositor: &CompositorState,
        layer_shell: &LayerShell,
        qh: &QueueHandle<crate::AppState>,
        conn: &Connection,
    ) {
        let is_toast = self.kind == OsdKind::Toast;
        let (target_w, target_h) = if is_toast {
            if self.toast_text == "✓" {
                (44, 34)
            } else {
                let est_w = (self.toast_text.chars().count() as u32 * 14 + 58).clamp(168, 420);
                (est_w, 42)
            }
        } else {
            (OSD_WIDTH, OSD_HEIGHT)
        };

        if self.layer_surface.is_some() {
            if self.pending_close || self.width != target_w || self.height != target_h {
                let saved_hide_at = self.hide_at;
                self.close(conn);
                self.hide_at = saved_hide_at;
            } else if is_toast {
                if let (Some(layer), Some((left, top))) = (
                    &self.layer_surface,
                    Self::query_cursor_margin(target_w, target_h),
                ) {
                    layer.set_anchor(Anchor::TOP | Anchor::LEFT);
                    layer.set_margin(top, 0, 0, left);
                    layer.commit();
                    let _ = conn.flush();
                }
                return;
            } else {
                return;
            }
        }

        let surface = compositor.create_surface(qh);
        let layer_surface = layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("rice-shell-osd"),
            None,
        );
        if is_toast {
            if let Some((left, top)) = Self::query_cursor_margin(target_w, target_h) {
                layer_surface.set_anchor(Anchor::TOP | Anchor::LEFT);
                layer_surface.set_margin(top, 0, 0, left);
            } else {
                layer_surface.set_anchor(Anchor::BOTTOM);
                layer_surface.set_margin(0, 0, 96, 0);
            }
        } else {
            layer_surface.set_anchor(Anchor::BOTTOM);
            layer_surface.set_margin(0, 0, 96, 0);
        }
        layer_surface.set_size(target_w, target_h);
        layer_surface.set_exclusive_zone(-1);
        layer_surface.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer_surface.commit();

        self.layer_surface = Some(layer_surface);
        self.configured = false;
        self.width = target_w;
        self.height = target_h;
        let _ = conn.flush();
    }

    pub fn trigger(
        &mut self,
        action: VolumeAction,
        compositor: &CompositorState,
        layer_shell: &LayerShell,
        qh: &QueueHandle<crate::AppState>,
        conn: &Connection,
    ) {
        let info = apply_volume_action(action);
        let was_open = self.layer_surface.is_some();

        self.kind = info.kind;
        self.target_level = info.level;
        self.muted = info.muted;
        self.unavailable = info.unavailable;
        if !was_open {
            self.anim_level = info.level;
        }
        self.hide_at = Some(Instant::now() + OSD_HIDE_DELAY);
        self.last_tick = Instant::now();

        self.ensure_surface(compositor, layer_shell, qh, conn);
        self.dirty = true;
    }

    pub fn trigger_toast(
        &mut self,
        msg: &str,
        compositor: &CompositorState,
        layer_shell: &LayerShell,
        qh: &QueueHandle<crate::AppState>,
        conn: &Connection,
    ) {
        self.kind = OsdKind::Toast;
        self.toast_text = if msg.trim().is_empty() {
            crate::config::UiLanguage::current().pick("복사됨", "Copied!").to_string()
        } else {
            msg.trim().to_string()
        };
        self.target_level = 0.0;
        self.anim_level = 0.0;
        self.hide_at = Some(Instant::now() + Duration::from_millis(1200));
        self.last_tick = Instant::now();

        self.ensure_surface(compositor, layer_shell, qh, conn);
        self.dirty = true;
    }

    pub fn configure(
        &mut self,
        conn: &Connection,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        scale: i32,
        theme: &Theme,
        lang: crate::config::UiLanguage,
    ) {
        let w = if configure.new_size.0 == 0 {
            self.width
        } else {
            configure.new_size.0
        };
        let h = if configure.new_size.1 == 0 {
            self.height
        } else {
            configure.new_size.1
        };
        self.width = w;
        self.height = h;
        self.configured = true;

        let s = scale.max(1) as u32;
        let phys_w = w * s;
        let phys_h = h * s;

        if self.renderer.is_none() {
            let display_ptr = conn.backend().display_ptr() as *mut c_void;
            let surface_ptr = layer.wl_surface().id().as_ptr() as *mut c_void;
            match GlassRenderer::new(display_ptr, surface_ptr, phys_w, phys_h) {
                Ok(r) => self.renderer = Some(r),
                Err(e) => {
                    eprintln!("Failed to initialize OSD GlassRenderer: {e}");
                    self.close(conn);
                    return;
                }
            }
        } else if let Some(ref mut r) = self.renderer {
            r.resize(phys_w, phys_h);
        }

        layer.wl_surface().set_buffer_scale(scale.max(1));
        self.dirty = true;
        self.draw(theme, lang, scale);
    }

    pub fn resize_scale(&mut self, scale: i32) {
        if let Some(layer) = &self.layer_surface {
            layer.wl_surface().set_buffer_scale(scale.max(1));
        }
        if let Some(ref mut r) = self.renderer {
            let s = scale.max(1) as u32;
            r.resize(self.width * s, self.height * s);
            self.dirty = true;
        }
    }

    pub fn close(&mut self, conn: &Connection) {
        self.pending_close = false;
        if self.layer_surface.is_none() {
            return;
        }
        self.configured = false;
        self.dirty = false;
        self.hide_at = None;
        self.renderer = None;
        self.layer_surface = None;
        let _ = conn.flush();
    }

    pub fn step(&mut self, conn: &Connection) -> bool {
        if self.layer_surface.is_none() {
            return false;
        }
        let now = Instant::now();
        if let Some(until) = self.hide_at
            && now >= until
        {
            self.close(conn);
            return false;
        }

        let dt = (now - self.last_tick).as_secs_f32().clamp(0.001, 0.05);
        self.last_tick = now;

        let diff = self.target_level - self.anim_level;
        if diff.abs() > 0.002 {
            let alpha = 1.0 - (-26.0 * dt).exp();
            self.anim_level += diff * alpha;
            self.dirty = true;
            true
        } else {
            self.anim_level = self.target_level;
            false
        }
    }

    pub fn draw(&mut self, theme: &Theme, lang: crate::config::UiLanguage, scale: i32) {
        if !self.configured || self.layer_surface.is_none() {
            return;
        }
        let Some(mut renderer) = self.renderer.take() else {
            return;
        };

        let s = scale.max(1) as f32;
        let w = (self.width as f32) * s;
        let h = (self.height as f32) * s;

        let mut panel_bg = theme.bg_base;
        panel_bg[3] = panel_bg[3].max(0.92);
        let rim_border = if theme.is_light > 0.5 {
            [0.0, 0.0, 0.0, 0.14]
        } else {
            [1.0, 1.0, 1.0, 0.20]
        };

        if self.kind == OsdKind::Toast {
            let is_check = self.toast_text == "✓";
            let mut toast_bg = theme.bg_base;
            toast_bg[3] = toast_bg[3].max(0.88);
            let toast_accent = if is_check {
                [0.98, 0.80, 0.25, 0.92]
            } else {
                theme.accent
            };
            let display = if is_check {
                "✓".to_string()
            } else {
                self.toast_text.clone()
            };
            let fs = if is_check { 22.0 * s } else { 13.5 * s };
            let capsules = [CapsuleInstance {
                rect: [0.0, 0.0, w, h],
                params: [h * 0.5, 1.2 * s, 0.22, 0.0],
                bg_color: toast_bg,
                border_color: if is_check { toast_accent } else { rim_border },
                accent_color: toast_accent,
            }];
            let texts = [TextItem {
                text: display,
                spans: Vec::new(),
                left: 10.0 * s,
                top: (h - fs * 1.25) * 0.5,
                width: (w - 20.0 * s).max(20.0 * s),
                height: fs * 1.4,
                font_size: fs,
                color: if is_check {
                    glyphon::Color::rgb(0xFF, 0xE0, 0x66)
                } else {
                    theme.text_primary
                },
                bold: true,
                align: TextAlign::Center,
                clip_y: None,
            }];
            match renderer.render(theme, &capsules, &[], &texts) {
                Ok(true) => self.dirty = false,
                Ok(false) => {}
                Err(e) => {
                    eprintln!("OSD render error: {e}");
                    self.dirty = false;
                }
            }
            self.renderer = Some(renderer);
            return;
        }

        let bar_x = 50.0 * s;
        let right_label_w = 56.0 * s;
        let bar_w = (w - bar_x - right_label_w - 10.0 * s).max(60.0 * s);
        let bar_h = 9.0 * s;
        let bar_y = (h - bar_h) * 0.5;

        let fill_ratio = if self.unavailable {
            0.0
        } else {
            self.anim_level.clamp(0.0, 1.0)
        };
        let fill_w = (bar_w * fill_ratio).max(0.0);

        let fill_color = if self.muted || self.unavailable {
            theme.danger
        } else {
            [theme.accent[0], theme.accent[1], theme.accent[2], 0.96]
        };
        let track_color = if theme.is_light > 0.5 {
            [0.0, 0.0, 0.0, 0.14]
        } else {
            [1.0, 1.0, 1.0, 0.16]
        };

        let mut capsules = Vec::with_capacity(3);
        capsules.push(CapsuleInstance {
            rect: [0.0, 0.0, w, h],
            params: [h * 0.5, 1.2 * s, 0.14, 0.0],
            bg_color: panel_bg,
            border_color: rim_border,
            accent_color: theme.accent,
        });
        capsules.push(CapsuleInstance {
            rect: [bar_x, bar_y, bar_w, bar_h],
            params: [bar_h * 0.5, 0.0, 0.0, 0.0],
            bg_color: track_color,
            border_color: [0.0; 4],
            accent_color: theme.accent,
        });
        if fill_w >= 2.0 * s {
            capsules.push(CapsuleInstance {
                rect: [bar_x, bar_y, fill_w, bar_h],
                params: [bar_h * 0.5, 0.0, if self.muted { 0.0 } else { 0.35 }, 0.0],
                bg_color: fill_color,
                border_color: [0.0; 4],
                accent_color: fill_color,
            });
        }

        let icon = match self.kind {
            OsdKind::Sink => {
                if self.muted || self.unavailable {
                    "󰖁"
                } else if self.target_level <= 0.01 {
                    "󰕿"
                } else if self.target_level < 0.5 {
                    "󰖀"
                } else {
                    "󰕾"
                }
            }
            OsdKind::Source | OsdKind::Toast => {
                if self.muted || self.unavailable {
                    "󰍭"
                } else {
                    "󰍬"
                }
            }
        };

        let label = if self.unavailable {
            "--".to_string()
        } else if self.muted {
            lang.pick("음소거", "MUTE").to_string()
        } else {
            format!("{}%", (self.target_level * 100.0).round() as u32)
        };

        let text_color = if self.muted || self.unavailable {
            theme.text_danger
        } else {
            theme.text_primary
        };

        let texts = vec![
            TextItem {
                text: icon.to_string(),
                spans: Vec::new(),
                left: 14.0 * s,
                top: (h - 22.0 * s) * 0.5,
                width: 28.0 * s,
                height: 24.0 * s,
                font_size: 20.0 * s,
                color: text_color,
                bold: false,
                align: TextAlign::Center,
                clip_y: None,
            },
            TextItem {
                text: label,
                spans: Vec::new(),
                left: w - right_label_w - 8.0 * s,
                top: (h - 18.0 * s) * 0.5,
                width: right_label_w,
                height: 20.0 * s,
                font_size: 13.5 * s,
                color: text_color,
                bold: true,
                align: TextAlign::Center,
                clip_y: None,
            },
        ];

        match renderer.render(theme, &capsules, &[], &texts) {
            Ok(true) => self.dirty = false,
            Ok(false) => {}
            Err(e) => {
                eprintln!("OSD render error: {e}");
                self.dirty = false;
            }
        }
        self.renderer = Some(renderer);
    }
}

fn apply_volume_action(action: VolumeAction) -> VolumeInfo {
    let kind = match action {
        VolumeAction::Up => {
            let _ = Command::new("wpctl")
                .args(["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", "5%+"])
                .status();
            OsdKind::Sink
        }
        VolumeAction::Down => {
            let _ = Command::new("wpctl")
                .args(["set-volume", "@DEFAULT_AUDIO_SINK@", "5%-"])
                .status();
            OsdKind::Sink
        }
        VolumeAction::Mute => {
            let _ = Command::new("wpctl")
                .args(["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"])
                .status();
            OsdKind::Sink
        }
        VolumeAction::MicMute => {
            let _ = Command::new("wpctl")
                .args(["set-mute", "@DEFAULT_AUDIO_SOURCE@", "toggle"])
                .status();
            OsdKind::Source
        }
        VolumeAction::Show => OsdKind::Sink,
    };

    query_volume(kind)
}

fn query_volume(kind: OsdKind) -> VolumeInfo {
    let target = match kind {
        OsdKind::Sink => "@DEFAULT_AUDIO_SINK@",
        OsdKind::Source | OsdKind::Toast => "@DEFAULT_AUDIO_SOURCE@",
    };
    let Ok(out) = Command::new("wpctl").args(["get-volume", target]).output() else {
        return VolumeInfo {
            kind,
            level: 0.0,
            muted: false,
            unavailable: true,
        };
    };
    if !out.status.success() {
        return VolumeInfo {
            kind,
            level: 0.0,
            muted: false,
            unavailable: true,
        };
    }

    let text = String::from_utf8_lossy(&out.stdout);
    let muted = text.contains("[MUTED]");
    let level = text
        .split_whitespace()
        .nth(1)
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(0.0)
        .clamp(0.0, 1.5);

    VolumeInfo {
        kind,
        level,
        muted,
        unavailable: false,
    }
}
