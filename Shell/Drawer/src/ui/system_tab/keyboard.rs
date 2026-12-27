use crate::cheatsheet::KeybindSection;
use crate::renderer::{TextAlign, TextItem};
use neuzot_keyboard::{KbdKeymapData, PhysicalKey};
use crate::state::scrollbar::{ScrollBar, ScrollTarget};
use crate::theme::Theme;
use crate::ui::popover::PopoverAnchor;
use crate::ui::{ClickAction, UiFrame};

// Prefer the original chord. On narrow rows remove separator padding
// before adjusting its size. Never truncate the key that distinguishes it.
fn keycap(combo: &str, available: f32, font: f32, scale: f32) -> (String, f32, f32) {
    let units = |label: &str| {
        label
            .chars()
            .map(|ch| if ch.is_ascii() { 0.62 } else { 1.0 })
            .sum::<f32>()
            .max(1.0)
    };
    let pad = 14.0 * scale;
    let label = if units(combo) * font + pad <= available {
        combo.to_owned()
    } else {
        combo.replace(" + ", "+")
    };
    let size = font.min((available - pad).max(1.0) / units(&label));
    let width = (units(&label) * size + pad).max(38.0 * scale).min(available);
    (label, size, width)
}

struct ClipCtx {
    top: f32,
    bottom: f32,
}

impl ClipCtx {
    fn intersects(&self, y: f32, h: f32) -> bool {
        y + h > self.top && y < self.bottom
    }

    fn clamp_rect(&self, y: f32, h: f32) -> Option<(f32, f32)> {
        let ct = y.max(self.top);
        let cb = (y + h).min(self.bottom);
        if cb > ct { Some((ct, cb - ct)) } else { None }
    }
}

