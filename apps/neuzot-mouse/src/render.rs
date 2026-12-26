use std::collections::HashMap;

use cosmic_text::{Align, Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, Weight};
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path, PathBuilder,
    Pixmap, PixmapPaint, Point, SpreadMode, Stroke, Transform,
};

use crate::actions::{SlotAction, slots_for_settings};
use crate::context::AppCategory;
use crate::math::{
    CORE, GUI_SIZE, R_CARD, R_DIAG, R_INNER, R_SYMBOL, is_cardinal, slot_center_deg, slot_span_deg,
};
use crate::theme::{
    CARD_STOPS, CORE_BG, CORE_RING1, CORE_RING2, CYAN, DIAG_STOPS, DIV_PEN, GRAY, GREEN, IVORY,
    RED, SLOT_ACT_END, SLOT_ACT_START, SLOT_DEF_CARD_END, SLOT_DEF_CARD_START, SLOT_DEF_DIAG_END,
    SLOT_DEF_DIAG_START, YELLOW, argb, argb_cosmic, lerp_argb,
};

pub struct DialRenderer {
    pub(crate) language: neuzot_ui::UiLanguage,
    pub(crate) dial: neuzot_pingdial::settings::Settings,
    backgrounds: [Option<Pixmap>; 9],
    font_system: FontSystem,
    swash_cache: SwashCache,
}

impl Default for DialRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl DialRenderer {
    pub fn new() -> Self {
        Self {
            language: neuzot_ui::UiLanguage::current(),
            dial: crate::settings::current().dial,
            backgrounds: Default::default(),
            font_system: FontSystem::new(),
            swash_cache: SwashCache::new(),
        }
    }

    pub fn render_dial(
        &mut self,
        active_idx: i32,
        context_title: &str,
        slots: &[SlotAction; 8],
        app_icon: Option<&Pixmap>,
    ) -> Pixmap {
        let pixmap = self.backgrounds[slot_to_frame_idx(active_idx)]
            .get_or_insert_with(|| {
                let mut bg = Pixmap::new(GUI_SIZE, GUI_SIZE).unwrap();
                draw_dial_bg(&mut bg, active_idx);
                draw_core_frame(&mut bg);
                bg
            })
            .clone();
        self.foreground(active_idx, context_title, slots, app_icon, pixmap)
    }

    pub(crate) fn foreground(
        &mut self,
        active_idx: i32,
        context_title: &str,
        slots: &[SlotAction; 8],
        app_icon: Option<&Pixmap>,
        mut pixmap: Pixmap,
    ) -> Pixmap {
        for (idx, slot) in slots.iter().enumerate() {
            let rad = ((idx as f32) * 45.0 - 90.0).to_radians();
            let ix = CORE + R_SYMBOL * rad.cos();
            let iy = CORE + R_SYMBOL * rad.sin();
            self.draw_slot_symbol(&mut pixmap, idx, ix, iy - 4.0);

            if !slot.title.is_empty() {
                let col = if active_idx == idx as i32 {
                    CYAN
                } else {
                    IVORY
                };
                self.draw_text(
                    &mut pixmap,
                    slot.title,
                    ix - 35.0,
                    iy + 10.0,
                    70.0,
                    16.0,
                    10.5,
                    col,
                    false,
                    Align::Center,
                );
            }
        }

        if active_idx >= 0 && (active_idx as usize) < 8 {
            let idx = active_idx as usize;
            self.draw_slot_symbol(&mut pixmap, idx, CORE, CORE - 30.0);
            let title = if slots[idx].title.is_empty() {
                "-"
            } else {
                slots[idx].title
            };
            self.draw_text(
                &mut pixmap,
                title,
                CORE - 60.0,
                CORE - 6.0,
                120.0,
                24.0,
                15.0,
                YELLOW,
                true,
                Align::Center,
            );
        } else {
            if let Some(icon) = app_icon {
                let paint = PixmapPaint::default();
                pixmap.draw_pixmap(
                    (CORE - 14.0) as i32,
                    (CORE - 46.0) as i32,
                    icon.as_ref(),
                    &paint,
                    Transform::identity(),
                    None,
                );
            } else {
                draw_center_pin(&mut pixmap, CORE, CORE - 32.0);
            }
            let fs = if context_title.chars().count() > 10 {
                13.0
            } else {
                15.0
            };
            self.draw_text(
                &mut pixmap,
                context_title,
                CORE - 60.0,
                CORE - 6.0,
                120.0,
                24.0,
                fs,
                CYAN,
                true,
                Align::Center,
            );
        }

        self.draw_cancel_guide(&mut pixmap, CORE, CORE);
        pixmap
    }

