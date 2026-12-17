//! Reusable Liquid Glass popover list component using Rust's idiomatic
//! Trait + Default Method (Template Method) inheritance pattern.
//!
//! Concrete popovers (e.g. `Dropdown`, `EffortPopover`, `CommandPalettePopover`,
//! `DrawerMenuPopover`) implement [`PopoverList`] by providing [`PopoverList::anchor`]
//! and [`PopoverList::items`], and inherit automatic placement, boundary clamping,
//! Liquid Glass overlay rendering, Lucide check icons, hover highlights, and hitbox
//! registration via [`PopoverList::render`].

use crate::renderer::{CapsuleInstance, IconItem, TextAlign, TextItem};
use crate::theme::{self, Theme};
use crate::ui::{ClickAction, HitBox, TextMeasurer, UiFrame};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PopoverPlacement {
    /// Opens below the anchor when vertical space is sufficient; flips above otherwise.
    Auto,
    /// Always prefers opening above the anchor (clamped to drawer bounds).
    Above,
    /// Centered above the trigger, constrained to the content column.
    Dropdown { left: f32, right: f32 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopoverAnchor {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl PopoverAnchor {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopoverSpec {
    pub anchor_x: f32,
    pub anchor_y: f32,
    pub anchor_w: f32,
    pub anchor_h: f32,
    pub min_w: f32,
    pub max_w: f32,
    pub placement: PopoverPlacement,
    pub bounds_w: f32,
    pub bounds_h: f32,
    pub scale: f32,
    pub font_size: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopoverRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub placed_below: bool,
}

#[derive(Debug, Clone)]
pub struct PopoverItem {
    pub label: String,
    pub subtitle: Option<String>,
    pub icon: Option<&'static str>,
    pub selected: bool,
    pub accent: bool,
    pub danger: bool,
    pub muted: bool,
    pub action: ClickAction,
}

impl PopoverItem {
    pub fn new(label: impl Into<String>, action: ClickAction) -> Self {
        Self {
            label: label.into(),
            subtitle: None,
            icon: None,
            selected: false,
            accent: false,
            danger: false,
            muted: false,
            action,
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn accent(mut self, accent: bool) -> Self {
        self.accent = accent;
        self
    }

    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }

    pub fn muted(mut self, muted: bool) -> Self {
        self.muted = muted;
        self
    }
}

pub struct PopoverRenderCtx<'a> {
    pub progress: f32,
    pub interactive: bool,
    pub theme: &'a Theme,
    pub scale: f32,
    pub ui: f32,
    pub bounds_w: f32,
    pub bounds_h: f32,
    pub hovered_action: Option<ClickAction>,
    pub anim_hover_t: f32,
    pub overlay_capsules: &'a mut Vec<CapsuleInstance>,
    pub overlay_icons: &'a mut Vec<IconItem>,
    pub overlay_texts: &'a mut Vec<TextItem>,
    pub hitboxes: &'a mut Vec<HitBox>,
}

/// Pure geometry solver for popover placement and drawer-bounds clamping.
pub fn compute_popover_rect(spec: &PopoverSpec, content_w: f32, content_h: f32) -> PopoverRect {
    let s = spec.scale.max(1.0);
    let margin = 8.0 * s;
    if let PopoverPlacement::Dropdown { left, right } = spec.placement {
        let available = (right - left).max(0.0);
        let w = content_w.max(spec.anchor_w).min(available);
        let center = spec.anchor_x + spec.anchor_w * 0.5;
        let bottom = spec.anchor_y - 4.0 * s;
        let h = content_h.min((bottom - margin).max(0.0));
        return PopoverRect {
            x: (center - w * 0.5).clamp(left, (right - w).max(left)),
            y: bottom - h,
            w,
            h,
            placed_below: false,
        };
    }
    let gap = 6.0 * s;

    let max_allowed_w = (spec.bounds_w - margin * 2.0).max(40.0 * s);
    let min_w = spec.min_w.min(max_allowed_w);
    let max_w = spec.max_w.max(min_w).min(max_allowed_w);
    let w = content_w.clamp(min_w, max_w);

    let max_allowed_h = (spec.bounds_h - margin * 2.0).max(32.0 * s);
    let h = content_h.clamp(24.0 * s, max_allowed_h);

    let max_x = (spec.bounds_w - margin - w).max(margin);
    let x = spec.anchor_x.clamp(margin, max_x);

    let space_below = spec.bounds_h - margin - (spec.anchor_y + spec.anchor_h + gap);
    let space_above = (spec.anchor_y - gap) - margin;

    let placed_below = match spec.placement {
        PopoverPlacement::Above | PopoverPlacement::Dropdown { .. } => false,
        PopoverPlacement::Auto => {
            if space_below >= h {
                true
            } else if space_above >= h {
                false
            } else {
                space_below >= space_above
            }
        }
    };

    let raw_y = if placed_below {
        spec.anchor_y + spec.anchor_h + gap
    } else {
        spec.anchor_y - gap - h
    };
    let max_y = (spec.bounds_h - margin - h).max(margin);
    let y = raw_y.clamp(margin, max_y);

    PopoverRect {
        x,
        y,
        w,
        h,
        placed_below,
    }
}

fn estimate_content_width(items: &[PopoverItem], font_size: f32, scale: f32) -> f32 {
    let has_icon = items.iter().any(|it| it.icon.is_some());
    let has_selected = items.iter().any(|it| it.selected);
    let has_accent_dot = items.iter().any(|it| it.accent && it.icon.is_none());
    let lead_extra = if has_icon {
        22.0 * scale
    } else if has_accent_dot {
        14.0 * scale
    } else {
        0.0
    };
    let trail_extra = if has_selected { 22.0 * scale } else { 0.0 };
    let pad_x = 28.0 * scale;

    items
        .iter()
        .map(|it| {
            let label_w = (it.label.chars().count() as f32) * font_size * 0.62;
            let sub_w = it
                .subtitle
                .as_ref()
                .map(|sub| (sub.chars().count() as f32) * font_size * 0.54 + 18.0 * scale)
                .unwrap_or(0.0);
            pad_x + lead_extra + label_w + sub_w + trail_extra
        })
        .fold(0.0_f32, f32::max)
}

fn scale_alpha(c: glyphon::Color, factor: f32) -> glyphon::Color {
    let [r, g, b, a] = c.as_rgba();
    glyphon::Color::rgba(r, g, b, ((a as f32) * factor.clamp(0.0, 1.0)).round() as u8)
}

/// Menu triggers and rows use the same tint, corner radius and hover strength.
impl UiFrame<'_> {
    pub(super) fn menu_highlight(
        &mut self,
        [x, y, w, h]: [f32; 4],
        action: ClickAction,
        selected: bool,
        focused: bool,
        opacity: f32,
    ) {
        let hover = self.hover_factor(action, focused);
        if !selected && hover == 0.0 {
            return;
        }
        let mut fill = if selected {
            self.theme.accent
        } else if self.theme.is_light > 0.5 {
            [0.0; 4]
        } else {
            [1.0; 4]
        };
        let light = self.theme.is_light > 0.5;
        let selected_alpha = if light { 0.14 } else { 0.075 };
        let hover_alpha = if light { 0.08 } else { 0.028 };
        fill[3] = opacity * (if selected { selected_alpha } else { 0.0 } + hover_alpha * hover);
        self.surface(x, y, w, h, self.radius_sm, 0.0, fill, [0.0; 4], 0.0, 0.0);
    }

    pub(super) fn menu_button(
        &mut self,
        [x, y, w, h]: [f32; 4],
        action: ClickAction,
        label: &str,
        font_size: f32,
        open: bool,
    ) {
        self.menu_highlight([x, y, w, h], action, open, false, 1.0);
        self.texts.push(TextItem {
            spans: Vec::new(),
            text: label.to_owned(),
            left: x,
            top: y + (h - font_size * 1.25) * 0.5,
            width: w,
            height: h,
            font_size,
            color: if open { self.theme.text_accent } else { self.theme.text_primary },
            bold: false,
            align: TextAlign::Center,
            clip_y: None,
        });
        self.hitbox_px(x, y, w, h, action);
    }
}

pub(super) fn fit_label(text: &str, width: f32, font_size: f32) -> String {
    let mut room = width / font_size;
    let mut label = String::new();
    for c in text.chars() {
        room -= if c.is_ascii() { 0.68 } else { 1.05 };
        if room < 1.0 {
            label.push('…');
            break;
        }
        label.push(if c.is_control() { ' ' } else { c });
    }
    label
}

/// A single anchor drives the label, hit target, chevron and menu geometry.
pub(super) struct Dropdown {
    pub anchor: PopoverAnchor,
    pub action: ClickAction,
    pub open: bool,
    pub primary: bool,
    pub fit_content: bool,
}

impl Dropdown {
    pub fn draw(
        &mut self,
        frame: &mut UiFrame<'_>,
        measurer: &mut dyn TextMeasurer,
        label: &str,
        font_size: f32,
        gap: f32,
    ) {
        let fs = font_size.min(self.anchor.w / 5.8).max(9.0 * frame.scale);
        let (advance, _) = measurer.measure_cursor_offset(
            label, label.len(), 100_000.0, self.anchor.h, fs,
        );
        if self.fit_content {
            // Keep the hitbox, highlight and open menu centered on the original slot.
            let padding = 10.0 * frame.scale;
            let preferred = (advance.ceil() + gap + fs + 2.0 * padding).max(5.8 * fs);
            let width = preferred.min(self.anchor.w);
            self.anchor.x += (self.anchor.w - width) * 0.5;
            self.anchor.w = width;
        }
        let PopoverAnchor { x, y, w, h } = self.anchor;
        let room = (w - fs - gap).max(0.0);
        frame.menu_highlight([x, y, w, h], self.action, self.open, false, 1.0);
        let fg = if self.open {
            frame.theme.text_accent
        } else if self.primary || frame.is_hovered(self.action) {
            frame.theme.text_primary
        } else {
            frame.theme.text_secondary
        };
        let text = if advance <= room { label.to_owned() } else { fit_label(label, room, fs) };
        let text_w = (advance.ceil() + gap).min(w - fs);
        let left = x + (w - text_w - fs) * 0.5;
        frame.texts.push(TextItem {
            spans: Vec::new(), text, left, top: y + (h - fs * 1.25) * 0.5,
            width: text_w, height: h, font_size: fs, color: fg, bold: false,
            align: TextAlign::Center, clip_y: None,
        });
        let icon = if self.open { "chevron-up" } else { "chevron-down" };
        frame.lucide_icon(icon, fg, left + text_w, y + (h - fs) * 0.5, fs);
        frame.hitbox_px(x, y, w, h, self.action);
    }
}

/// Base trait for all dropdown / popover lists (Template Method pattern).
pub trait PopoverList {
    /// Physical pixel rectangle of the triggering anchor widget.
    fn anchor(&self) -> PopoverAnchor;

    /// Ordered items displayed inside the popover.
    fn items(&self) -> Vec<PopoverItem>;

    /// Vertical placement strategy (defaults to `PopoverPlacement::Auto`).
    fn placement(&self) -> PopoverPlacement {
        PopoverPlacement::Auto
    }

    /// `(min_width, max_width)` in physical pixels.
    fn width_bounds(&self, scale: f32) -> (f32, f32) {
        (148.0 * scale, 320.0 * scale)
    }

    /// Optional keyboard-focused row index to highlight alongside mouse hover.
    fn active_row_hint(&self) -> Option<usize> {
        None
    }

    fn truncated_label(
        &self, item: &PopoverItem, width: f32, font_size: f32, _measurer: &mut dyn TextMeasurer,
    ) -> String {
        fit_label(&item.label, width, font_size)
    }

    /// Template method: solves placement, draws the Liquid Glass overlay card,
    /// icons, labels, subtitles, hover/selection highlights, and registers hitboxes.
    fn render(&self, ctx: &mut PopoverRenderCtx<'_>) -> Option<PopoverRect> {
        self.render_measured(ctx, None)
    }

    fn render_measured(
        &self,
        ctx: &mut PopoverRenderCtx<'_>,
        mut measurer: Option<&mut dyn TextMeasurer>,
    ) -> Option<PopoverRect> {
        let raw_t = ctx.progress.clamp(0.0, 1.0);
        if raw_t <= 0.01 {
            return None;
        }
        let items = self.items();
        if items.is_empty() {
            return None;
        }

        let s = ctx.scale.max(1.0);
        let ui = ctx.ui;
        let ease = 1.0 - (1.0 - raw_t).powi(3);
        let pad = 4.0 * s;
        let row_h = (32.0 * s).max(26.0 * s * ui);
        let font_size = neuzot_ui::shell::ShellMetrics::new(s, ui, ctx.theme.is_light > 0.5).label;
        let (min_w, max_w) = self.width_bounds(s);
        let anchor = self.anchor();

        let full_h = pad * 2.0 + (items.len() as f32) * row_h;
        let check_sz = (font_size * 1.05).clamp(11.5 * s, 15.0 * s);
        let inset = 10.0 * s;
        let right_reserve = if items.iter().any(|item| item.selected) {
            inset + check_sz + 6.0 * s
        } else {
            inset
        };
        let mut advances = Vec::new();
        let content_w = if let Some(measurer) = measurer.as_deref_mut() {
            advances.extend(items.iter().map(|item| {
                measurer.measure_cursor_offset(
                    &item.label, item.label.len(), 100_000.0, row_h, font_size,
                ).0
            }));
            let widest = advances.iter().copied().fold(0.0_f32, f32::max);
            widest.ceil() + 2.0 * pad + inset + right_reserve
        } else {
            estimate_content_width(&items, font_size, s)
        };
        let spec = PopoverSpec {
            anchor_x: anchor.x,
            anchor_y: anchor.y,
            anchor_w: anchor.w,
            anchor_h: anchor.h,
            min_w,
            max_w,
            placement: self.placement(),
            bounds_w: ctx.bounds_w,
            bounds_h: ctx.bounds_h,
            scale: s,
            font_size,
        };
        let target_rect = compute_popover_rect(&spec, content_w, full_h);

        let cur_h = target_rect.h;
        let direction = if target_rect.placed_below { -1.0 } else { 1.0 };
        let slide_y = direction * (1.0 - ease) * 4.0 * s;
        let pop_x = target_rect.x;
        let pop_y = target_rect.y + slide_y;
        let pop_w = target_rect.w;

        let th = ctx.theme;
        let is_light = th.is_light > 0.5;
        let accent = th.accent;
        let mut frame = UiFrame::new(s, th, ctx.hovered_action).with_hover_t(ctx.anim_hover_t);

        // Near-opaque Liquid Glass popup surface so underlying drawer text never bleeds through.
        let pop_bg = if matches!(spec.placement, PopoverPlacement::Dropdown { .. }) {
            let mut bg = th.bg_elevated;
            bg[3] = ease;
            bg
        } else if is_light {
            theme::srgb_hex_to_linear(0xF7, 0xF8, 0xFA, 0.995 * ease)
        } else {
            theme::srgb_hex_to_linear(0x14, 0x17, 0x1E, 0.995 * ease)
        };
        let mut pop_border = th.hairline_border;
        pop_border[3] *= ease;
        // Match the sidebar backing so text underneath cannot bleed through the tint.
        frame.surface(pop_x + s, pop_y + s, pop_w - 2.0 * s, cur_h - 2.0 * s,
            frame.radius_md - s, 0.0, pop_bg, [0.0; 4], 0.0, 0.0);
        frame.surface(pop_x, pop_y, pop_w, cur_h, frame.radius_md, frame.border_w,
            pop_bg, pop_border, 0.0, 0.0);

        let interactive = ctx.interactive;
        if interactive {
            // Absorb clicks/hovers on card padding so elements behind the popover don't trigger.
            frame.hitbox_px(pop_x, pop_y, pop_w, cur_h, ClickAction::ModalCard);
        }

        let any_icon = items.iter().any(|it| it.icon.is_some());
        let any_accent_dot = !any_icon && items.iter().any(|it| it.accent);
        let pointer_on_row = items.iter().any(|item| {
            item.action != ClickAction::ModalCard && Some(item.action) == ctx.hovered_action
        });
        let active_hint = self.active_row_hint().filter(|_| !pointer_on_row);
        let clip = Some([pop_y + 2.0 * s, pop_y + cur_h - 2.0 * s]);
        let icon_sz = (font_size * 1.12).clamp(12.0 * s, 16.0 * s);
        // Keep a full row and its hitbox together, even on a short display.
        let count = ((cur_h - 2.0 * pad) / row_h + 0.001).floor() as usize;
        let focus = self.active_row_hint().or_else(|| items.iter().position(|it| it.selected));
        let first = (focus.unwrap_or(0) + 1).saturating_sub(count);
        for (idx, item) in items.iter().enumerate().skip(first).take(count) {
            let iy = pop_y + pad + ((idx - first) as f32) * row_h;
            let ix = pop_x + pad;
            let iw = (pop_w - pad * 2.0).max(20.0 * s);

            let focused = active_hint == Some(idx);
            if item.action != ClickAction::ModalCard || (focused && !item.muted) {
                frame.menu_highlight(
                    [ix, iy + s, iw, row_h - 2.0 * s],
                    item.action, item.selected, focused, ease,
                );
            }
            let base_fg = if item.danger {
                th.text_danger
            } else if item.selected {
                th.text_accent
            } else if item.muted {
                th.text_secondary
            } else {
                th.text_primary
            };
            let fg = scale_alpha(base_fg, ease);

            let mut text_x = ix + inset;
            if let Some(icon_name) = item.icon {
                frame.lucide_icon(
                    icon_name,
                    fg,
                    text_x,
                    iy + (row_h - icon_sz) * 0.5,
                    icon_sz,
                );
                text_x += icon_sz + 8.0 * s;
            } else if any_icon {
                text_x += icon_sz + 8.0 * s;
            } else if any_accent_dot {
                if item.accent || item.selected {
                    let dot_sz = 5.0 * s;
                    let dot_col = if item.selected {
                        [accent[0], accent[1], accent[2], ease]
                    } else {
                        [accent[0], accent[1], accent[2], 0.48 * ease]
                    };
                    frame.surface(
                        text_x + 1.0 * s,
                        iy + (row_h - dot_sz) * 0.5,
                        dot_sz,
                        dot_sz,
                        dot_sz * 0.5,
                        0.0,
                        dot_col,
                        [0.0; 4],
                        0.0,
                        0.0,
                    );
                }
                text_x += 13.0 * s;
            }

            let content_right = ix + iw - right_reserve;
            let avail_text_w = (content_right - text_x).max(24.0 * s);

            if let Some(ref sub) = item.subtitle {
                let sub_fs = font_size * 0.88;
                let label_w = (avail_text_w * 0.56).max(24.0 * s);
                let sub_x = text_x + label_w + 6.0 * s;
                let sub_w = (content_right - sub_x).max(16.0 * s);
                frame.texts.push(TextItem {
                    spans: Vec::new(),
                    text: item.label.clone(),
                    left: text_x,
                    top: iy + (row_h - font_size * 1.25) * 0.5,
                    width: label_w,
                    height: row_h,
                    font_size,
                    color: fg,
                    bold: false,
                    align: TextAlign::Left,
                    clip_y: clip,
                });
                frame.texts.push(TextItem {
                    spans: Vec::new(),
                    text: sub.clone(),
                    left: sub_x,
                    top: iy + (row_h - sub_fs * 1.25) * 0.5,
                    width: sub_w,
                    height: row_h,
                    font_size: sub_fs,
                    color: scale_alpha(th.text_secondary, ease),
                    bold: false,
                    align: TextAlign::Left,
                    clip_y: clip,
                });
            } else {
                frame.texts.push(TextItem {
                    spans: Vec::new(),
                    text: if let Some(m) = measurer.as_deref_mut()
                        && advances[idx] > avail_text_w
                    {
                        self.truncated_label(item, avail_text_w, font_size, m)
                    } else {
                        item.label.clone()
                    },
                    left: text_x,
                    top: iy + (row_h - font_size * 1.25) * 0.5,
                    width: avail_text_w,
                    height: row_h,
                    font_size,
                    color: fg,
                    bold: false,
                    align: TextAlign::Left,
                    clip_y: clip,
                });
            }

            if item.selected {
                let check_x = ix + iw - check_sz - inset;
                let check_y = iy + (row_h - check_sz) * 0.5;
                if check_y >= pop_y + 2.0 * s && check_y + check_sz <= pop_y + cur_h - 2.0 * s {
                    frame.lucide_icon(
                        "check",
                        scale_alpha(th.text_accent, ease),
                        check_x,
                        check_y,
                        check_sz,
                    );
                }
            }

            if interactive {
                frame.hitbox_px(ix, iy, iw, row_h, item.action);
            }
        }

        ctx.overlay_capsules.extend(frame.capsules);
        ctx.overlay_icons.extend(frame.icons);
        ctx.overlay_texts.extend(frame.texts);
        ctx.hitboxes.extend(frame.hitboxes);

        Some(PopoverRect {
            x: pop_x,
            y: pop_y,
            w: pop_w,
            h: cur_h,
            placed_below: target_rect.placed_below,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Theme, ThemeMode};

    #[test]
    fn dropdown_tracks_the_trigger_and_stays_in_the_content_column() {
        for scale in [1.0, 2.0] {
            let mut spec = PopoverSpec {
                anchor_x: 210.0 * scale, anchor_y: 600.0 * scale,
                anchor_w: 120.0 * scale, anchor_h: 32.0 * scale,
                min_w: 0.0, max_w: 440.0 * scale,
                placement: PopoverPlacement::Dropdown { left: 130.0 * scale, right: 430.0 * scale },
                bounds_w: 440.0 * scale, bounds_h: 680.0 * scale, scale, font_size: 13.0 * scale,
            };
            for width in [70.0_f32, 180.0] {
                let r = compute_popover_rect(&spec, width * scale, 140.0 * scale);
                assert_eq!(r.w, width.max(120.0) * scale);
                assert_eq!(r.x + r.w * 0.5, 270.0 * scale);
                assert_eq!(r.y + r.h, spec.anchor_y - 4.0 * scale);
            }
            spec.anchor_x = 130.0 * scale;
            assert_eq!(compute_popover_rect(&spec, 180.0 * scale, 120.0).x, spec.anchor_x);
            spec.anchor_x = 310.0 * scale;
            let r = compute_popover_rect(&spec, 500.0 * scale, 900.0 * scale);
            assert_eq!(r.x + r.w, 430.0 * scale);
            assert_eq!(r.y, 8.0 * scale);
        }
    }

    #[test]
    fn auto_places_below_when_space_is_sufficient() {
        let spec = PopoverSpec {
            anchor_x: 80.0,
            anchor_y: 300.0,
            anchor_w: 110.0,
            anchor_h: 28.0,
            min_w: 150.0,
            max_w: 240.0,
            placement: PopoverPlacement::Auto,
            bounds_w: 500.0,
            bounds_h: 900.0,
            scale: 1.0,
            font_size: 12.0,
        };
        let r = compute_popover_rect(&spec, 180.0, 210.0);
        assert!(r.placed_below);
        assert_eq!(r.x, 80.0);
        assert_eq!(r.y, 300.0 + 28.0 + 6.0);
        assert_eq!(r.w, 180.0);
        assert_eq!(r.h, 210.0);
    }

    #[test]
    fn auto_flips_above_when_bottom_space_is_insufficient() {
        let spec = PopoverSpec {
            anchor_x: 80.0,
            anchor_y: 820.0,
            anchor_w: 110.0,
            anchor_h: 28.0,
            min_w: 150.0,
            max_w: 240.0,
            placement: PopoverPlacement::Auto,
            bounds_w: 500.0,
            bounds_h: 900.0,
            scale: 1.0,
            font_size: 12.0,
        };
        let r = compute_popover_rect(&spec, 180.0, 210.0);
        assert!(!r.placed_below);
        assert_eq!(r.y, 820.0 - 6.0 - 210.0);
    }

    #[test]
    fn clamps_horizontally_and_vertically_within_drawer_bounds() {
        // Near right edge
        let right_spec = PopoverSpec {
            anchor_x: 420.0,
            anchor_y: 200.0,
            anchor_w: 60.0,
            anchor_h: 28.0,
            min_w: 180.0,
            max_w: 240.0,
            placement: PopoverPlacement::Auto,
            bounds_w: 500.0,
            bounds_h: 900.0,
            scale: 1.0,
            font_size: 12.0,
        };
        let rr = compute_popover_rect(&right_spec, 200.0, 150.0);
        assert!(rr.x + rr.w <= 500.0 - 8.0 + 0.001);
        assert!(rr.x >= 8.0);

        // Near left edge
        let left_spec = PopoverSpec {
            anchor_x: -20.0,
            anchor_y: 12.0,
            anchor_w: 60.0,
            anchor_h: 28.0,
            min_w: 180.0,
            max_w: 240.0,
            placement: PopoverPlacement::Above,
            bounds_w: 500.0,
            bounds_h: 900.0,
            scale: 1.0,
            font_size: 12.0,
        };
        let lr = compute_popover_rect(&left_spec, 180.0, 150.0);
        assert_eq!(lr.x, 8.0);
        assert_eq!(lr.y, 8.0);
    }

    struct DummyPopover;

    impl PopoverList for DummyPopover {
        fn anchor(&self) -> PopoverAnchor {
            PopoverAnchor::new(40.0, 120.0, 100.0, 28.0)
        }

        fn items(&self) -> Vec<PopoverItem> {
            vec![
                PopoverItem::new("Alpha", ClickAction::AiSelectModel(0))
                    .icon("sparkles")
                    .selected(true),
                PopoverItem::new("Beta", ClickAction::AiSelectModel(1)).danger(true),
            ]
        }
    }

    #[test]
    fn trait_template_method_renders_overlay_and_hitboxes() {
        let theme = Theme::from_mode(ThemeMode::Dark);
        let mut capsules = Vec::new();
        let mut icons = Vec::new();
        let mut texts = Vec::new();
        let mut hitboxes = Vec::new();

        let mut ctx = PopoverRenderCtx {
            progress: 1.0,
            interactive: true,
            theme: &theme,
            scale: 1.0,
            ui: 1.0,
            bounds_w: 440.0,
            bounds_h: 900.0,
            hovered_action: None,
            anim_hover_t: 0.0,
            overlay_capsules: &mut capsules,
            overlay_icons: &mut icons,
            overlay_texts: &mut texts,
            hitboxes: &mut hitboxes,
        };

        let rect = DummyPopover.render(&mut ctx).expect("popover should render");
        assert!(rect.placed_below);
        assert_eq!(rect.h, 2.0 * 32.0 + 8.0);
        assert_eq!(capsules[1].params[..2], [10.0, 1.0]);
        assert_eq!(capsules[2].params[0], 6.0);
        assert_eq!(hitboxes[1].h, 32.0);
        assert_eq!(texts.len(), 2);
        // Leading Lucide "sparkles" icon + trailing Lucide "check" icon on selected item
        assert_eq!(icons.len(), 2);
        assert!(hitboxes.iter().any(|h| h.action == ClickAction::ModalCard));
        assert!(hitboxes.iter().any(|h| h.action == ClickAction::AiSelectModel(0)));
        assert!(hitboxes.iter().any(|h| h.action == ClickAction::AiSelectModel(1)));
    }
}