pub(crate) struct SearchCtx<'a> {
    pub raw_text: &'a str,
    pub cursor_byte: usize,
    pub ime_preedit: &'a str,
    pub focused: bool,
    pub cursor_vis: bool,
    pub cursor_bar_col: [f32; 4],
    pub measurer: &'a mut dyn crate::renderer::TextMeasurer,
    pub active_input_box: &'a mut Option<(f32, f32, f32, f32, f32)>,
    pub desired_ime_rect: &'a mut Option<[f32; 4]>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw(
    ui_frame: &mut UiFrame<'_>,
    theme: &Theme,
    ui_cfg: &crate::config::UiConfig,
    kbd_keymap: &KbdKeymapData,
    kbd_layer: usize,
    kbd_menu_open: bool,
    cheatsheet_sections: &[KeybindSection],
    inspector: &crate::services::keyboard_mapping::Inspector,
    shortcuts: &crate::cheatsheet::ShortcutCache,
    search_ctx: SearchCtx<'_>,
    search_scroll: &mut f32,
    search_max_scroll: &mut f32,
    s: f32,
    ui: f32,
    body_x: f32,
    body_y: f32,
    avail_w: f32,
    body_h: f32,
    glass_card_bg: [f32; 4],
) -> Option<PopoverAnchor> {
    let lang = ui_cfg.language;
    let clip = ClipCtx {
        top: body_y,
        bottom: body_y + body_h,
    };
    let scroll = *search_scroll;
    let mut cur_y = 0.0_f32;
    let search_q_raw = if !search_ctx.ime_preedit.is_empty() {
        rice_input::format_input_text(
            search_ctx.raw_text,
            search_ctx.cursor_byte,
            search_ctx.ime_preedit,
        )
        .0
    } else {
        search_ctx.raw_text.to_string()
    };
    let query_is_empty = search_ctx.raw_text.is_empty() && search_ctx.ime_preedit.is_empty();
    let query_lower = search_q_raw.trim().to_lowercase();
    let is_searching = !query_lower.is_empty();
    let sec_fs = 11.5 * s * ui;

    let mut kbd_menu_anchor: Option<PopoverAnchor> = None;

    if !is_searching {
        // ── 1. 키보드 키맵 (레이어 탭 + 우측 기기 드롭다운 + 새로고침 아이콘) ──
        let kbd_hdr_sy = body_y + cur_y - scroll;
        let hdr_h = 26.0 * s * ui;
        let layer_count = kbd_keymap.layers.len();
        let active_layer_idx = if layer_count > 0 {
            kbd_layer.min(layer_count - 1)
        } else {
            0
        };

        let refresh_w = 26.0 * s * ui;
        let refresh_x = body_x + avail_w - refresh_w;
        if clip.intersects(kbd_hdr_sy, hdr_h) {
            if let Some(kb) = kbd_keymap.keyboards.iter().find(|k| k.active) {
                let dot = if kb.connected { "●" } else { "○" };
                let label = format!("{dot} {} ▾", kb.name);
                let width = ((label.chars().count() as f32 * 6.8) + 18.0).clamp(86.0, 146.0) * s * ui;
                let x = refresh_x - width - 4.0 * s;
                ui_frame.menu_button(
                    [x, kbd_hdr_sy, width, hdr_h],
                    ClickAction::ToggleKbdMenu,
                    &label,
                    10.5 * s * ui,
                    kbd_menu_open,
                );
                kbd_menu_anchor = Some(PopoverAnchor {
                    x,
                    y: kbd_hdr_sy,
                    w: width,
                    h: hdr_h,
                });
            }

            // 우측 끝: 배경 없는 새로고침 아이콘 (↻)
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: "↻".to_string(),
                left: refresh_x,
                top: kbd_hdr_sy + (hdr_h - 16.0 * s * ui * 1.15) * 0.5,
                width: refresh_w,
                height: hdr_h,
                font_size: 16.0 * s * ui,
                color: if ui_frame.hover_factor(ClickAction::RefreshKbdKeymap, false) > 0.1 {
                    theme.text_accent
                } else {
                    theme.text_secondary
                },
                bold: false,
                align: TextAlign::Center,
                clip_y: Some([clip.top, clip.bottom]),
            });
            ui_frame.hitbox_px(
                refresh_x,
                kbd_hdr_sy,
                refresh_w,
                hdr_h,
                ClickAction::RefreshKbdKeymap,
            );
        }
        cur_y += hdr_h + (6.0 * s);

        let km_cfg = &ui_cfg.keymap;
        let inner_pad = (km_cfg.margin_x.clamp(0.0, 200.0) * s).min(avail_w * 0.10);
        let inner_w = (avail_w - inner_pad * 2.0).max(1.);
        let active_rows = kbd_keymap
            .layers
            .get(active_layer_idx)
            .map(|layer| layer.rows.as_slice())
            .unwrap_or(&[]);
        let active_key_count = kbd_keymap
            .layers
            .get(active_layer_idx)
            .map(|layer| layer.keys.len())
            .unwrap_or(0);

        // Build unified physical key geometry (QMK/VIA JSON x/y/w/h or fallback from rows)
        let resolved_geom: Vec<PhysicalKey> =
            if !kbd_keymap.geometry.is_empty() && kbd_keymap.geometry.len() == active_key_count {
                kbd_keymap.geometry.clone()
            } else {
                let mut out = Vec::with_capacity(active_key_count);
                let split_u = (kbd_keymap.split_gap / 28.0).clamp(0.0, 1.2);
                for (r_idx, row) in active_rows.iter().enumerate() {
                    let Some(&first_slot) = row.slots.first() else {
                        continue;
                    };
                    let mut x = first_slot as f32;
                    let mut prev_slot = first_slot;
                    for (offset, &slot) in row.slots.iter().enumerate() {
                        if offset > 0 {
                            let skipped = slot.saturating_sub(prev_slot).saturating_sub(1);
                            x += skipped as f32 * split_u.max(0.5);
                        }
                        out.push(PhysicalKey {
                            x,
                            y: r_idx as f32,
                            w: 1.0,
                            h: 1.0,
                        });
                        x += 1.0;
                        prev_slot = slot;
                    }
                }
                out
            };

        let total_u_h = resolved_geom.iter().map(|k| k.y + k.h).fold(1.0_f32, f32::max);

        // Detect physical split boundary for split keyboards (GMK70, Corne v4, etc.)
        let split_bounds: Option<(f32, f32, f32, f32, f32)> = if kbd_keymap.split_gap > 0.0 {
            detect_split_halves(&resolved_geom)
        } else {
            None
        };

        let plate_pad = (km_cfg.plate_pad.clamp(2.0, 32.0) * s).min(inner_w * 0.045);
        let split_gap_px = if split_bounds.is_some() {
            (kbd_keymap.split_gap.max(18.0) * s).min(inner_w * 0.10)
        } else {
            0.0
        };
        let (unit_px, left_plate_w, right_plate_w, plate_w) =
            if let Some((_, l_min, l_max, r_min, r_max)) = split_bounds {
                let l_u = (l_max - l_min).max(1.0);
                let r_u = (r_max - r_min).max(1.0);
                let total_keys_u = l_u + r_u;
                let usable_w = (inner_w - plate_pad * 4.0 - split_gap_px).max(1.0);
                let u = (usable_w / total_keys_u).max(1.0);
                let lw = l_u * u + plate_pad * 2.0;
                let rw = r_u * u + plate_pad * 2.0;
                (u, lw, rw, lw + split_gap_px + rw)
            } else {
                let total_u_w = resolved_geom.iter().map(|k| k.x + k.w).fold(1.0_f32, f32::max);
                let usable_w = (inner_w - plate_pad * 2.0).max(1.0);
                let u = (usable_w / total_u_w).max(1.0);
                (u, inner_w, 0.0, inner_w)
            };
        let unit_y = unit_px * km_cfg.height_scale.clamp(0.6, 2.5);
        let board_h = total_u_h * unit_y;
        let plate_h = board_h + plate_pad * 2.0;

        let layer_bar_gap_top = km_cfg.layer_bar_top_gap.clamp(0.0, 240.0) * s;
        let layer_bar_h = if layer_count > 0 { 22.0 * s * ui } else { 0.0 };
        let note_fs = (10.5 * ui).max(10.0) * s;
        let note_h = note_fs * 1.5;
        let kbd_card_h = if layer_count > 0 {
            plate_h + layer_bar_gap_top + layer_bar_h
        } else {
            2.0 * note_h + 8.0 * s
        };
        let kbd_sy = body_y + cur_y - scroll;

        if clip.intersects(kbd_sy, kbd_card_h) {
            if layer_count > 0 {
                let plate_top = kbd_sy;
                let plate_left = body_x + inner_pad + (inner_w - plate_w) * 0.5;
                let right_plate_left = plate_left + left_plate_w + split_gap_px;
                let board_top = plate_top + plate_pad;
                let layer = &kbd_keymap.layers[active_layer_idx];
                let layer_keys = &layer.keys;

                // VIA screenshot-calibrated palette (hot-reloaded from ui.json keymap.*)
                use crate::theme::{parse_css_color, srgb_hex_to_linear};
                let parse_lin = |raw: &str, fb: (u8, u8, u8, f32)| -> [f32; 4] {
                    let (r, g, b, a) = parse_css_color(raw).unwrap_or(fb);
                    srgb_hex_to_linear(r, g, b, a)
                };
                let parse_txt = |raw: &str, fb: (u8, u8, u8)| -> glyphon::Color {
                    let (r, g, b, _) = parse_css_color(raw).unwrap_or((fb.0, fb.1, fb.2, 1.0));
                    glyphon::Color::rgb(r, g, b)
                };

                let plate_bg = parse_lin(&km_cfg.plate_color, (0x3A, 0x3A, 0x3C, 0.98));
                let bezel_r = km_cfg.bezel_radius.clamp(0.0, 24.0) * s;
                let plate_rim = srgb_hex_to_linear(0xA5, 0xA5, 0xA5, 0.16);
                let noise_param = -3.0 - km_cfg.noise_strength.clamp(0.0, 3.0);

                if split_bounds.is_some() {
                    // Two independent split halves (Left + Right), each with its own dark shadow & matte plate
                    ui_frame.perfect_dark_shadow(plate_left, plate_top, left_plate_w, plate_h, bezel_r, 0.22);
                    ui_frame.perfect_dark_shadow(
                        right_plate_left,
                        plate_top,
                        right_plate_w,
                        plate_h,
                        bezel_r,
                        0.22,
                    );
                    if let Some((rcy, rch)) = clip.clamp_rect(plate_top, plate_h) {
                        ui_frame.surface(
                            plate_left,
                            rcy,
                            left_plate_w,
                            rch,
                            bezel_r,
                            1.0 * s,
                            plate_bg,
                            plate_rim,
                            noise_param,
                            28.0 * s,
                        );
                        ui_frame.surface(
                            right_plate_left,
                            rcy,
                            right_plate_w,
                            rch,
                            bezel_r,
                            1.0 * s,
                            plate_bg,
                            plate_rim,
                            noise_param,
                            28.0 * s,
                        );
                    }
                } else {
                    // Single unibody keyboard housing
                    ui_frame.perfect_dark_shadow(plate_left, plate_top, plate_w, plate_h, bezel_r, 0.22);
                    if let Some((rcy, rch)) = clip.clamp_rect(plate_top, plate_h) {
                        ui_frame.surface(
                            plate_left,
                            rcy,
                            plate_w,
                            rch,
                            bezel_r,
                            1.0 * s,
                            plate_bg,
                            plate_rim,
                            noise_param,
                            28.0 * s,
                        );
                    }
                }

                // Warm charcoal sculpted keycap palette (hot-reloaded from ui.json)
                let alpha_skirt = parse_lin(&km_cfg.alpha_skirt, (0x28, 0x25, 0x25, 0.98));
                let alpha_top = parse_lin(&km_cfg.alpha_top, (0x3B, 0x37, 0x37, 0.98));
                let mod_skirt = parse_lin(&km_cfg.mod_skirt, (0x22, 0x20, 0x20, 0.98));
                let mod_top = parse_lin(&km_cfg.mod_top, (0x32, 0x2F, 0x2F, 0.98));
                let accent_skirt = parse_lin(&km_cfg.accent_skirt, (0xBA, 0x9D, 0x93, 0.98));
                let accent_top = parse_lin(&km_cfg.accent_top, (0xE8, 0xC4, 0xB8, 0.98));
                let empty_bg = srgb_hex_to_linear(0x1E, 0x1E, 0x1E, 0.38);
                let trns_bg = srgb_hex_to_linear(0x22, 0x22, 0x22, 0.58);
                let skirt_border = srgb_hex_to_linear(0x0E, 0x0E, 0x0E, 0.85);
                let top_bevel = srgb_hex_to_linear(0x4A, 0x4A, 0x4A, 0.38);
                let accent_bevel = srgb_hex_to_linear(0x66, 0x66, 0x66, 0.45);

                let legend_ivory = parse_txt(&km_cfg.legend_color, (212, 212, 212));
                let legend_mod = parse_txt(&km_cfg.legend_mod, (212, 212, 212));
                let legend_dark = parse_txt(&km_cfg.legend_accent, (212, 212, 212));
                let legend_trns = glyphon::Color::rgb(122, 122, 122);

                let cap_gap = (km_cfg.key_gap.clamp(0.0, 10.0) * s).min(unit_px * 0.14);
                let base_fs = (unit_px * 0.36).clamp(7.5 * s, 12.0 * s * ui);

                for (idx, geom) in resolved_geom.iter().enumerate() {
                    let Some(key) = layer_keys.get(idx) else {
                        break;
                    };
                    let label = key.label.as_str();

                    let kx = if let Some((split_x, l_min, _, r_min, _)) = split_bounds {
                        if geom.x < split_x {
                            plate_left + plate_pad + (geom.x - l_min) * unit_px + cap_gap * 0.5
                        } else {
                            right_plate_left + plate_pad + (geom.x - r_min) * unit_px + cap_gap * 0.5
                        }
                    } else {
                        plate_left + plate_pad + geom.x * unit_px + cap_gap * 0.5
                    };
                    let ky = board_top + geom.y * unit_y + cap_gap * 0.5;
                    let kw = (geom.w * unit_px - cap_gap).max(1.);
                    let kh = (geom.h * unit_y - cap_gap).max(1.);
                    if !clip.intersects(ky, kh) {
                        continue;
                    }

                    let action = ClickAction::InspectKbdKey(idx);
                    let selected = inspector.selected == Some(idx);
                    if let Some((y, h)) = clip.clamp_rect(ky, kh) {
                        ui_frame.hitbox_px(kx, y, kw, h, action);
                    }
                    let highlight = selected || ui_frame.is_hovered(action);
                    if highlight {
                        let pad = (1.5 * s).min(cap_gap * 0.5 + 0.5 * s);
                        if let Some((y, h)) = clip.clamp_rect(ky - pad, kh + pad * 2.) {
                            ui_frame.surface(
                                kx - pad,
                                y,
                                kw + pad * 2.,
                                h,
                                4. * s,
                                0.,
                                if selected { accent_top } else { accent_skirt },
                                [0.; 4],
                                0.,
                                0.,
                            );
                        }
                    }
                    if kbd_keymap.encoder == Some(idx) {
                        let knob_d = kw.min(kh);
                        let knob_x = kx + (kw - knob_d) * 0.5;
                        let knob_y = ky + (kh - knob_d) * 0.5;
                        let knob_ring = srgb_hex_to_linear(0x4E, 0x4E, 0x52, 0.98);
                        let knob_face = srgb_hex_to_linear(0x26, 0x26, 0x28, 0.98);
                        let knob_rim = srgb_hex_to_linear(0x88, 0x88, 0x8E, 0.55);
                        if clip.intersects(knob_y, knob_d) {
                            ui_frame.capsules.push(crate::renderer::CapsuleInstance {
                                rect: [knob_x - 2.4 * s, knob_y + 3.4 * s, knob_d, knob_d],
                                params: [knob_d * 0.5, 7.0 * s, -2.0, -0.5 * s],
                                bg_color: [0.0, 0.0, 0.0, 0.48],
                                border_color: [0.0; 4],
                                accent_color: [0.0; 4],
                            });
                        }
                        if let Some((rcy, rch)) = clip.clamp_rect(knob_y, knob_d) {
                            ui_frame.surface(
                                knob_x,
                                rcy,
                                knob_d,
                                rch,
                                knob_d * 0.5,
                                1.0 * s,
                                knob_ring,
                                skirt_border,
                                0.0,
                                0.0,
                            );
                        }
                        let inner_d = (knob_d - 4.0 * s).max(6.0 * s);
                        let inner_off = (knob_d - inner_d) * 0.5;
                        if let Some((rcy, rch)) = clip.clamp_rect(knob_y + inner_off, inner_d) {
                            ui_frame.surface(
                                knob_x + inner_off,
                                rcy,
                                inner_d,
                                rch,
                                inner_d * 0.5,
                                0.9 * s,
                                knob_face,
                                knob_rim,
                                0.0,
                                0.0,
                            );
                        }
                        continue;
                    }

                    let is_empty = label == "·";
                    let is_trns = label == "▽";
                    let is_accent = selected
                        || matches!(label, "Boot" | "TL↑" | "TL↓")
                        || label.starts_with("MO(")
                        || label.starts_with("TO(")
                        || label.starts_with("DF(")
                        || label.starts_with("TG(")
                        || label.starts_with("OSL(")
                        || label.starts_with("TT(")
                        || (label.starts_with('L')
                            && label.len() == 2
                            && label.as_bytes()[1].is_ascii_digit())
                        || label.contains("/L");
                    let is_mod = !is_accent
                        && (matches!(
                            label,
                            "Esc"
                                | "Ent"
                                | "Sft"
                                | "RSft"
                                | "Ctl"
                                | "RCtl"
                                | "Alt"
                                | "RAlt"
                                | "LGui"
                                | "RGui"
                                | "Tab"
                                | "Bsp"
                                | "Del"
                                | "Caps"
                                | "Spc"
                                | "Fn"
                                | "한영"
                                | "한영/Alt"
                                | "↑"
                                | "↓"
                                | "←"
                                | "→"
                                | "Hom"
                                | "End"
                                | "PgU"
                                | "PgD"
                                | "Ins"
                                | "PrtSc"
                                | "Mute"
                        ) || geom.w >= 1.25);

                    let outer_r = (km_cfg.key_radius.clamp(0.0, 14.0) * s)
                        .min(kw * 0.25)
                        .min(kh * 0.25);

                    if is_empty || is_trns {
                        if let Some((rcy, rch)) = clip.clamp_rect(ky, kh) {
                            ui_frame.surface(
                                kx,
                                rcy,
                                kw,
                                rch,
                                outer_r,
                                0.5 * s,
                                if is_empty { empty_bg } else { trns_bg },
                                skirt_border,
                                0.0,
                                0.0,
                            );
                        }
                        if is_trns {
                            ui_frame.texts.push(TextItem {
                                spans: Vec::new(),
                                text: label.to_string(),
                                left: kx,
                                top: ky + (kh - base_fs * 1.2) * 0.5,
                                width: kw,
                                height: kh,
                                font_size: base_fs * 0.9,
                                color: legend_trns,
                                bold: false,
                                align: TextAlign::Center,
                                clip_y: Some([clip.top, clip.bottom]),
                            });
                        }
                        continue;
                    }

                    let (skirt_col, top_col, bevel_col, fg_col) = if is_accent {
                        (accent_skirt, accent_top, accent_bevel, legend_dark)
                    } else if is_mod {
                        (mod_skirt, mod_top, top_bevel, legend_mod)
                    } else {
                        (alpha_skirt, alpha_top, top_bevel, legend_ivory)
                    };

                    // Layer 0: 2-layer exponential SDF drop shadow beneath each keycap (deep 3D lift)
                    if clip.intersects(ky, kh) {
                        ui_frame.capsules.push(crate::renderer::CapsuleInstance {
                            rect: [kx - 3.4 * s, ky + 4.8 * s, kw, kh],
                            params: [outer_r, 9.5 * s, -2.0, -0.8 * s],
                            bg_color: [0.0, 0.0, 0.0, 0.38],
                            border_color: [0.0; 4],
                            accent_color: [0.0; 4],
                        });
                        ui_frame.capsules.push(crate::renderer::CapsuleInstance {
                            rect: [kx - 1.3 * s, ky + 1.9 * s, kw, kh],
                            params: [outer_r, 3.4 * s, -2.0, -0.2 * s],
                            bg_color: [0.0, 0.0, 0.0, 0.56],
                            border_color: [0.0; 4],
                            accent_color: [0.0; 4],
                        });
                    }

                    // Layer 1: Keycap outer skirt (3D sidewall / bottom shadow)
                    if let Some((rcy, rch)) = clip.clamp_rect(ky, kh) {
                        ui_frame.surface(
                            kx,
                            rcy,
                            kw,
                            rch,
                            outer_r,
                            0.75 * s,
                            skirt_col,
                            skirt_border,
                            0.0,
                            0.0,
                        );
                    }

                    // Layer 2: Keycap sculpted top dish (asymmetric inset: thin top, thicker bottom)
                    let inset_x = (2.3 * s).min(kw * 0.15);
                    let inset_top = (1.1 * s).min(kh * 0.08);
                    let inset_bot = (3.8 * s).min(kh * 0.23);
                    let top_x = kx + inset_x;
                    let top_y = ky + inset_top;
                    let top_w = (kw - inset_x * 2.0).max(4.0 * s);
                    let top_h = (kh - inset_top - inset_bot).max(4.0 * s);
                    let inner_r = (3.0 * s).min(top_w * 0.22).min(top_h * 0.22);

                    if let Some((rcy, rch)) = clip.clamp_rect(top_y, top_h) {
                        ui_frame.surface(
                            top_x,
                            rcy,
                            top_w,
                            rch,
                            inner_r,
                            0.85 * s,
                            top_col,
                            bevel_col,
                            0.0,
                            0.0,
                        );
                    }

                    // Subtle homing bar on F and J keys (base layer)
                    if active_layer_idx == 0 && (label == "F" || label == "J") {
                        let bar_w = (top_w * 0.34).clamp(4.0 * s, 9.0 * s);
                        let bar_h = (1.3 * s).max(1.0);
                        let bar_x = top_x + (top_w - bar_w) * 0.5;
                        let bar_y = top_y + top_h - bar_h - (1.8 * s);
                        if let Some((rcy, rch)) = clip.clamp_rect(bar_y, bar_h) {
                            ui_frame.surface(
                                bar_x,
                                rcy,
                                bar_w,
                                rch,
                                bar_h * 0.5,
                                0.0,
                                [
                                    fg_col.r() as f32 / 255.0,
                                    fg_col.g() as f32 / 255.0,
                                    fg_col.b() as f32 / 255.0,
                                    0.45,
                                ],
                                [0.0; 4],
                                0.0,
                                0.0,
                            );
                        }
                    }

                    // Auto-fit legend font size inside keycap top surface
                    let char_count = label.chars().count().max(1) as f32;
                    let max_fs_for_width = (top_w - 2.0 * s) / (char_count * 0.62);
                    let key_fs = base_fs.min(max_fs_for_width).clamp(6.0 * s, base_fs);

                    ui_frame.texts.push(TextItem {
                        spans: Vec::new(),
                        text: label.to_string(),
                        left: top_x,
                        top: top_y + (top_h - key_fs * 1.22) * 0.5,
                        width: top_w,
                        height: top_h,
                        font_size: key_fs,
                        color: fg_col,
                        bold: is_accent || (char_count <= 2.0 && !is_mod),
                        align: TextAlign::Center,
                        clip_y: Some([clip.top, clip.bottom]),
                    });
                }

                // 키맵 뷰어 아래: 미니멀 숫자 레이어 전환 (0 1 2 3 ... 박스 없음, 가운데 정렬)
                let lb_y = plate_top + plate_h + layer_bar_gap_top;
                if clip.intersects(lb_y, layer_bar_h) {
                    let lb_w = 20.0 * s * ui;
                    let lb_gap = km_cfg.layer_bar_gap.clamp(0.0, 20.0) * s;
                    let lb_fs = km_cfg.layer_font_size.clamp(8.0, 20.0) * s * ui;
                    let total_lb_w =
                        (layer_count as f32) * lb_w + ((layer_count.saturating_sub(1)) as f32) * lb_gap;
                    let visual_center_x = if split_bounds.is_some() {
                        plate_left + left_plate_w + split_gap_px * 0.5
                    } else {
                        plate_left + plate_w * 0.5
                    };
                    let lb_start_x = visual_center_x - total_lb_w * 0.5;
                    for (idx, layer) in kbd_keymap.layers.iter().enumerate() {
                        let bx = lb_start_x + (idx as f32) * (lb_w + lb_gap);
                        let active = idx == active_layer_idx;
                        let act = ClickAction::SelectKbdLayer(idx);
                        let hovered = ui_frame.hover_factor(act, false) > 0.1;
                        ui_frame.texts.push(TextItem {
                            spans: Vec::new(),
                            text: layer.index.to_string(),
                            left: bx,
                            top: lb_y + (layer_bar_h - lb_fs * 1.25) * 0.5,
                            width: lb_w,
                            height: layer_bar_h,
                            font_size: lb_fs,
                            color: if active {
                                theme.text_accent
                            } else if hovered {
                                theme.text_primary
                            } else {
                                theme.text_secondary
                            },
                            bold: active,
                            align: TextAlign::Center,
                            clip_y: Some([clip.top, clip.bottom]),
                        });
                        if let Some((rcy, rch)) = clip.clamp_rect(lb_y, layer_bar_h) {
                            ui_frame.hitbox_px(bx, rcy, lb_w, rch, act);
                        }
                    }
                }
            } else {
                // The board's horizontal margin can exceed the entire warning
                // height. Give each line its own row and keep the filename visible.
                let note_w = avail_w - 8.0 * s;
                let message = lang.pick("키맵을 불러오지 못했습니다", "Could not load keymap");
                let path = kbd_keymap.keymap_path.to_string_lossy();
                let reversed = path.chars().rev().collect::<String>();
                let suffix = crate::ui::popover::fit_label(&reversed, note_w, note_fs)
                    .chars()
                    .rev()
                    .collect::<String>();
                for (row, text) in [message.to_owned(), suffix].into_iter().enumerate() {
                    let top = kbd_sy + 4.0 * s + row as f32 * note_h;
                    if let Some((y, height)) = clip.clamp_rect(top, note_h) {
                        ui_frame.texts.push(TextItem {
                            spans: Vec::new(),
                            text,
                            left: body_x + 4.0 * s,
                            top,
                            width: note_w,
                            height: note_h,
                            font_size: note_fs,
                            color: theme.text_secondary,
                            bold: false,
                            align: TextAlign::Left,
                            clip_y: Some([y, y + height]),
                        });
                    }
                }
            }
        }
        cur_y += kbd_card_h + 6. * s;
        cur_y += draw_inspector(
            ui_frame,
            theme,
            lang,
            inspector,
            kbd_keymap,
            active_layer_idx,
            shortcuts,
            [body_x, body_y + cur_y - scroll, avail_w],
            &clip,
            s,
            ui,
        );
        cur_y += km_cfg.margin_bottom.clamp(6.0, 80.0) * s;
    }

    // ── 2. 설정된 단축키 안내 (keybinds.json) + 인라인 검색 ──
    let filtered_sections: Vec<KeybindSection> = if !is_searching {
        cheatsheet_sections.to_vec()
    } else {
        let combo_query = query_lower.replace(char::is_whitespace, "");
        cheatsheet_sections
            .iter()
            .filter_map(|sec| {
                if sec.title.to_lowercase().contains(&query_lower) {
                    Some(sec.clone())
                } else {
                    let items: Vec<_> = sec
                        .items
                        .iter()
                        .filter(|it| {
                            let mut combo = it.combo.to_lowercase();
                            combo.retain(|ch| !ch.is_whitespace());
                            combo.contains(&combo_query) || it.desc.to_lowercase().contains(&query_lower)
                        })
                        .cloned()
                        .collect();
                    if items.is_empty() {
                        None
                    } else {
                        Some(KeybindSection {
                            title: sec.title.clone(),
                            items,
                        })
                    }
                }
            })
            .collect()
    };
    let total_matches: usize = filtered_sections.iter().map(|sec| sec.items.len()).sum();

    let sc_hdr_sy = body_y + cur_y - scroll;
    let search_h = 26.0 * s * ui;
    let search_fs = 11.0 * s * ui;
    let search_w = (avail_w * 0.54).clamp(150.0 * s, 260.0 * s);
    let search_x = body_x + avail_w - search_w;
    let count_w = 40.0 * s;
    let clr_w = if query_is_empty { 0.0 } else { 18.0 * s * ui };
    let search_text_left = search_x + (10.0 * s);
    let search_text_top = sc_hdr_sy + (search_h - search_fs * 1.25) * 0.5;
    let search_text_w = (search_w - count_w - clr_w - 18.0 * s).max(48.0 * s);

    *search_ctx.active_input_box = Some((
        search_text_left,
        search_text_top,
        search_text_w,
        search_h,
        search_fs,
    ));

    let (search_text, search_cursor_byte) = if query_is_empty {
        (lang.pick("단축키 검색...", "Search shortcuts…").to_string(), 0)
    } else {
        rice_input::format_input_text(
            search_ctx.raw_text,
            search_ctx.cursor_byte,
            search_ctx.ime_preedit,
        )
    };
    let (search_cx, search_cy) = if query_is_empty {
        (-2.0 * s, 0.0)
    } else {
        search_ctx.measurer.measure_cursor_offset(
            &search_text,
            search_cursor_byte,
            search_text_w,
            search_h,
            search_fs,
        )
    };
    *search_ctx.desired_ime_rect = Some([
        search_text_left + search_cx.max(0.0),
        search_text_top + search_cy,
        2.0 * s,
        search_fs * 1.25,
    ]);

    if clip.intersects(sc_hdr_sy, search_h) {
        let sc_title_w = (avail_w - search_w - (10.0 * s)).max(60.0 * s);
        ui_frame.texts.push(TextItem {
            spans: Vec::new(),
            text: truncate_to_width(lang.pick("단축키", "Shortcuts"), sc_title_w, sec_fs),
            left: body_x + (4.0 * s),
            top: sc_hdr_sy + (search_h - sec_fs * 1.25) * 0.5,
            width: sc_title_w,
            height: search_h,
            font_size: sec_fs,
            color: theme.text_accent,
            bold: true,
            align: TextAlign::Left,
            clip_y: Some([clip.top, clip.bottom]),
        });

        if let Some((rcy, rch)) = clip.clamp_rect(sc_hdr_sy, search_h) {
            ui_frame.surface(
                search_x,
                rcy,
                search_w,
                rch,
                search_h * 0.45,
                1.0 * s,
                glass_card_bg,
                theme.hairline_border,
                0.0,
                0.0,
            );
        }
        if search_ctx.focused && (search_ctx.cursor_vis || !search_ctx.ime_preedit.is_empty()) {
            let cy = search_text_top + search_cy + search_fs * 0.08;
            let ch = search_fs * 1.15;
            if let Some((rcy, rch)) = clip.clamp_rect(cy, ch) {
                ui_frame.surface(
                    search_text_left + search_cx,
                    rcy,
                    1.5 * s,
                    rch,
                    0.5 * s,
                    0.0,
                    search_ctx.cursor_bar_col,
                    search_ctx.cursor_bar_col,
                    0.0,
                    0.0,
                );
            }
        }
        ui_frame.texts.push(TextItem {
            spans: Vec::new(),
            text: search_text,
            left: search_text_left,
            top: search_text_top,
            width: search_text_w,
            height: search_h,
            font_size: search_fs,
            color: if query_is_empty {
                theme.text_secondary
            } else {
                theme.text_primary
            },
            bold: false,
            align: TextAlign::Left,
            clip_y: Some([clip.top, clip.bottom]),
        });
        if !query_is_empty {
            let clr_h = 18.0 * s * ui;
            let clr_x = search_x + search_w - count_w - clr_w - 4.0 * s;
            let clr_y = sc_hdr_sy + (search_h - clr_h) * 0.5;
            ui_frame.pill_button(
                clr_x,
                clr_y,
                clr_w,
                clr_h,
                "×",
                10.5 * s * ui,
                theme.text_secondary,
                false,
                false,
                true,
                ClickAction::ClearKbdSearch,
            );
        }
        ui_frame.texts.push(TextItem {
            spans: Vec::new(),
            text: total_matches.to_string(),
            left: search_x + search_w - count_w - 4.0 * s,
            top: sc_hdr_sy + (search_h - 10.0 * s * ui * 1.25) * 0.5,
            width: count_w,
            height: search_h,
            font_size: 10.0 * s * ui,
            color: theme.text_secondary,
            bold: false,
            align: TextAlign::Center,
            clip_y: Some([clip.top, clip.bottom]),
        });
    }
    cur_y += search_h + (8.0 * s);

    if filtered_sections.is_empty() {
        let empty_sy = body_y + cur_y - scroll;
        if clip.intersects(empty_sy, 24.0 * s * ui) {
            let empty_msg = if is_searching {
                format!(
                    "{} · {search_q_raw}",
                    lang.pick("해당하는 단축키가 없습니다", "No matching shortcuts")
                )
            } else {
                lang.pick(
                    "설정된 단축키가 없습니다 (~/Config/Input/Keyboard/keybinds.json).",
                    "No shortcuts configured (~/Config/Input/Keyboard/keybinds.json).",
                )
                .to_string()
            };
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: empty_msg,
                left: body_x + (4.0 * s),
                top: empty_sy,
                width: avail_w - (8.0 * s),
                height: 22.0 * s * ui,
                font_size: 11.0 * s * ui,
                color: theme.text_secondary,
                bold: false,
                align: TextAlign::Left,
                clip_y: Some([clip.top, clip.bottom]),
            });
        }
        cur_y += 28.0 * s * ui;
    } else {
        // 한글 기능 제목과 키맵 배지가 잘리지 않도록 860px 미만에서는 1열 카드로 넉넉하게 표시
        let cols = if avail_w >= 860.0 * s { 2usize } else { 1usize };
        let sc_gap = ui_cfg.system.shortcut_col_gap.clamp(0.0, 48.0) * s;
        let sc_col_w = if cols == 2 {
            (avail_w - sc_gap) * 0.5
        } else {
            avail_w
        };
        let mut col_y = [cur_y; 2];
        let sec_title_fs = 12.0 * s * ui;
        let desc_fs = 11.5 * s * ui;
        let combo_fs = 10.0 * s * ui;
        let header_block_h = 34.0 * s * ui;
        let item_step = ui_cfg.system.shortcut_row_step.clamp(28.0, 80.0) * s * ui;

        for sec in &filtered_sections {
            let col = if cols == 2 && col_y[1] < col_y[0] { 1 } else { 0 };
            let cx = body_x + (col as f32) * (sc_col_w + sc_gap);
            let cy_virtual = col_y[col];
            let card_h_sec = header_block_h + (sec.items.len() as f32) * item_step + (8.0 * s);
            let sy_sec = body_y + cy_virtual - scroll;
            let inner_x = cx + (12.0 * s);
            let inner_w = (sc_col_w - (24.0 * s)).max(60.0 * s);

            if clip.intersects(sy_sec, card_h_sec) {
                if clip.intersects(sy_sec + (9.0 * s), 20.0 * s * ui) {
                    ui_frame.texts.push(TextItem {
                        spans: Vec::new(),
                        text: truncate_to_width(&sec.title, inner_w, sec_title_fs),
                        left: inner_x,
                        top: sy_sec + (9.0 * s),
                        width: inner_w,
                        height: 20.0 * s * ui,
                        font_size: sec_title_fs,
                        color: theme.text_accent,
                        bold: true,
                        align: TextAlign::Left,
                        clip_y: Some([clip.top, clip.bottom]),
                    });
                }

                // 섹션 헤더 하단 구분선
                let hdr_div_y = sy_sec + header_block_h - (2.0 * s);
                if let Some((rcy, rch)) = clip.clamp_rect(hdr_div_y, 1.0 * s) {
                    ui_frame.surface(
                        inner_x,
                        rcy,
                        inner_w,
                        rch,
                        0.0,
                        0.0,
                        theme.hairline_border,
                        [0.0; 4],
                        0.0,
                        0.0,
                    );
                }

                let badge_h = 18.0 * s * ui;
                for (idx, item) in sec.items.iter().enumerate() {
                    let ry = sy_sec + header_block_h + (idx as f32) * item_step;
                    if !clip.intersects(ry, item_step) {
                        continue;
                    }

                    // 항목 간 미세 구분선
                    if idx > 0
                        && let Some((rcy, rch)) = clip.clamp_rect(ry, 1.0 * s)
                    {
                        ui_frame.surface(
                            inner_x,
                            rcy,
                            inner_w,
                            rch,
                            0.0,
                            0.0,
                            theme.hairline_border,
                            [0.0; 4],
                            0.0,
                            0.0,
                        );
                    }

                    // 1줄: 기능 (제목 — Bold, text_primary, 전체 너비)
                    let title_y = ry + (4.0 * s);
                    let title_h = 17.0 * s * ui;
                    ui_frame.texts.push(TextItem {
                        spans: Vec::new(),
                        text: truncate_to_width(&item.desc, inner_w, desc_fs),
                        left: inner_x,
                        top: title_y,
                        width: inner_w,
                        height: title_h,
                        font_size: desc_fs,
                        color: theme.text_primary,
                        bold: true,
                        align: TextAlign::Left,
                        clip_y: Some([clip.top, clip.bottom]),
                    });

                    // 2줄: 단축키
                    let badge_y = ry + (22.0 * s * ui);
                    let (combo_txt, combo_fs, badge_w) = keycap(&item.combo, inner_w, combo_fs, s);

                    if let Some((rcy, rch)) = clip.clamp_rect(badge_y, badge_h) {
                        ui_frame.surface(
                            inner_x,
                            rcy,
                            badge_w,
                            rch,
                            5.0 * s,
                            1.0 * s,
                            theme.bg_surface_high,
                            theme.hairline_border,
                            0.0,
                            0.0,
                        );
                    }
                    ui_frame.texts.push(TextItem {
                        spans: Vec::new(),
                        text: combo_txt,
                        left: inner_x,
                        top: badge_y + (badge_h - combo_fs * 1.2) * 0.5,
                        width: badge_w,
                        height: badge_h,
                        font_size: combo_fs,
                        color: glyphon::Color::rgb(212, 212, 212),
                        bold: true,
                        align: TextAlign::Center,
                        clip_y: Some([clip.top, clip.bottom]),
                    });
                }
            }
            col_y[col] += card_h_sec + (10.0 * s);
        }
        cur_y = if cols == 2 {
            col_y[0].max(col_y[1])
        } else {
            col_y[0]
        };
    }

    *search_max_scroll = (cur_y - body_h).max(0.0);
    if *search_scroll > *search_max_scroll {
        *search_scroll = *search_max_scroll;
    }

    if *search_max_scroll > 1.0 {
        let total = cur_y.max(1.0) as usize;
        let visible = body_h.max(1.0) as usize;
        let offset = *search_scroll as usize;
        ui_frame.scroll_indicator(
            body_x + avail_w + (12.0 * s),
            body_y,
            body_h,
            ScrollBar::new(
                ScrollTarget::System(crate::state::kbd_state::SystemSubTab::Keyboard),
                total.saturating_sub(visible),
                visible,
                offset,
            ),
        );
    }
    kbd_menu_anchor
}