    fn draw_slot_symbol(&mut self, pixmap: &mut Pixmap, idx: usize, ix: f32, iy: f32) {
        match idx {
            0 => draw_warning(pixmap, ix, iy),
            1 => draw_mountain(pixmap, ix, iy),
            2 => draw_right_arrow(pixmap, ix, iy),
            3 => draw_crossed_swords(pixmap, ix, iy),
            4 => draw_flag(pixmap, ix, iy),
            5 => draw_shield(pixmap, ix, iy),
            6 => self.draw_text(
                pixmap,
                "?",
                ix - 15.0,
                iy - 19.0,
                30.0,
                30.0,
                28.0,
                YELLOW,
                true,
                Align::Center,
            ),
            7 => draw_fish_hook(pixmap, ix, iy),
            _ => {}
        }
    }

    fn draw_cancel_guide(&mut self, pixmap: &mut Pixmap, cx: f32, cy: f32) {
        let mx = cx - 22.0;
        let my = cy + 20.0;
        let gray = argb(GRAY);

        let mut pb = PathBuilder::new();
        pb.move_to(mx, my + 5.0);
        for step in 0..=8 {
            let a = std::f32::consts::PI + (step as f32 / 8.0) * std::f32::consts::PI;
            pb.line_to(mx + 5.5 + 5.5 * a.cos(), my + 5.0 + 5.0 * a.sin());
        }
        pb.line_to(mx + 11.0, my + 11.0);
        for step in 0..=8 {
            let a = (step as f32 / 8.0) * std::f32::consts::PI;
            pb.line_to(mx + 5.5 + 5.5 * a.cos(), my + 11.0 + 5.0 * a.sin());
        }
        pb.close();
        if let Some(path) = pb.finish() {
            stroke_path(pixmap, &path, gray, 1.2);
        }

        let mut rpb = PathBuilder::new();
        rpb.move_to(mx + 5.5, my + 6.5);
        rpb.line_to(mx + 5.5, my);
        for step in 0..=6 {
            let a =
                -std::f32::consts::FRAC_PI_2 + (step as f32 / 6.0) * std::f32::consts::FRAC_PI_2;
            rpb.line_to(mx + 5.5 + 5.5 * a.cos(), my + 5.0 + 5.0 * a.sin());
        }
        rpb.line_to(mx + 11.0, my + 6.5);
        rpb.close();
        if let Some(path) = rpb.finish() {
            fill_path(pixmap, &path, gray);
        }

        self.draw_text(
            pixmap,
            self.language.pick("취소", "Cancel"),
            cx - 7.0,
            cy + 21.0,
            40.0,
            16.0,
            11.0,
            GRAY,
            false,
            Align::Left,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text(
        &mut self,
        pixmap: &mut Pixmap,
        text: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        font_size: f32,
        color_hex: u32,
        bold: bool,
        align: Align,
    ) {
        let mut buffer = Buffer::new(
            &mut self.font_system,
            Metrics::new(font_size, font_size * 1.25),
        );
        buffer.set_size(Some(w), Some(h));
        let mut attrs = Attrs::new().family(Family::SansSerif);
        if bold {
            attrs = attrs.weight(Weight::BOLD);
        }
        buffer.set_text(text, &attrs, Shaping::Advanced, Some(align));
        buffer.shape_until_scroll(&mut self.font_system, false);

        let text_col = argb_cosmic(color_hex);
        let pw = pixmap.width() as i32;
        let ph = pixmap.height() as i32;
        let data = pixmap.data_mut();
        let ox = x.round() as i32;
        let oy = y.round() as i32;

        buffer.draw(
            &mut self.font_system,
            &mut self.swash_cache,
            text_col,
            |gx, gy, _gw, _gh, col| {
                let a = col.a();
                if a == 0 {
                    return;
                }
                let px = ox + gx;
                let py = oy + gy;
                if px < 0 || py < 0 || px >= pw || py >= ph {
                    return;
                }
                let idx = ((py * pw + px) * 4) as usize;
                let sa = a as f32 / 255.0;
                let inv = 1.0 - sa;
                let sr = col.r() as f32 * sa;
                let sg = col.g() as f32 * sa;
                let sb = col.b() as f32 * sa;
                data[idx] = (sr + data[idx] as f32 * inv).min(255.0) as u8;
                data[idx + 1] = (sg + data[idx + 1] as f32 * inv).min(255.0) as u8;
                data[idx + 2] = (sb + data[idx + 2] as f32 * inv).min(255.0) as u8;
                data[idx + 3] = (a as f32 + data[idx + 3] as f32 * inv).min(255.0) as u8;
            },
        );
    }
}

/// Convert tiny-skia premultiplied RGBA8888 to Wayland SHM ARGB8888 (BGRA on little-endian).
pub fn pixmap_to_argb8888(pixmap: &Pixmap, dst: &mut [u8]) {
    let src = pixmap.data();
    let n = src.len().min(dst.len()) & !3;
    for (s, d) in src[..n]
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dst[..n].as_chunks_mut::<4>().0.iter_mut())
    {
        d[0] = s[2];
        d[1] = s[1];
        d[2] = s[0];
        d[3] = s[3];
    }
}

const FRAME_BYTES: usize = (GUI_SIZE * GUI_SIZE * 4) as usize;
const MAX_CACHED_CONTEXTS: usize = 16;

#[inline]
pub(crate) fn slot_to_frame_idx(active_idx: i32) -> usize {
    if (0..8).contains(&active_idx) {
        (active_idx as usize) + 1
    } else {
        0
    }
}

/// Lazily cached ARGB8888 buffers for all 9 dial states (`-1` idle + `0..=7` slots)
/// keyed by `(category, app_id, display_title)` so hover sweeps are pure `memcpy`.
pub struct PreBufferCache {
    entries: HashMap<String, [Vec<u8>; 9]>,
}

impl Default for PreBufferCache {
    fn default() -> Self {
        Self::new()
    }
}

impl PreBufferCache {
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn make_key(app_id: &str, title: &str, category: AppCategory, language: neuzot_ui::UiLanguage) -> String {
        format!("{language:?}:{category:?}:{app_id}:{title}")
    }

