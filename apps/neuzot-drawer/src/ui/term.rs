use crate::TERM_PRESETS;
use crate::cheatsheet::KeybindSection;
use crate::renderer::{TextAlign, TextItem};
use crate::services::qmk_service::KbdKeymapData;
use crate::theme::Theme;
use crate::ui::{ButtonStyle, ClickAction, UiFrame};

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

const CORNE_GUIDE: [(&str, &str); 8] = [
    (
        "한/영 (TH_RALT)",
        "우측 엄지 바깥키 탭 → 한/영(KC_LNG1) 전환",
    ),
    (
        "_NAV (LAlt→RAlt)",
        "좌알트 홀드 + 우알트 탭 → 좌알트 유지 동안 Nav",
    ),
    (
        "_NUM (LSft→RSft)",
        "좌쉬프트 홀드 + 우쉬프트 탭 → 숫자·F1~12 레이어",
    ),
    ("Ctrl (RSft→LSft)", "우쉬프트 홀드 + 좌쉬프트 → Ctrl 유지"),
    (
        "메타 탭댄스/조합",
        "LGui×2:터미널 · RGui×2:드로어 · L→R:센터 · R→L:레이아웃",
    ),
    (
        ", (쉼표) 조합",
        "LGui:<  RGui:>  LSft:\\  RSft:|  (,+. → /)",
    ),
    (
        ". (마침표) 조합",
        "LGui:(  RGui:)  LSft:{  RSft:}  LCtl:[  RCtl:]",
    ),
    (
        "특수 콤보/보조",
        "-+= → ? · RAlt+LSft → Bspc · LAlt+RSft → Esc",
    ),
];

const M0110_GUIDE: [(&str, &str); 4] = [
    (
        "MO(3) + HJKL",
        "마우스 레이어: 화살표·휠·버튼 (F13~F23 → mouse 데몬)",
    ),
    ("GUI + 방향키", "포커스·워크스페이스 (xremap 불변 바인딩)"),
    (
        "GUI + Ctrl + 방향키",
        "타일 이동 · GUI+Ctrl+Shift: 크기 조절",
    ),
    ("Vial", "keymap.txt 수정 → python3 m0110/m0110.py apply"),
];

const GMK70_GUIDE: [(&str, &str); 4] = [
    ("_NUM", "F1~F12 · 넘패드 · 마우스"),
    ("_FN", "무선/배터리/RGB · _SYS: 부트로더"),
    ("VIA", "GMK70은 VIA에서 실시간 편집"),
    ("공통 바인딩", "common/common_bindings.h 를 include"),
];

fn layout_switch_guide(id: &str) -> &'static [(&'static str, &'static str)] {
    match id {
        "m0110" => &M0110_GUIDE,
        "gmk70" => &GMK70_GUIDE,
        _ => &CORNE_GUIDE,
    }
}