/// Finds a clean vertical split gap in the middle 30%..70% of a keyboard layout.
/// Returns `(split_x, left_min_x, left_max_x, right_min_x, right_max_x)` in key units.
fn detect_split_halves(geom: &[PhysicalKey]) -> Option<(f32, f32, f32, f32, f32)> {
    if geom.len() < 4 {
        return None;
    }
    let min_x = geom.iter().map(|k| k.x).fold(f32::INFINITY, f32::min);
    let max_x = geom.iter().map(|k| k.x + k.w).fold(0.0_f32, f32::max);
    let span = max_x - min_x;
    if span <= 4.0 {
        return None;
    }
    let mid_lo = min_x + span * 0.30;
    let mid_hi = min_x + span * 0.70;

    // Collect candidate split points at the right edge of every key in the middle band
    let mut best: Option<(f32, f32, f32, f32, f32, f32)> = None; // (gap, split_x, l_min, l_max, r_min, r_max)
    for k in geom {
        let edge = k.x + k.w;
        if edge < mid_lo || edge > mid_hi {
            continue;
        }
        // Check if any key straddles `edge`
        if geom
            .iter()
            .any(|o| o.x < edge - 0.01 && (o.x + o.w) > edge + 0.01)
        {
            continue;
        }
        let mut l_min = f32::INFINITY;
        let mut l_max = 0.0_f32;
        let mut r_min = f32::INFINITY;
        let mut r_max = 0.0_f32;
        for o in geom {
            if o.x + o.w <= edge + 0.01 {
                l_min = l_min.min(o.x);
                l_max = l_max.max(o.x + o.w);
            } else {
                r_min = r_min.min(o.x);
                r_max = r_max.max(o.x + o.w);
            }
        }
        if l_min.is_finite() && r_min.is_finite() {
            let gap = r_min - l_max;
            if gap >= 0.15 {
                let split_x = (l_max + r_min) * 0.5;
                if best.is_none_or(|(bg, ..)| gap > bg) {
                    best = Some((gap, split_x, l_min, l_max, r_min, r_max));
                }
            }
        }
    }
    best.map(|(_, sx, lmin, lmax, rmin, rmax)| (sx, lmin, lmax, rmin, rmax))
}