    /// Pre-warm common contexts at daemon startup so the very first right-click is instant.
    pub fn warm_defaults(&mut self, renderer: &mut DialRenderer) {
        for &(app_id, title, cat) in &[
            ("", renderer.language.pick("바탕화면", "Desktop"), AppCategory::Desktop),
            ("", renderer.language.pick("일반 앱", "App"), AppCategory::General),
            ("chromium", "Chrome", AppCategory::Browser),
            ("firefox", "Firefox", AppCategory::Browser),
            ("brave-browser", "Brave", AppCategory::Browser),
        ] {
            for idx in (if app_id.is_empty() { -1 } else { 0 })..8 {
                let _ = self.frame_for(renderer, app_id, title, cat, None, idx);
            }
        }
    }

    pub fn frame_for(
        &mut self,
        renderer: &mut DialRenderer,
        app_id: &str,
        title: &str,
        category: AppCategory,
        app_icon: Option<&Pixmap>,
        active_idx: i32,
    ) -> &[u8] {
        let key = Self::make_key(app_id, title, category, renderer.language);
        if self.entries.len() >= MAX_CACHED_CONTEXTS && !self.entries.contains_key(&key) {
            self.entries.clear();
        }
        let frame = &mut self.entries.entry(key).or_default()[slot_to_frame_idx(active_idx)];
        if frame.is_empty() {
            let slots = slots_for_settings(category, renderer.language, &renderer.dial);
            let pixmap = renderer.render_dial(active_idx, title, &slots, app_icon);
            frame.resize(FRAME_BYTES, 0);
            pixmap_to_argb8888(&pixmap, frame);
        }
        frame
    }
}

fn draw_dial_bg(pixmap: &mut Pixmap, active_idx: i32) {
    for idx in 0..8 {
        let card = is_cardinal(idx);
        let r = if card { R_CARD } else { R_DIAG };
        let center_deg = slot_center_deg(idx) - 90.0;
        let half_span = slot_span_deg(idx) * 0.5;
        let start_rad = (center_deg - half_span).to_radians();
        let end_rad = (center_deg + half_span).to_radians();
        let mid_rad = center_deg.to_radians();

        let mut pb = PathBuilder::new();
        pb.move_to(CORE, CORE);
        let steps = 18;
        for step in 0..=steps {
            let t = step as f32 / steps as f32;
            let a = start_rad + (end_rad - start_rad) * t;
            pb.line_to(CORE + r * a.cos(), CORE + r * a.sin());
        }
        pb.close();

        if let Some(path) = pb.finish() {
            let (c_start, c_end) = if active_idx == idx as i32 {
                (SLOT_ACT_START, SLOT_ACT_END)
            } else if card {
                (SLOT_DEF_CARD_START, SLOT_DEF_CARD_END)
            } else {
                (SLOT_DEF_DIAG_START, SLOT_DEF_DIAG_END)
            };
            let table: &[(f32, f32)] = if card { &CARD_STOPS } else { &DIAG_STOPS };
            let stops: Vec<GradientStop> = table
                .iter()
                .map(|&(pos, fac)| GradientStop::new(pos, lerp_argb(c_start, c_end, fac)))
                .collect();
            if let Some(shader) = LinearGradient::new(
                Point::from_xy(CORE, CORE),
                Point::from_xy(CORE + r * mid_rad.cos(), CORE + r * mid_rad.sin()),
                stops,
                SpreadMode::Pad,
                Transform::identity(),
            ) {
                let paint = Paint {
                    shader,
                    anti_alias: true,
                    ..Paint::default()
                };
                pixmap.fill_path(
                    &path,
                    &paint,
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
    }

    let div_col = argb(DIV_PEN);
    for idx in 0..8 {
        let bound_deg = slot_center_deg(idx) - 90.0 - slot_span_deg(idx) * 0.5;
        let rad = bound_deg.to_radians();
        draw_line(
            pixmap,
            CORE + R_INNER * rad.cos(),
            CORE + R_INNER * rad.sin(),
            CORE + R_DIAG * rad.cos(),
            CORE + R_DIAG * rad.sin(),
            div_col,
            1.2,
        );
    }
}

fn draw_core_frame(pixmap: &mut Pixmap) {
    if let Some(c) = PathBuilder::from_circle(CORE, CORE, R_INNER) {
        fill_path(pixmap, &c, argb(CORE_BG));
        stroke_path(pixmap, &c, argb(CORE_RING1), 2.2);
    }
    if let Some(inner) = PathBuilder::from_circle(CORE, CORE, R_INNER - 3.0) {
        stroke_path(pixmap, &inner, argb(CORE_RING2), 1.0);
    }
}

fn draw_center_pin(pixmap: &mut Pixmap, cx: f32, cy: f32) {
    let cyan = argb(CYAN);
    if let Some(c) = PathBuilder::from_circle(cx, cy - 0.5, 7.5) {
        fill_path(pixmap, &c, cyan);
    }
    fill_poly(
        pixmap,
        &[(cx - 7.0, cy - 1.0), (cx + 7.0, cy - 1.0), (cx, cy + 8.0)],
        cyan,
    );
    if let Some(hole) = PathBuilder::from_circle(cx, cy - 0.5, 3.5) {
        fill_path(pixmap, &hole, argb(CORE_BG));
    }
    draw_line(pixmap, cx - 7.0, cy + 8.0, cx, cy + 14.0, cyan, 2.2);
    draw_line(pixmap, cx, cy + 14.0, cx + 7.0, cy + 8.0, cyan, 2.2);
}

fn draw_warning(pixmap: &mut Pixmap, ix: f32, iy: f32) {
    let red = argb(RED);
    stroke_poly(
        pixmap,
        &[
            (ix, iy - 14.0),
            (ix + 14.0, iy + 10.0),
            (ix - 14.0, iy + 10.0),
        ],
        red,
        2.4,
    );
    draw_line(pixmap, ix, iy - 5.0, ix, iy + 2.0, red, 2.6);
    if let Some(dot) = PathBuilder::from_circle(ix, iy + 7.3, 1.8) {
        fill_path(pixmap, &dot, red);
    }
}

fn draw_mountain(pixmap: &mut Pixmap, ix: f32, iy: f32) {
    fill_poly(
        pixmap,
        &[
            (ix - 2.0, iy - 13.0),
            (ix + 2.0, iy - 13.0),
            (ix + 5.0, iy - 3.0),
            (ix + 13.0, iy + 6.0),
            (ix - 13.0, iy + 6.0),
            (ix - 5.0, iy - 3.0),
        ],
        argb(IVORY),
    );
}

fn draw_right_arrow(pixmap: &mut Pixmap, ix: f32, iy: f32) {
    fill_poly(
        pixmap,
        &[
            (ix - 4.0, iy - 13.0),
            (ix + 4.0, iy - 13.0),
            (ix + 4.0, iy - 1.0),
            (ix + 12.0, iy - 1.0),
            (ix, iy + 13.0),
            (ix - 12.0, iy - 1.0),
            (ix - 4.0, iy - 1.0),
        ],
        argb(CYAN),
    );
}

fn draw_crossed_swords(pixmap: &mut Pixmap, ix: f32, iy: f32) {
    let ivory = argb(IVORY);
    draw_line(
        pixmap,
        ix - 11.0,
        iy - 11.0,
        ix + 11.0,
        iy + 11.0,
        ivory,
        3.0,
    );
    draw_line(
        pixmap,
        ix + 11.0,
        iy - 11.0,
        ix - 11.0,
        iy + 11.0,
        ivory,
        3.0,
    );
    draw_line(pixmap, ix + 5.0, iy + 9.0, ix + 9.0, iy + 5.0, ivory, 2.0);
    draw_line(pixmap, ix - 5.0, iy + 9.0, ix - 9.0, iy + 5.0, ivory, 2.0);
}

fn draw_flag(pixmap: &mut Pixmap, ix: f32, iy: f32) {
    let green = argb(GREEN);
    draw_line(pixmap, ix - 7.0, iy - 13.0, ix - 7.0, iy + 13.0, green, 2.2);
    fill_poly(
        pixmap,
        &[
            (ix - 7.0, iy - 12.0),
            (ix + 11.0, iy - 7.0),
            (ix + 8.0, iy + 1.0),
            (ix - 7.0, iy - 3.0),
        ],
        green,
    );
}

fn draw_shield(pixmap: &mut Pixmap, ix: f32, iy: f32) {
    let ivory = argb(IVORY);
    stroke_poly(
        pixmap,
        &[
            (ix - 11.0, iy - 10.0),
            (ix + 11.0, iy - 10.0),
            (ix + 11.0, iy + 2.0),
            (ix, iy + 13.0),
            (ix - 11.0, iy + 2.0),
        ],
        ivory,
        2.2,
    );
    stroke_poly(
        pixmap,
        &[
            (ix - 6.0, iy - 6.0),
            (ix + 6.0, iy - 6.0),
            (ix + 6.0, iy + 1.0),
            (ix, iy + 8.0),
            (ix - 6.0, iy + 1.0),
        ],
        ivory,
        1.4,
    );
}

fn draw_fish_hook(pixmap: &mut Pixmap, ix: f32, iy: f32) {
    let ivory = argb(IVORY);
    if let Some(eye) = PathBuilder::from_circle(ix, iy - 8.5, 3.5) {
        stroke_path(pixmap, &eye, ivory, 2.4);
    }
    draw_line(pixmap, ix, iy - 5.0, ix, iy + 3.0, ivory, 2.4);
    let mut pb = PathBuilder::new();
    let acx = ix - 5.5;
    let acy = iy + 4.0;
    for step in 0..=12 {
        let a = (step as f32 / 12.0) * std::f32::consts::PI;
        let px = acx + 5.5 * a.cos();
        let py = acy + 7.0 * a.sin();
        if step == 0 {
            pb.move_to(px, py);
        } else {
            pb.line_to(px, py);
        }
    }
    if let Some(arc) = pb.finish() {
        stroke_path(pixmap, &arc, ivory, 2.4);
    }
    draw_line(pixmap, ix - 11.0, iy + 4.0, ix - 7.0, iy + 8.0, ivory, 2.4);
}

fn fill_path(pixmap: &mut Pixmap, path: &Path, color: Color) {
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    pixmap.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
}

fn stroke_path(pixmap: &mut Pixmap, path: &Path, color: Color, width: f32) {
    let mut paint = Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    pixmap.stroke_path(path, &paint, &stroke, Transform::identity(), None);
}

fn draw_line(pixmap: &mut Pixmap, x1: f32, y1: f32, x2: f32, y2: f32, color: Color, width: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(x1, y1);
    pb.line_to(x2, y2);
    if let Some(p) = pb.finish() {
        stroke_path(pixmap, &p, color, width);
    }
}

fn fill_poly(pixmap: &mut Pixmap, pts: &[(f32, f32)], color: Color) {
    let mut pb = PathBuilder::new();
    for (i, &(x, y)) in pts.iter().enumerate() {
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.close();
    if let Some(p) = pb.finish() {
        fill_path(pixmap, &p, color);
    }
}

fn stroke_poly(pixmap: &mut Pixmap, pts: &[(f32, f32)], color: Color, width: f32) {
    let mut pb = PathBuilder::new();
    for (i, &(x, y)) in pts.iter().enumerate() {
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.close();
    if let Some(p) = pb.finish() {
        stroke_path(pixmap, &p, color, width);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::slots_for_category;
    use crate::context::AppCategory;

    #[test]
    fn render_dial_produces_non_empty_380x380_pixmap() {
        let mut r = DialRenderer::new();
        let slots = slots_for_category(AppCategory::Browser);
        let p_idle = r.render_dial(-1, "Chrome", &slots, None);
        assert_eq!(p_idle.width(), GUI_SIZE);
        assert_eq!(p_idle.height(), GUI_SIZE);
        assert!(p_idle.data().iter().any(|&b| b != 0));

        let p_act = r.render_dial(2, "Chrome", &slots, None);
        assert_ne!(p_idle.data(), p_act.data());
    }

    #[test]
    fn cached_labels_follow_display_language_for_the_same_window() {
        let mut renderer = DialRenderer::new();
        let mut cache = PreBufferCache::new();
        let mut draw = |lang| {
            renderer.language = lang;
            cache.frame_for(&mut renderer, "firefox", "Firefox", AppCategory::Browser, None, 2).to_vec()
        };
        let korean = draw(neuzot_ui::UiLanguage::Ko);
        assert_ne!(korean, draw(neuzot_ui::UiLanguage::En));
        assert_eq!(korean, draw(neuzot_ui::UiLanguage::Ko));
    }

    #[test]
    fn prebuffer_cache_only_renders_requested_states() {
        let mut r = DialRenderer::new();
        let mut cache = PreBufferCache::new();
        let f_idle = cache
            .frame_for(&mut r, "chromium", "Chrome", AppCategory::Browser, None, -1)
            .to_vec();
        assert_eq!(cache.len(), 1);
        assert_eq!(f_idle.len(), FRAME_BYTES);

        let f_slot2 = cache
            .frame_for(&mut r, "chromium", "Chrome", AppCategory::Browser, None, 2)
            .to_vec();
        assert_eq!(cache.len(), 1);
        assert_ne!(f_idle, f_slot2);
        assert_eq!(
            cache
                .entries
                .values()
                .flatten()
                .filter(|f| !f.is_empty())
                .count(),
            2
        );
    }
}