pub(crate) fn draw_term_tab(
    ui_frame: &mut UiFrame<'_>,
    theme: &Theme,
    kbd_keymap: &KbdKeymapData,
    kbd_layer: usize,
    kbd_hangul: bool,
    cheatsheet_sections: &[KeybindSection],
    term_query: &str,
    term_scroll: &mut f32,
    term_max_scroll: &mut f32,
    s: f32,
    ui: f32,
    body_x: f32,
    body_y: f32,
    avail_w: f32,
    body_h: f32,
    glass_card_bg: [f32; 4],
) {
    let clip = ClipCtx {
        top: body_y,
        bottom: body_y + body_h,
    };
    let scroll = *term_scroll;
    let mut cur_y = 0.0_f32;
    let query_lower = term_query.trim().to_lowercase();
    let is_searching = !query_lower.is_empty();
    let sec_fs = 11.5 * s * ui;

    if !is_searching {
        // ── 1. Kitty Terminal 히어로 카드 (고배율에서도 겹치지 않는 콘텐츠 기반 동적 높이) ──
        let title_t_fs = 14.0 * s * ui;
        let desc_t_fs = 11.5 * s * ui;
        let btn_h = 34.0 * s * ui;
        let title_top_off = 14.0 * s;
        let desc_top_off = title_top_off + title_t_fs * 1.4 + 4.0 * s;
        let desc_h = desc_t_fs * 1.45;
        let btn_top_off = desc_top_off + desc_h + 12.0 * s;
        let hero_h = btn_top_off + btn_h + 14.0 * s;
        let sy = body_y + cur_y - scroll;
        if let Some((cy, ch)) = clip.clamp_rect(sy, hero_h) {
            ui_frame.surface(
                body_x,
                cy,
                avail_w,
                ch,
                ui_frame.radius_lg,
                1.0 * s,
                glass_card_bg,
                theme.hairline_border,
                0.0,
                0.0,
            );
        }
        if clip.intersects(sy + title_top_off, title_t_fs * 1.4) {
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: "Kitty Terminal".to_string(),
                left: body_x + (16.0 * s),
                top: sy + title_top_off,
                width: avail_w - (32.0 * s),
                height: title_t_fs * 1.4,
                font_size: title_t_fs,
                color: theme.text_accent,
                bold: true,
                align: TextAlign::Left,
                clip_y: Some([clip.top, clip.bottom]),
            });
        }
        let desc_y = sy + desc_top_off;
        if clip.intersects(desc_y, desc_h) {
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: "GPU 가속 Kitty 터미널을 실행합니다. (Enter 또는 버튼 클릭)".to_string(),
                left: body_x + (16.0 * s),
                top: desc_y,
                width: avail_w - (32.0 * s),
                height: desc_h,
                font_size: desc_t_fs,
                color: theme.text_secondary,
                bold: false,
                align: TextAlign::Left,
                clip_y: Some([clip.top, clip.bottom]),
            });
        }

        let btn_y = sy + btn_top_off;
        let btn_w = avail_w - (32.0 * s);
        let btn_x = body_x + (16.0 * s);
        if clip.intersects(btn_y, btn_h) {
            ui_frame.button_styled(
                ButtonStyle::Primary,
                btn_x,
                btn_y,
                btn_w,
                btn_h,
                btn_h * 0.5,
                "Launch Kitty",
                12.5 * s * ui,
                theme.text_accent,
                false,
                false,
                true,
                ClickAction::LaunchKitty,
            );
        }
        cur_y += hero_h + (14.0 * s);

        // ── 2. Quick Presets (2열 그리드) ──
        let preset_items: Vec<(usize, &'static str, &'static str)> = TERM_PRESETS
            .iter()
            .enumerate()
            .map(|(idx, (t, d, _))| (idx, *t, *d))
            .collect();
        cur_y = draw_preset_grid(
            ui_frame,
            theme,
            &clip,
            "Quick Presets",
            &preset_items,
            s,
            ui,
            body_x,
            body_y,
            avail_w,
            scroll,
            cur_y,
            glass_card_bg,
        );

        // ── 3. 키보드 키맵 (연결된 키보드 자동 감지) ──
        let kbd_hdr_sy = body_y + cur_y - scroll;
        let edit_w = 50.0 * s * ui;
        let refresh_w = 62.0 * s * ui;
        let hangul_w = 48.0 * s * ui;
        let hdr_gap = 5.0 * s;
        let refresh_h = 20.0 * s * ui;
        let kbd_title = if kbd_keymap.source.is_empty() {
            "Keyboard Keymap".to_string()
        } else {
            format!("Keymap ({})", kbd_keymap.source)
        };
        if clip.intersects(kbd_hdr_sy, 22.0 * s * ui) {
            let btns_w = edit_w + refresh_w + hangul_w + hdr_gap * 2.0;
            let kbd_title_w = (avail_w - btns_w - (8.0 * s)).max(60.0 * s);
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: truncate_to_width(&kbd_title, kbd_title_w, sec_fs),
                left: body_x + (4.0 * s),
                top: kbd_hdr_sy,
                width: kbd_title_w,
                height: 22.0 * s * ui,
                font_size: sec_fs,
                color: theme.text_accent,
                bold: true,
                align: TextAlign::Left,
                clip_y: Some([clip.top, clip.bottom]),
            });
            let mode_label = if kbd_hangul { "한글" } else { "EN" };
            let edit_x = body_x + avail_w - btns_w;
            ui_frame.pill_button(
                edit_x,
                kbd_hdr_sy,
                edit_w,
                refresh_h,
                "편집",
                9.8 * s * ui,
                theme.text_primary,
                false,
                false,
                true,
                ClickAction::OpenKbdKeymapEditor,
            );
            ui_frame.pill_button(
                edit_x + edit_w + hdr_gap,
                kbd_hdr_sy,
                hangul_w,
                refresh_h,
                mode_label,
                9.8 * s * ui,
                if kbd_hangul {
                    theme.text_accent
                } else {
                    theme.text_secondary
                },
                kbd_hangul,
                false,
                true,
                ClickAction::ToggleKbdHangul,
            );
            ui_frame.pill_button(
                body_x + avail_w - refresh_w,
                kbd_hdr_sy,
                refresh_w,
                refresh_h,
                "↻ 동기화",
                9.8 * s * ui,
                theme.text_primary,
                false,
                false,
                true,
                ClickAction::RefreshKbdKeymap,
            );
        }
        cur_y += 24.0 * s * ui;

        let inner_pad = 12.0 * s;
        let inner_w = (avail_w - inner_pad * 2.0).max(160.0 * s);
        let layer_count = kbd_keymap.layers.len();
        let active_layer_idx = if layer_count > 0 {
            kbd_layer.min(layer_count - 1)
        } else {
            0
        };

        let guide = layout_switch_guide(&kbd_keymap.keyboard_id);
        let k_gap = 3.0 * s;
        let layer_btn_h = 22.0 * s * ui;
        let kb_btn_h = 20.0 * s * ui;
        let kb_row_h = if kbd_keymap.keyboards.len() > 1 {
            kb_btn_h + 6.0 * s
        } else {
            0.0
        };
        let active_rows = kbd_keymap
            .layers
            .get(active_layer_idx)
            .map(|layer| layer.rows.as_slice())
            .unwrap_or(&[]);
        let max_slots = active_rows
            .iter()
            .flat_map(|row| row.slots.iter())
            .copied()
            .max()
            .map(|slot| slot + 1)
            .unwrap_or(1)
            .max(1);
        let max_gap_slots = active_rows
            .iter()
            .map(|row| {
                row.slots
                    .windows(2)
                    .map(|w| w[1].saturating_sub(w[0]).saturating_sub(1))
                    .sum::<usize>()
            })
            .max()
            .unwrap_or(0);
        let gap_px = (kbd_keymap.split_gap * s).max(0.0);
        let key_w = ((inner_w
            - gap_px * max_gap_slots as f32
            - k_gap * max_slots.saturating_sub(1) as f32)
            / max_slots as f32)
            .max(12.0 * s);
        let key_h = (25.0 * s * ui).min(key_w * 0.92).max(18.0 * s);
        let row_count = active_rows.len();
        let kbd_grid_h = if layer_count > 0 {
            kb_row_h + layer_btn_h + (10.0 * s) + (row_count as f32) * (key_h + k_gap)
        } else {
            28.0 * s * ui
        };
        let guide_fs = 10.0 * s * ui;
        let guide_line_h = guide_fs * 1.38;
        let guide_row_heights: Vec<f32> = guide
            .iter()
            .map(|(trigger, desc)| {
                let trig_lines = crate::ui::markdown::estimate_wrapped_lines(
                    trigger,
                    (inner_w * 0.36).max(32.0 * s),
                    guide_fs,
                );
                let desc_lines = crate::ui::markdown::estimate_wrapped_lines(
                    desc,
                    (inner_w * 0.62).max(48.0 * s),
                    guide_fs,
                );
                let lines = trig_lines.max(desc_lines).max(1) as f32;
                lines * guide_line_h + (4.0 * s)
            })
            .collect();
        let guide_rows_total_h: f32 = guide_row_heights.iter().sum();
        let guide_h = if guide.is_empty() {
            0.0
        } else {
            (10.0 * s) + (20.0 * s * ui) + guide_rows_total_h
        };
        let kbd_card_h = inner_pad * 2.0 + kbd_grid_h + guide_h;
        let kbd_sy = body_y + cur_y - scroll;

        if clip.intersects(kbd_sy, kbd_card_h) {
            if let Some((rcy, rch)) = clip.clamp_rect(kbd_sy, kbd_card_h) {
                ui_frame.surface(
                    body_x,
                    rcy,
                    avail_w,
                    rch,
                    ui_frame.radius_lg,
                    0.0,
                    glass_card_bg,
                    theme.hairline_border,
                    0.0,
                    0.0,
                );
            }

            if layer_count > 0 {
                // 연결된 키보드 선택 (하나뿐이면 숨김)
                if kbd_keymap.keyboards.len() > 1 {
                    let kb_gap = 4.0 * s;
                    let kb_count = kbd_keymap.keyboards.len() as f32;
                    let kb_w = ((inner_w - kb_gap * (kb_count - 1.0)) / kb_count).min(96.0 * s);
                    let kb_y = kbd_sy + inner_pad;
                    for (idx, keyboard) in kbd_keymap.keyboards.iter().enumerate() {
                        let bx = body_x + inner_pad + (idx as f32) * (kb_w + kb_gap);
                        let label = if keyboard.connected {
                            format!("● {}", keyboard.name)
                        } else {
                            format!("○ {}", keyboard.name)
                        };
                        if clip.intersects(kb_y, kb_btn_h) {
                            ui_frame.pill_button(
                                bx,
                                kb_y,
                                kb_w,
                                kb_btn_h,
                                &label,
                                9.2 * s * ui,
                                if keyboard.active {
                                    theme.text_accent
                                } else {
                                    theme.text_secondary
                                },
                                keyboard.active,
                                false,
                                true,
                                ClickAction::SelectKeyboard(idx),
                            );
                        }
                    }
                }

                // 레이어 전환 탭 버튼
                let btn_gap = 4.0 * s;
                let lb_w = ((inner_w - btn_gap * ((layer_count - 1) as f32))
                    / (layer_count as f32))
                    .min(72.0 * s);
                let lb_y = kbd_sy + inner_pad + kb_row_h;
                for (idx, layer) in kbd_keymap.layers.iter().enumerate() {
                    let bx = body_x + inner_pad + (idx as f32) * (lb_w + btn_gap);
                    let active = idx == active_layer_idx;
                    let label = format!("L{}:{}", layer.index, layer.name);
                    if clip.intersects(lb_y, layer_btn_h) {
                        ui_frame.pill_button(
                            bx,
                            lb_y,
                            lb_w,
                            layer_btn_h,
                            &label,
                            9.5 * s * ui,
                            if active {
                                theme.text_accent
                            } else {
                                theme.text_secondary
                            },
                            active,
                            false,
                            true,
                            ClickAction::SelectKbdLayer(idx),
                        );
                    }
                }

                let grid_top = lb_y + layer_btn_h + (10.0 * s);
                let grid_left = body_x + inner_pad;
                let layer = &kbd_keymap.layers[active_layer_idx];
                let layer_keys = &layer.keys;
                let key_fs = (8.8 * s * ui).min(key_w * 0.36);

                let accent_key_bg = [theme.accent[0], theme.accent[1], theme.accent[2], 0.22];
                let dim_key_bg = [
                    theme.bg_elevated[0],
                    theme.bg_elevated[1],
                    theme.bg_elevated[2],
                    theme.bg_elevated[3] * 0.45,
                ];

                let draw_key =
                    |ui_frame: &mut UiFrame<'_>, kx: f32, row: usize, raw_label: &str| {
                        let display_label =
                            if kbd_keymap.keyboard_id == "corne" && active_layer_idx == 1 {
                                to_dubeolsik_label(raw_label)
                            } else {
                                raw_label.to_string()
                            };
                        let label = display_label.as_str();
                        let ky = grid_top + (row as f32) * (key_h + k_gap);
                        if !clip.intersects(ky, key_h) {
                            return;
                        }
                        let is_empty = label == "·";
                        let is_trns = label == "▽";
                        let is_layer_key = (label.starts_with('L')
                            && label.len() == 2
                            && label.as_bytes()[1].is_ascii_digit())
                            || label.contains("/L");

                        let bg = if is_layer_key {
                            accent_key_bg
                        } else if is_empty {
                            dim_key_bg
                        } else {
                            theme.bg_elevated
                        };
                        let fg = if is_layer_key {
                            theme.text_accent
                        } else if is_empty || is_trns {
                            theme.text_secondary
                        } else {
                            theme.text_primary
                        };

                        if let Some((rcy, rch)) = clip.clamp_rect(ky, key_h) {
                            ui_frame.surface(
                                kx,
                                rcy,
                                key_w,
                                rch,
                                4.0 * s,
                                0.0,
                                bg,
                                theme.hairline_border,
                                0.0,
                                0.0,
                            );
                        }
                        ui_frame.texts.push(TextItem {
                            spans: Vec::new(),
                            text: label.to_string(),
                            left: kx + (1.0 * s),
                            top: ky + (key_h - key_fs * 1.25) * 0.5,
                            width: key_w - (2.0 * s),
                            height: key_h,
                            font_size: key_fs,
                            color: fg,
                            bold: is_layer_key,
                            align: TextAlign::Center,
                            clip_y: Some([clip.top, clip.bottom]),
                        });
                    };

                let mut key_idx = 0usize;
                for (row_idx, row) in layer.rows.iter().enumerate() {
                    let Some(&first_slot) = row.slots.first() else {
                        continue;
                    };
                    let mut kx = grid_left + first_slot as f32 * (key_w + k_gap);
                    let mut prev_slot = first_slot;
                    for (offset, &slot) in row.slots.iter().enumerate() {
                        if offset > 0 {
                            let skipped = slot.saturating_sub(prev_slot).saturating_sub(1);
                            kx += k_gap + skipped as f32 * gap_px;
                        }
                        if let Some(label) = layer_keys.get(key_idx) {
                            draw_key(ui_frame, kx, row_idx, label);
                        }
                        key_idx += 1;
                        kx += key_w;
                        prev_slot = slot;
                    }
                }

                // 스플릿 키보드 중앙 구분선 (첫 번째 빈 슬롯 기준)
                if gap_px > 0.0
                    && let Some(row) = layer
                        .rows
                        .iter()
                        .find(|row| row.slots.windows(2).any(|w| w[1] > w[0] + 1))
                {
                    let mut split_x = None;
                    let mut kx = grid_left + row.slots[0] as f32 * (key_w + k_gap);
                    let mut prev_slot = row.slots[0];
                    for &slot in &row.slots[1..] {
                        if slot > prev_slot + 1 {
                            let skipped = slot - prev_slot - 1;
                            split_x = Some(kx + key_w + (k_gap + skipped as f32 * gap_px) * 0.5);
                            break;
                        }
                        kx += key_w + k_gap;
                        prev_slot = slot;
                    }
                    if let Some(div_x) = split_x {
                        let div_h = row_count as f32 * (key_h + k_gap) - k_gap;
                        if let Some((rcy, rch)) = clip.clamp_rect(grid_top, div_h) {
                            ui_frame.surface(
                                div_x - 0.5 * s,
                                rcy,
                                1.0 * s,
                                rch,
                                0.0,
                                0.0,
                                theme.hairline_border,
                                [0.0; 4],
                                0.0,
                                0.0,
                            );
                        }
                    }
                }
            } else if clip.intersects(kbd_sy + inner_pad, 24.0 * s * ui) {
                ui_frame.texts.push(TextItem {
                    spans: Vec::new(),
                    text: format!(
                        "키맵 파일({})을 찾을 수 없습니다.",
                        kbd_keymap.keymap_path.display()
                    ),
                    left: body_x + inner_pad,
                    top: kbd_sy + inner_pad,
                    width: inner_w,
                    height: 22.0 * s * ui,
                    font_size: 10.5 * s * ui,
                    color: theme.text_secondary,
                    bold: false,
                    align: TextAlign::Left,
                    clip_y: Some([clip.top, clip.bottom]),
                });
            }

            // 키보드 레이아웃 전환 방법 안내
            if !guide.is_empty() {
                let k_top = kbd_sy + inner_pad + kbd_grid_h + (10.0 * s);
                if clip.intersects(k_top, 18.0 * s * ui) {
                    ui_frame.texts.push(TextItem {
                        spans: Vec::new(),
                        text: "키보드 레이아웃 전환 방법".to_string(),
                        left: body_x + inner_pad,
                        top: k_top,
                        width: inner_w,
                        height: 18.0 * s * ui,
                        font_size: 10.5 * s * ui,
                        color: theme.text_accent,
                        bold: true,
                        align: TextAlign::Left,
                        clip_y: Some([clip.top, clip.bottom]),
                    });
                }
                let mut ry = k_top + (20.0 * s * ui);
                for (r_idx, (trigger, desc)) in guide.iter().enumerate() {
                    let row_step = guide_row_heights[r_idx];
                    if clip.intersects(ry, row_step) {
                        ui_frame.texts.push(TextItem {
                            spans: Vec::new(),
                            text: (*trigger).to_string(),
                            left: body_x + inner_pad,
                            top: ry,
                            width: inner_w * 0.36,
                            height: row_step,
                            font_size: guide_fs,
                            color: theme.text_primary,
                            bold: true,
                            align: TextAlign::Left,
                            clip_y: Some([clip.top, clip.bottom]),
                        });
                        ui_frame.texts.push(TextItem {
                            spans: Vec::new(),
                            text: (*desc).to_string(),
                            left: body_x + inner_pad + inner_w * 0.38,
                            top: ry,
                            width: inner_w * 0.62,
                            height: row_step,
                            font_size: guide_fs,
                            color: theme.text_secondary,
                            bold: false,
                            align: TextAlign::Left,
                            clip_y: Some([clip.top, clip.bottom]),
                        });
                    }
                    ry += row_step;
                }
            }
        }
        cur_y += kbd_card_h + (16.0 * s);
    } else {
        let matching_presets: Vec<(usize, &'static str, &'static str)> = TERM_PRESETS
            .iter()
            .enumerate()
            .filter(|(_, (t, d, cmd))| {
                t.to_lowercase().contains(&query_lower)
                    || d.to_lowercase().contains(&query_lower)
                    || cmd.to_lowercase().contains(&query_lower)
            })
            .map(|(idx, (t, d, _))| (idx, *t, *d))
            .collect();
        if !matching_presets.is_empty() {
            cur_y = draw_preset_grid(
                ui_frame,
                theme,
                &clip,
                "Matching Presets",
                &matching_presets,
                s,
                ui,
                body_x,
                body_y,
                avail_w,
                scroll,
                cur_y,
                glass_card_bg,
            );
        }
    }

    // ── 4. 설정된 단축키 안내 (MangoWC bind.conf) ──
    let sc_hdr_sy = body_y + cur_y - scroll;
    let hdr_btn_w = 88.0 * s * ui;
    let hdr_btn_h = 22.0 * s * ui;
    if clip.intersects(sc_hdr_sy, hdr_btn_h) {
        let sc_title_w = (avail_w - hdr_btn_w - (12.0 * s)).max(80.0 * s);
        ui_frame.texts.push(TextItem {
            spans: Vec::new(),
            text: truncate_to_width("Configured Shortcuts (MangoWC)", sc_title_w, sec_fs),
            left: body_x + (4.0 * s),
            top: sc_hdr_sy + (2.0 * s),
            width: sc_title_w,
            height: hdr_btn_h,
            font_size: sec_fs,
            color: theme.text_accent,
            bold: true,
            align: TextAlign::Left,
            clip_y: Some([clip.top, clip.bottom]),
        });
        ui_frame.pill_button(
            body_x + avail_w - hdr_btn_w,
            sc_hdr_sy,
            hdr_btn_w,
            hdr_btn_h,
            "전체 보기 ↗",
            10.0 * s * ui,
            theme.text_primary,
            false,
            false,
            true,
            ClickAction::MenuKeybinds,
        );
    }
    cur_y += hdr_btn_h + (8.0 * s);

    let filtered_sections: Vec<KeybindSection> = if !is_searching {
        cheatsheet_sections.to_vec()
    } else {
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
                            it.combo.to_lowercase().contains(&query_lower)
                                || it.desc.to_lowercase().contains(&query_lower)
                                || it
                                    .qmk_hint
                                    .as_deref()
                                    .is_some_and(|h| h.to_lowercase().contains(&query_lower))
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

    if filtered_sections.is_empty() {
        let empty_sy = body_y + cur_y - scroll;
        if clip.intersects(empty_sy, 24.0 * s * ui) {
            let empty_msg = if is_searching {
                format!("'{term_query}'에 해당하는 단축키가 없습니다.")
            } else {
                "설정된 단축키(mango/bind.conf)가 없습니다.".to_string()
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
        let sc_gap = 10.0 * s;
        let sc_col_w = if cols == 2 {
            (avail_w - sc_gap) * 0.5
        } else {
            avail_w
        };
        let mut col_y = [cur_y; 2];
        let sec_title_fs = 12.0 * s * ui;
        let desc_fs = 11.5 * s * ui;
        let combo_fs = 10.0 * s * ui;
        let hint_fs = 9.8 * s * ui;
        let header_block_h = 34.0 * s * ui;
        let item_step = 44.0 * s * ui;

        for sec in &filtered_sections {
            let col = if cols == 2 && col_y[1] < col_y[0] {
                1
            } else {
                0
            };
            let cx = body_x + (col as f32) * (sc_col_w + sc_gap);
            let cy_virtual = col_y[col];
            let card_h_sec =
                header_block_h + (sec.items.len() as f32) * item_step + (8.0 * s);
            let sy_sec = body_y + cy_virtual - scroll;
            let inner_x = cx + (12.0 * s);
            let inner_w = (sc_col_w - (24.0 * s)).max(60.0 * s);

            if clip.intersects(sy_sec, card_h_sec) {
                if let Some((rcy, rch)) = clip.clamp_rect(sy_sec, card_h_sec) {
                    ui_frame.surface(
                        cx,
                        rcy,
                        sc_col_w,
                        rch,
                        ui_frame.radius_md,
                        1.0 * s,
                        glass_card_bg,
                        theme.hairline_border,
                        0.0,
                        0.0,
                    );
                }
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

                    // 2줄: 키맵 (내용 — 키캡 배지 + 선택적 QMK 물리 키 힌트)
                    let badge_y = ry + (22.0 * s * ui);
                    let max_badge_w = if item.qmk_hint.is_some() {
                        (inner_w * 0.62).max(80.0 * s)
                    } else {
                        inner_w
                    };
                    let combo_txt = truncate_to_width(
                        &item.combo,
                        (max_badge_w - 14.0 * s).max(28.0 * s),
                        combo_fs,
                    );
                    let est_combo_w =
                        estimate_text_px(&combo_txt, combo_fs) + (16.0 * s);
                    let badge_w = est_combo_w.clamp(38.0 * s, max_badge_w);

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
                        color: theme.text_accent,
                        bold: true,
                        align: TextAlign::Center,
                        clip_y: Some([clip.top, clip.bottom]),
                    });

                    if let Some(hint) = item.qmk_hint.as_deref()
                        && !hint.eq_ignore_ascii_case(&item.combo)
                    {
                        let hint_x = inner_x + badge_w + (8.0 * s);
                        let hint_w = (inner_x + inner_w - hint_x).max(0.0);
                        if hint_w >= 44.0 * s {
                            let hint_label = format!("· {hint}");
                            ui_frame.texts.push(TextItem {
                                spans: Vec::new(),
                                text: truncate_to_width(&hint_label, hint_w, hint_fs),
                                left: hint_x,
                                top: badge_y + (badge_h - hint_fs * 1.2) * 0.5,
                                width: hint_w,
                                height: badge_h,
                                font_size: hint_fs,
                                color: theme.text_secondary,
                                bold: false,
                                align: TextAlign::Left,
                                clip_y: Some([clip.top, clip.bottom]),
                            });
                        }
                    }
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

    *term_max_scroll = (cur_y - body_h).max(0.0);
    if *term_scroll > *term_max_scroll {
        *term_scroll = *term_max_scroll;
    }

    if *term_max_scroll > 1.0 {
        let total = cur_y.max(1.0) as usize;
        let visible = body_h.max(1.0) as usize;
        let offset = *term_scroll as usize;
        ui_frame.scroll_indicator(
            body_x + avail_w + (2.0 * s),
            body_y,
            body_h,
            total,
            visible,
            offset,
        );
    }
}

fn estimate_text_px(s: &str, font_size: f32) -> f32 {
    let avg_ascii = font_size * 0.56;
    let avg_wide = font_size * 0.96;
    s.chars()
        .map(|ch| if ch.is_ascii() { avg_ascii } else { avg_wide })
        .sum()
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

fn to_dubeolsik_label(raw: &str) -> String {
    match raw {
        "Q" => "ㅂ".to_string(),
        "W" => "ㅈ".to_string(),
        "E" => "ㄷ".to_string(),
        "R" => "ㄱ".to_string(),
        "T" => "ㅅ".to_string(),
        "Y" => "ㅛ".to_string(),
        "U" => "ㅕ".to_string(),
        "I" => "ㅑ".to_string(),
        "O" => "ㅐ".to_string(),
        "P" => "ㅔ".to_string(),
        "A" => "ㅁ".to_string(),
        "S" => "ㄴ".to_string(),
        "D" => "ㅇ".to_string(),
        "F" => "ㄹ".to_string(),
        "G" => "ㅎ".to_string(),
        "H" => "ㅗ".to_string(),
        "J" => "ㅓ".to_string(),
        "K" => "ㅏ".to_string(),
        "L" => "ㅣ".to_string(),
        "Z" => "ㅋ".to_string(),
        "X" => "ㅌ".to_string(),
        "C" => "ㅊ".to_string(),
        "V" => "ㅍ".to_string(),
        "B" => "ㅠ".to_string(),
        "N" => "ㅜ".to_string(),
        "M" => "ㅡ".to_string(),
        _ => raw.to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_preset_grid(
    ui_frame: &mut UiFrame<'_>,
    theme: &Theme,
    clip: &ClipCtx,
    section_title: &str,
    items: &[(usize, &str, &str)],
    s: f32,
    ui: f32,
    body_x: f32,
    body_y: f32,
    avail_w: f32,
    scroll: f32,
    mut cur_y: f32,
    glass_card_bg: [f32; 4],
) -> f32 {
    let sec_fs = 11.5 * s * ui;
    let preset_sec_sy = body_y + cur_y - scroll;
    if clip.intersects(preset_sec_sy, 22.0 * s * ui) {
        ui_frame.texts.push(TextItem {
            spans: Vec::new(),
            text: section_title.to_string(),
            left: body_x + (4.0 * s),
            top: preset_sec_sy,
            width: avail_w - (8.0 * s),
            height: 22.0 * s * ui,
            font_size: sec_fs,
            color: theme.text_secondary,
            bold: true,
            align: TextAlign::Left,
            clip_y: Some([clip.top, clip.bottom]),
        });
    }
    cur_y += 24.0 * s * ui;

    let col_gap = 10.0 * s;
    let row_gap = 8.0 * s;
    let card_w = (avail_w - col_gap) * 0.5;
    let card_h = 56.0 * s * ui;
    let card_title_fs = 12.5 * s * ui;
    let card_desc_fs = 10.5 * s * ui;
    let preset_rows = items.len().div_ceil(2);

    for (pos, (orig_idx, title, desc)) in items.iter().enumerate() {
        let col = pos % 2;
        let row = pos / 2;
        let cx = body_x + (col as f32) * (card_w + col_gap);
        let cy = body_y + cur_y + (row as f32) * (card_h + row_gap) - scroll;
        if !clip.intersects(cy, card_h) {
            continue;
        }
        let act = ClickAction::LaunchTermPreset(*orig_idx);
        let hov_f = ui_frame.hover_factor(act, false);
        if let Some((rcy, rch)) = clip.clamp_rect(cy, card_h) {
            ui_frame.surface(
                cx,
                rcy,
                card_w,
                rch,
                ui_frame.radius_md,
                1.0 * s,
                glass_card_bg,
                theme.hairline_border,
                0.0,
                hov_f,
            );
            ui_frame.hitbox_px(cx, rcy, card_w, rch, act);
        }
        ui_frame.texts.push(TextItem {
            spans: Vec::new(),
            text: (*title).to_string(),
            left: cx + (12.0 * s),
            top: cy + (10.0 * s),
            width: card_w - (40.0 * s),
            height: 18.0 * s * ui,
            font_size: card_title_fs,
            color: theme.text_primary,
            bold: true,
            align: TextAlign::Left,
            clip_y: Some([clip.top, clip.bottom]),
        });
        ui_frame.texts.push(TextItem {
            spans: Vec::new(),
            text: "↵".to_string(),
            left: cx + card_w - (26.0 * s),
            top: cy + (10.0 * s),
            width: 16.0 * s,
            height: 18.0 * s * ui,
            font_size: card_desc_fs,
            color: theme.text_secondary,
            bold: false,
            align: TextAlign::Center,
            clip_y: Some([clip.top, clip.bottom]),
        });
        ui_frame.texts.push(TextItem {
            spans: Vec::new(),
            text: (*desc).to_string(),
            left: cx + (12.0 * s),
            top: cy + (12.0 * s) + card_title_fs * 1.4,
            width: card_w - (24.0 * s),
            height: 16.0 * s * ui,
            font_size: card_desc_fs,
            color: theme.text_secondary,
            bold: false,
            align: TextAlign::Left,
            clip_y: Some([clip.top, clip.bottom]),
        });
    }
    cur_y
        + (preset_rows as f32) * card_h
        + ((preset_rows.saturating_sub(1)) as f32) * row_gap
        + (16.0 * s)
}