fn truncate_to_width(s: &str, max_px: f32, font_size: f32) -> String {
    let mut width = 0.0_f32;
    let mut end_byte = 0usize;
    let avg_ascii = font_size * 0.56;
    let avg_wide = font_size * 0.96;
    for (idx, ch) in s.char_indices() {
        let cw = if ch.is_ascii() { avg_ascii } else { avg_wide };
        if width + cw > max_px {
            let trimmed: String = s[..end_byte].trim_end().to_string();
            return format!("{trimmed}…");
        }
        width += cw;
        end_byte = idx + ch.len_utf8();
    }
    s.to_string()
}

/// The three rows describe one candidate at a time, without issuing the action.
#[allow(clippy::too_many_arguments)]
fn draw_inspector(
    frame: &mut UiFrame<'_>,
    theme: &Theme,
    lang: crate::config::UiLanguage,
    inspector: &crate::services::keyboard_mapping::Inspector,
    map: &KbdKeymapData,
    layer: usize,
    shortcuts: &crate::cheatsheet::ShortcutCache,
    [x, y, w]: [f32; 3],
    clip: &ClipCtx,
    s: f32,
    ui: f32,
) -> f32 {
    let unit = s * ui;
    let pad = 9. * s;
    let head = 28. * unit;
    let narrow = w < 390. * unit;
    let row_h = if narrow { 42. } else { 36. } * unit;
    let height = head + 3. * row_h + 4. * s;
    let Some((top, h)) = clip.clamp_rect(y, height) else {
        return height;
    };
    frame.surface(
        x,
        top,
        w,
        h,
        9. * s,
        s,
        theme.bg_elevated,
        theme.hairline_border,
        0.,
        0.,
    );
    let metrics = neuzot_ui::shell::ShellMetrics::new(s, ui, theme.is_light > 0.5);
    let text = |frame: &mut UiFrame<'_>, value: &str, left, cy, width: f32, fs: f32, color, bold| {
        let h = fs * 1.35;
        if width <= 0. || !clip.intersects(cy - h / 2., h) {
            return;
        }
        frame.texts.push(TextItem {
            text: truncate_to_width(value, width, fs),
            left,
            top: cy - h / 2.,
            width,
            height: h,
            font_size: fs,
            color,
            bold,
            align: TextAlign::Left,
            spans: Vec::new(),
            clip_y: Some([clip.top, clip.bottom]),
        });
    };
    let count = inspector.routes.len();
    let nav = if count > 1 {
        (104. * unit).min(w - 6. * s)
    } else {
        0.
    };
    let header = if map.layers.is_empty() {
        lang.pick("키보드 설정", "Keyboard settings")
    } else if inspector.selected.is_some() {
        lang.pick("키 경로 · 설정 기준", "Configured routes")
    } else {
        lang.pick("키를 선택해 경로 보기", "Select a key to inspect its routes")
    };
    text(
        frame,
        header,
        x + pad,
        y + head / 2.,
        w - nav - 2. * pad,
        11.5 * unit,
        theme.text_accent,
        true,
    );
    if count > 1 && y >= clip.top && y + head <= clip.bottom {
        let start = x + w - nav - 3. * s;
        for (next, icon, left) in [
            (false, "chevron-left", start),
            (true, "chevron-right", start + nav - head),
        ] {
            frame.ghost_icon_button(
                &metrics,
                [left, y, head, head],
                icon,
                theme.text_primary,
                ClickAction::StepKbdRoute(next),
            );
        }
        text(
            frame,
            &format!("{} / {count}", inspector.page + 1),
            start + head,
            y + head / 2.,
            nav - 2. * head,
            10. * unit,
            theme.text_primary,
            true,
        );
    }
    let rows = inspector.rows(map, layer, shortcuts, lang);
    let names = [
        lang.pick("펌웨어", "Firmware"),
        lang.pick("Linux 입력", "Linux input"),
        lang.pick("데스크톱", "Desktop"),
    ];
    for (i, detail) in rows.iter().enumerate() {
        let top = y + head + row_h * i as f32;
        if !clip.intersects(top, row_h) {
            continue;
        }
        if let Some((sy, sh)) = clip.clamp_rect(top, s) {
            frame.surface(
                x + pad,
                sy,
                w - 2. * pad,
                sh,
                0.,
                0.,
                theme.hairline_border,
                [0.; 4],
                0.,
                0.,
            );
        }
        let source = inspector.source(i, map);
        let button = 24. * unit;
        let right = x + w - if source.is_some() { button + 5. * s } else { pad };
        let label_w = (75. * unit).min(w * 0.37);
        let label_y = top + if narrow { row_h * 0.27 } else { row_h * 0.5 };
        text(
            frame,
            names[i],
            x + pad,
            label_y,
            label_w,
            10. * unit,
            theme.text_secondary,
            true,
        );
        let left = x + pad + if narrow { 0. } else { label_w };
        let detail_y = top
            + if narrow {
                row_h * 0.71
            } else if source.is_some() {
                row_h * 0.30
            } else {
                row_h * 0.5
            };
        let ink = if detail.starts_with('⚠') {
            theme.text_danger
        } else {
            theme.text_primary
        };
        text(frame, detail, left, detail_y, right - left, 11. * unit, ink, true);
        if let Some(path) = source {
            let left = x + pad + label_w;
            let file = path.file_name().unwrap_or_default().to_string_lossy();
            let cy = if narrow { label_y } else { top + row_h * 0.74 };
            text(
                frame,
                &file,
                left,
                cy,
                right - left,
                9.5 * unit,
                theme.text_secondary,
                false,
            );
            let by = top + (row_h - button) / 2.;
            if by >= clip.top && by + button <= clip.bottom {
                frame.ghost_icon_button(
                    &metrics,
                    [right, by, button, button],
                    "copy",
                    theme.text_secondary,
                    ClickAction::CopyKbdSource(i),
                );
            }
        }
    }
    height
}
