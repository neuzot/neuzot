use crate::renderer::{CapsuleInstance, TextAlign, TextItem};
use crate::state::DomainState;
use crate::state::translate_state::{TargetLang, TranslateMode, TranslateTone};
use crate::ui::tabs::TabDrawCtx;
use crate::ui::{ButtonStyle, ClickAction, UiFrame, selection_range_for_display};

pub(crate) fn draw_translate_tab(domain: &mut DomainState, ctx: &mut TabDrawCtx<'_>) {
    let s = ctx.s;
    let ui = ctx.ui;
    let avail_w = ctx.avail_w;
    let body_x = ctx.body_x;
    let body_y = ctx.body_y;
    let body_h = ctx.body_h;
    let glass_card_bg = ctx.glass_card_bg;
    let focused = ctx.focused;
    let cursor_vis = ctx.cursor_vis;
    let cursor_bar_col = ctx.cursor_bar_col;
    let sel_bg_col = ctx.sel_bg_col;
    let ime_preedit = ctx.ime_preedit;
    let capsules = &mut *ctx.capsules;
    let icons = &mut *ctx.icons;
    let texts = &mut *ctx.texts;
    let hitboxes = &mut *ctx.hitboxes;
    let measurer = &mut *ctx.measurer;
    let desired_ime_rect_ref = &mut *ctx.desired_ime_rect;
    let mut ui_frame = UiFrame::new(s, &domain.theme.theme, domain.drawer.hovered_action)
        .with_hover_t(domain.drawer.anim_hover_t);

    let ctrl_h = 28.0 * s * ui;
    let row_gap = 6.0 * s;
    let tr_copied = domain
        .drawer
        .copied_feedback_until
        .is_some_and(|u| std::time::Instant::now() < u)
        && domain.drawer.copied_msg_idx.is_none();
    let btn_gap = 6.0 * s;
    let ctrl_fs = 11.2 * s * ui;
    let is_light = domain.theme.theme.is_light > 0.5;
    let hairline = if is_light {
        [0.0, 0.0, 0.0, 0.08]
    } else {
        [1.0, 1.0, 1.0, 0.08]
    };
    let raycast_card_bg = if is_light {
        [0.0, 0.0, 0.0, 0.03]
    } else {
        [1.0, 1.0, 1.0, 0.035]
    };
    let raycast_card_bd = if is_light {
        [0.0, 0.0, 0.0, 0.10]
    } else {
        [1.0, 1.0, 1.0, 0.11]
    };

    // Row 1: Raycast-style quiet borderless language/mode/tone selectors (zero box clutter)
    let mode_label = format!("{} ▾", domain.translate.force_mode.drawer_label());
    let lang_label = format!("{} ▾", domain.translate.force_target.drawer_label());
    let tone_label = format!("{} ▾", domain.translate.tone.drawer_label());
    let alt_label = if domain.translate.alt_mode { "3안" } else { "1안" };
    let dict_label = format!("사전 {}", domain.translate.glossary.len());
    let r1_gap = 4.0 * s;
    let r1_weights = [1.30_f32, 1.06, 1.15, 0.62, 0.96];
    let w_sum: f32 = r1_weights.iter().sum();
    let r1_avail = (avail_w - r1_gap * 4.0).max(160.0 * s);
    let mut r1_x = body_x;
    for (idx, (lbl, act, active_btn)) in [
        (mode_label.as_str(), ClickAction::TranslateToggleMode, false),
        (lang_label.as_str(), ClickAction::TranslateCycleTarget, false),
        (tone_label.as_str(), ClickAction::TranslateCycleTone, false),
        (
            alt_label,
            ClickAction::TranslateToggleAlt,
            domain.translate.alt_mode,
        ),
        (
            dict_label.as_str(),
            ClickAction::TranslateToggleGlossary,
            domain.translate.glossary_open,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let bw = r1_avail * (r1_weights[idx] / w_sum);
        ui_frame.button_styled(
            ButtonStyle::Ghost,
            r1_x,
            body_y,
            bw,
            ctrl_h,
            6.0 * s,
            lbl,
            (ctrl_fs * 0.88).max(9.0 * s),
            if active_btn {
                domain.theme.theme.text_accent
            } else {
                domain.theme.theme.text_secondary
            },
            active_btn,
            false,
            active_btn,
            act,
        );
        r1_x += bw + r1_gap;
    }

    // Subtle 1px hairline separating selector bar from action bar
    let div_y = body_y + ctrl_h + 3.0 * s;
    ui_frame.surface(
        body_x,
        div_y,
        avail_w,
        1.0 * s,
        0.0,
        0.0,
        hairline,
        [0.0; 4],
        0.0,
        0.0,
    );

    // Row 2: Ghost utilities on left + single crisp Primary CTA & Copy icon on right
    let r2_y = div_y + 5.0 * s;
    let run_label = if domain.translate.running { "Stop" } else { "Translate" };
    let raw_widths = [
        44.0 * s * ui,
        46.0 * s * ui,
        56.0 * s * ui,
        66.0 * s * ui,
        74.0 * s * ui,
        ctrl_h,
    ];
    let raw_sum: f32 = raw_widths.iter().sum();
    let fit = ((avail_w - btn_gap * 5.0).max(180.0 * s) / raw_sum).min(1.0);
    let r2_fs = (10.8 * s * ui * fit).max(9.0 * s);
    let mut cur_bx = body_x;
    for (i, (label, act, is_accent, is_copy_icon)) in [
        ("Clear", ClickAction::TranslateClear, false, false),
        ("Paste", ClickAction::TranslatePaste, false, false),
        ("⇄ Swap", ClickAction::TranslateSwap, false, false),
        ("Deep ↻", ClickAction::TranslateRetryDeep, false, false),
        (run_label, ClickAction::TranslateRun, true, false),
        ("", ClickAction::TranslateCopy, false, true),
    ]
    .into_iter()
    .enumerate()
    {
        let bw = raw_widths[i] * fit;
        if is_copy_icon {
            let cp_t = if tr_copied {
                domain.drawer.anim_copy_t.max(0.01)
            } else {
                0.0
            };
            ui_frame.animated_copy_button(cur_bx, r2_y, ctrl_h, cp_t, act);
        } else if is_accent && domain.translate.running {
            let hov_f = ui_frame.hover_factor(act, false);
            let pulse = 0.5 + 0.5 * (domain.drawer.anim_clock * 5.0).sin();
            let mut danger_bg = domain.theme.theme.danger;
            danger_bg[3] = 0.78 + 0.20 * pulse;
            ui_frame.surface(
                cur_bx,
                r2_y,
                bw,
                ctrl_h,
                7.0 * s,
                0.0,
                danger_bg,
                domain.theme.theme.danger,
                0.6 + 0.4 * pulse,
                hov_f,
            );
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: label.to_string(),
                left: cur_bx,
                top: r2_y + (ctrl_h - r2_fs * 1.25) * 0.5,
                width: bw,
                height: (r2_fs * 1.35).min(ctrl_h),
                font_size: r2_fs,
                color: glyphon::Color::rgb(0xFF, 0xFF, 0xFF),
                bold: true,
                align: TextAlign::Center,
                clip_y: None,
            });
            ui_frame.hitbox_px(cur_bx, r2_y, bw, ctrl_h, act);
        } else {
            let btn_color = if is_accent {
                domain.theme.theme.text_accent
            } else {
                domain.theme.theme.text_secondary
            };
            let style = if is_accent {
                ButtonStyle::Primary
            } else {
                ButtonStyle::Ghost
            };
            ui_frame.button_styled(
                style,
                cur_bx,
                r2_y,
                bw,
                ctrl_h,
                7.0 * s,
                label,
                r2_fs,
                btn_color,
                false,
                false,
                is_accent,
                act,
            );
        }
        cur_bx += bw + btn_gap;
    }
    let _ = (row_gap, glass_card_bg);

    let src_y = r2_y + ctrl_h + (8.0 * s);
    if domain.translate.glossary_open {
        domain.drawer.active_input_box = None;
        let panel_h = (body_y + body_h - src_y).max(160.0 * s);
        let mut dict_ui = UiFrame::new(s, &domain.theme.theme, domain.drawer.hovered_action);
        dict_ui.surface(
            body_x,
            src_y,
            avail_w,
            panel_h,
            ui_frame.radius_md,
            0.0,
            glass_card_bg,
            domain.theme.theme.hairline_border,
            0.0,
            0.0,
        );
        let hdr_h = 26.0 * s * ui;
        dict_ui.texts.push(TextItem {
            spans: Vec::new(),
            text: format!("내사전 ({}개 등록)", domain.translate.glossary.len()),
            left: body_x + (12.0 * s),
            top: src_y + (10.0 * s),
            width: avail_w * 0.5,
            height: hdr_h,
            font_size: 11.5 * s * ui,
            color: domain.theme.theme.text_accent,
            bold: true,
            align: TextAlign::Left,
            clip_y: None,
        });
        let add_w = 132.0 * s * ui;
        dict_ui.button_styled(
            ButtonStyle::Primary,
            body_x + avail_w - add_w - (10.0 * s),
            src_y + (8.0 * s),
            add_w,
            24.0 * s * ui,
            ui_frame.radius_sm,
            "+ 현재 원문→결과 추가",
            10.0 * s * ui,
            domain.theme.theme.text_accent,
            false,
            false,
            true,
            ClickAction::TranslateGlossaryAddCurrent,
        );
        let list_top = src_y + (40.0 * s * ui);
        let row_h = 26.0 * s * ui;
        if domain.translate.glossary.is_empty() {
            dict_ui.texts.push(TextItem {
                spans: Vec::new(),
                text: "등록된 단어가 없습니다. 원문과 번역어를 만든 뒤 '+ 현재 원문→결과 추가'를 눌러 등록하세요.".to_string(),
                left: body_x + (12.0 * s),
                top: list_top + (6.0 * s),
                width: avail_w - (24.0 * s),
                height: 40.0 * s * ui,
                font_size: 10.5 * s * ui,
                color: domain.theme.theme.text_secondary,
                bold: false,
                align: TextAlign::Left,
                clip_y: None,
            });
        } else {
            let max_rows = (((panel_h - 50.0 * s * ui) / row_h).floor() as usize).max(1);
            for (gidx, (gsrc, gdst)) in
                domain.translate.glossary.iter().take(max_rows).enumerate()
            {
                let ry = list_top + (gidx as f32) * row_h;
                let del_w = 24.0 * s * ui;
                dict_ui.surface(
                    body_x + (8.0 * s),
                    ry + (1.0 * s),
                    avail_w - del_w - (20.0 * s),
                    row_h - (2.0 * s),
                    ui_frame.radius_sm,
                    0.0,
                    [
                        domain.theme.theme.bg_elevated[0],
                        domain.theme.theme.bg_elevated[1],
                        domain.theme.theme.bg_elevated[2],
                        0.35,
                    ],
                    domain.theme.theme.hairline_border,
                    0.0,
                    0.0,
                );
                dict_ui.texts.push(TextItem {
                    spans: Vec::new(),
                    text: format!("{gsrc}  →  {gdst}"),
                    left: body_x + (14.0 * s),
                    top: ry + (row_h - 10.5 * s * ui * 1.25) * 0.5,
                    width: avail_w - del_w - (32.0 * s),
                    height: row_h,
                    font_size: 10.5 * s * ui,
                    color: domain.theme.theme.text_primary,
                    bold: false,
                    align: TextAlign::Left,
                    clip_y: None,
                });
                dict_ui.pill_button(
                    body_x + avail_w - del_w - (8.0 * s),
                    ry + (2.0 * s),
                    del_w,
                    row_h - (4.0 * s),
                    "×",
                    11.0 * s * ui,
                    domain.theme.theme.text_secondary,
                    false,
                    false,
                    true,
                    ClickAction::TranslateGlossaryRemove(gidx),
                );
            }
        }
        capsules.extend(dict_ui.capsules);
        texts.extend(dict_ui.texts);
        hitboxes.extend(dict_ui.hitboxes);
    } else {
        let src_h = if domain.translate.history.is_empty() {
            150.0 * s * ui.min(1.3)
        } else {
            120.0 * s * ui.min(1.2)
        };
        let src_fs = 13.5 * s * ui;
        ui_frame.surface(
            body_x,
            src_y,
            avail_w,
            src_h,
            10.0 * s,
            1.0 * s,
            raycast_card_bg,
            raycast_card_bd,
            0.0,
            0.0,
        );
        capsules.extend(ui_frame.capsules.drain(..));
        texts.extend(ui_frame.texts.drain(..));
        hitboxes.extend(ui_frame.hitboxes.drain(..));

        let src_is_empty = domain.translate.input.text.is_empty() && ime_preedit.is_empty();
        let src_text_left = body_x + (14.0 * s);
        let src_text_top = src_y + (14.0 * s);
        let src_text_w = avail_w - (28.0 * s);
        let src_text_h = src_h - (28.0 * s);
        domain.drawer.active_input_box = Some((
            src_text_left,
            src_text_top,
            src_text_w,
            src_text_h,
            src_fs,
        ));
        let (src_disp, src_cursor_byte) = if src_is_empty {
            ("Type or paste text to translate...".to_string(), 0)
        } else {
            rice_input::format_input_text(
                &domain.translate.input.text,
                domain.translate.input.cursor,
                ime_preedit,
            )
        };
        let (cx, cy) = if src_is_empty {
            domain.translate.input_scroll = 0.0;
            (-3.0 * s, 0.0)
        } else {
            let pos = measurer.measure_cursor_offset(
                &src_disp,
                src_cursor_byte,
                src_text_w,
                100_000.0,
                src_fs,
            );
            let line_h = src_fs * 1.25;
            if pos.1 < domain.translate.input_scroll {
                domain.translate.input_scroll = pos.1;
            } else if pos.1 + line_h > domain.translate.input_scroll + src_text_h {
                domain.translate.input_scroll = pos.1 + line_h - src_text_h;
            }
            domain.translate.input_scroll = domain.translate.input_scroll.max(0.0);
            pos
        };
        let tr_in_scroll = domain.translate.input_scroll;
        *desired_ime_rect_ref = Some([
            src_text_left + cx.max(0.0),
            (src_text_top + cy - tr_in_scroll).clamp(src_text_top, src_text_top + src_text_h),
            2.0 * s,
            src_fs * 1.25,
        ]);
        if !src_is_empty
            && let Some((sel_s, sel_e)) =
                selection_range_for_display(&domain.translate.input, ime_preedit)
        {
            let rects = measurer.measure_selection_range_rects(
                &src_disp,
                src_text_w,
                100_000.0,
                src_fs,
                sel_s,
                sel_e,
            );
            for [rx, ry, rw, rh] in rects {
                let top = (src_text_top + ry - tr_in_scroll).max(src_text_top);
                let bot =
                    (src_text_top + ry - tr_in_scroll + rh).min(src_text_top + src_text_h);
                if bot > top {
                    capsules.push(CapsuleInstance {
                        rect: [
                            src_text_left + rx - 2.0 * s,
                            top,
                            rw + 4.0 * s,
                            bot - top,
                        ],
                        params: [3.0 * s, 0.0, 0.0, 0.0],
                        bg_color: sel_bg_col,
                        border_color: sel_bg_col,
                        accent_color: domain.theme.theme.accent,
                    });
                }
            }
        }
        if focused && (cursor_vis || !ime_preedit.is_empty()) {
            let cur_y = src_text_top + cy - tr_in_scroll + src_fs * 0.08;
            let cur_h = src_fs * 1.15;
            if cur_y + cur_h >= src_text_top && cur_y <= src_text_top + src_text_h {
                let clipped_y = cur_y.max(src_text_top);
                let clipped_bot = (cur_y + cur_h).min(src_text_top + src_text_h);
                capsules.push(CapsuleInstance {
                    rect: [
                        src_text_left + cx,
                        clipped_y,
                        1.5 * s,
                        (clipped_bot - clipped_y).max(2.0 * s),
                    ],
                    params: [0.5 * s, 0.0, 0.0, 0.0],
                    bg_color: cursor_bar_col,
                    border_color: cursor_bar_col,
                    accent_color: domain.theme.theme.accent,
                });
            }
        }
        texts.push(TextItem {
            spans: Vec::new(),
            text: src_disp,
            left: src_text_left,
            top: src_text_top - tr_in_scroll,
            width: src_text_w,
            height: 100_000.0,
            font_size: src_fs,
            color: if src_is_empty {
                domain.theme.theme.text_secondary
            } else {
                domain.theme.theme.text_primary
            },
            bold: false,
            align: TextAlign::Left,
            clip_y: Some([src_text_top, src_text_top + src_text_h]),
        });

        let total_hist = domain.translate.history.len();
        let total_pages = total_hist.div_ceil(5);
        let cur_page = domain
            .translate
            .history_page
            .min(total_pages.saturating_sub(1));
        domain.translate.history_page = cur_page;
        let page_rows = if total_hist == 0 {
            0
        } else {
            let start_idx = cur_page * 5;
            ((start_idx + 5).min(total_hist) - start_idx).max(1)
        };
        let list_row_h = 30.0 * s * ui;
        let list_hdr_h = 24.0 * s * ui;
        let pag_h = if total_pages > 1 { 28.0 * s * ui } else { 0.0 };
        let hist_h = if total_hist == 0 {
            0.0
        } else {
            (12.0 * s) + list_hdr_h + (page_rows as f32) * list_row_h + pag_h
        };
        let cfg_pad = 10.0 * s;
        let cfg_hdr_h = 20.0 * s * ui;
        let cfg_row_h = 24.0 * s * ui;
        let cfg_row_gap = 5.0 * s;
        let cfg_h = cfg_pad * 2.0
            + cfg_hdr_h
            + 4.0 * s
            + 4.0 * cfg_row_h
            + 3.0 * cfg_row_gap;
        let res_y = src_y + src_h + (10.0 * s);
        let avail_res_h = (body_y + body_h - res_y - hist_h - cfg_h - 10.0 * s).max(80.0 * s);
        let meta_fs = 10.5 * s * ui;
        let meta_h = 18.0 * s * ui;
        let res_disp = if domain.translate.running && domain.translate.result.trim().is_empty() {
            "번역 중...".to_string()
        } else if !domain.translate.error.is_empty() {
            format!("[Error]\n{}", domain.translate.error)
        } else if domain.translate.result.trim().is_empty() {
            "번역 결과가 여기에 표시됩니다.".to_string()
        } else {
            domain.translate.result.trim().to_string()
        };
        let res_fs = 12.5 * s * ui;
        let res_line_h = res_fs * 1.25;
        let res_text_w = (avail_w - 36.0 * s).max(40.0 * s);
        let res_lines = measurer.measure_wrapped_line_count(&res_disp, res_text_w, res_fs);
        let max_res_h = avail_res_h.min(240.0 * s * ui.min(1.25));
        let min_res_h = (84.0 * s * ui.min(1.2)).min(max_res_h);
        let desired_res_h = meta_h + (res_lines.max(1) as f32) * res_line_h + 34.0 * s;
        let res_h = desired_res_h.clamp(min_res_h, max_res_h);
        ui_frame.surface(
            body_x,
            res_y,
            avail_w,
            res_h,
            ui_frame.radius_md,
            0.0,
            domain.theme.theme.bg_elevated,
            domain.theme.theme.hairline_border,
            0.0,
            0.0,
        );
        let status_badge = if tr_copied {
            Some(("✓ 복사됨", domain.theme.theme.success, domain.theme.theme.text_success))
        } else if domain.translate.running {
            Some(("● 번역 중", domain.theme.theme.accent, domain.theme.theme.text_accent))
        } else {
            None
        };
        let badge_w = if status_badge.is_some() { 68.0 * s * ui } else { 0.0 };
        let engine_disp = match domain.translate.active_mode.as_str() {
            "papago" => "Papago".to_string(),
            "fast" => "Google".to_string(),
            _ => format!("LLM ({})", domain.ai.cli_backend),
        };
        let meta_label = if domain.translate.running {
            format!("Translating · {engine_disp} → {}", domain.translate.target_lang)
        } else {
            format!("Output · {engine_disp} → {}", domain.translate.target_lang)
        };
        texts.push(TextItem {
            spans: Vec::new(),
            text: meta_label,
            left: body_x + (14.0 * s),
            top: res_y + (11.0 * s),
            width: (avail_w - 28.0 * s - badge_w).max(40.0 * s),
            height: meta_h,
            font_size: meta_fs,
            color: domain.theme.theme.text_accent,
            bold: true,
            align: TextAlign::Left,
            clip_y: None,
        });
        if let Some((b_lbl, b_col, b_fg)) = status_badge {
            let bx = body_x + avail_w - badge_w - 12.0 * s;
            let by = res_y + (9.0 * s);
            let bh = meta_h + 2.0 * s;
            let b_fs = (9.5 * s * ui).clamp(9.0 * s, 13.0 * s);
            ui_frame.surface(
                bx,
                by,
                badge_w,
                bh,
                bh * 0.5,
                1.0 * s,
                [b_col[0], b_col[1], b_col[2], 0.18],
                [b_col[0], b_col[1], b_col[2], 0.45],
                0.0,
                0.0,
            );
            texts.push(TextItem {
                spans: Vec::new(),
                text: b_lbl.to_string(),
                left: bx,
                top: by + (bh - b_fs * 1.2) * 0.5,
                width: badge_w,
                height: bh,
                font_size: b_fs,
                color: b_fg,
                bold: true,
                align: TextAlign::Center,
                clip_y: None,
            });
        }

        let res_body_top = res_y + (14.0 * s) + meta_h;
        let res_body_h = (res_h - (28.0 * s) - meta_h).max(24.0 * s);
        let res_vis_lines = ((res_body_h / res_line_h).floor() as usize).max(1);
        let max_tr_scroll = res_lines.saturating_sub(res_vis_lines);
        domain.translate.scroll = domain.translate.scroll.min(max_tr_scroll);
        ui_frame.scroll_indicator(
            body_x + avail_w,
            res_body_top,
            res_body_h,
            res_lines,
            res_vis_lines,
            domain.translate.scroll,
        );
        capsules.extend(ui_frame.capsules.drain(..));

        texts.push(TextItem {
            spans: Vec::new(),
            text: res_disp,
            left: body_x + (14.0 * s),
            top: res_body_top - (domain.translate.scroll as f32) * res_line_h,
            width: res_text_w,
            height: 100_000.0,
            font_size: res_fs,
            color: if domain.translate.result.trim().is_empty() && !domain.translate.running {
                domain.theme.theme.text_secondary
            } else {
                domain.theme.theme.text_primary
            },
            bold: false,
            align: TextAlign::Left,
            clip_y: Some([res_body_top, res_body_top + res_body_h]),
        });

        if !domain.translate.history.is_empty() {
            let hy = res_y + res_h + (10.0 * s);
            let start_idx = cur_page * 5;
            let page_slice =
                &domain.translate.history[start_idx..(start_idx + 5).min(total_hist)];
            let board_h = list_hdr_h + (page_slice.len() as f32) * list_row_h + (4.0 * s);
            let mut hist_ui =
                UiFrame::new(s, &domain.theme.theme, domain.drawer.hovered_action)
                    .with_hover_t(domain.drawer.anim_hover_t);
            hist_ui.surface(
                body_x,
                hy,
                avail_w,
                board_h,
                ui_frame.radius_md,
                0.0,
                glass_card_bg,
                domain.theme.theme.hairline_border,
                0.0,
                0.0,
            );
            hist_ui.texts.push(TextItem {
                spans: Vec::new(),
                text: format!("최근 번역 ({total_hist})"),
                left: body_x + (12.0 * s),
                top: hy + (4.0 * s),
                width: avail_w - (24.0 * s),
                height: list_hdr_h,
                font_size: 10.5 * s * ui,
                color: domain.theme.theme.text_accent,
                bold: true,
                align: TextAlign::Left,
                clip_y: None,
            });

            let row_top_base = hy + list_hdr_h;
            let row_fs = 12.5 * s * ui;
            for (hidx, (hsrc, hres, hlang)) in page_slice.iter().enumerate() {
                let ry = row_top_base + (hidx as f32) * list_row_h;
                let act = ClickAction::TranslateHistoryPick(start_idx + hidx);
                let hov_f = hist_ui.hover_factor(act, false);
                hist_ui.surface(
                    body_x + (6.0 * s),
                    ry + (1.0 * s),
                    avail_w - (12.0 * s),
                    list_row_h - (2.0 * s),
                    ui_frame.radius_sm,
                    0.0,
                    [
                        domain.theme.theme.bg_elevated[0],
                        domain.theme.theme.bg_elevated[1],
                        domain.theme.theme.bg_elevated[2],
                        0.35,
                    ],
                    domain.theme.theme.hairline_border,
                    0.0,
                    hov_f,
                );
                hist_ui.hitbox_px(
                    body_x + (6.0 * s),
                    ry + (1.0 * s),
                    avail_w - (12.0 * s),
                    list_row_h - (2.0 * s),
                    act,
                );

                let num_w = (72.0 * s * ui).max(62.0 * s);
                let src_left = body_x + (18.0 * s) + num_w;
                let rem_w = (avail_w - num_w - 34.0 * s).max(80.0 * s);
                let src_w = rem_w * 0.46;
                let res_w = rem_w * 0.54;
                let src_clean = hsrc.replace('\n', " ");
                let res_clean = hres.replace('\n', " ");
                let src_line = truncate_single_line(&src_clean, (src_w - 6.0 * s).max(20.0 * s), row_fs);
                let res_line = truncate_single_line(&res_clean, (res_w - 18.0 * s).max(20.0 * s), row_fs);
                let text_y = ry + (list_row_h - row_fs * 1.25) * 0.5;

                hist_ui.texts.push(TextItem {
                    spans: Vec::new(),
                    text: format!("#{} {}", start_idx + hidx + 1, hlang.to_uppercase()),
                    left: body_x + (12.0 * s),
                    top: text_y + 1.0 * s,
                    width: num_w,
                    height: list_row_h,
                    font_size: 11.0 * s * ui,
                    color: domain.theme.theme.text_accent,
                    bold: true,
                    align: TextAlign::Left,
                    clip_y: None,
                });
                hist_ui.texts.push(TextItem {
                    spans: Vec::new(),
                    text: src_line,
                    left: src_left,
                    top: text_y,
                    width: src_w,
                    height: list_row_h,
                    font_size: row_fs,
                    color: domain.theme.theme.text_primary,
                    bold: false,
                    align: TextAlign::Left,
                    clip_y: None,
                });
                hist_ui.texts.push(TextItem {
                    spans: Vec::new(),
                    text: format!("→ {res_line}"),
                    left: src_left + src_w + (6.0 * s),
                    top: text_y,
                    width: res_w,
                    height: list_row_h,
                    font_size: row_fs,
                    color: domain.theme.theme.text_secondary,
                    bold: false,
                    align: TextAlign::Left,
                    clip_y: None,
                });
            }
            if total_pages > 1 {
                // 21st.dev Morphing Page Dots DNA: 활성 페이지는 긴 알약, 비활성은 원형 도트
                let py = hy + board_h + (6.0 * s);
                let pbtn_h = 22.0 * s * ui;
                let arrow_w = 24.0 * s * ui;
                let dot_h = 7.5 * s;
                let dot_inactive_w = 7.5 * s;
                let dot_active_w = 22.0 * s;
                let dot_gap = 7.0 * s;
                let max_vis_pages = 5usize;
                let win_start = if total_pages <= max_vis_pages {
                    0
                } else {
                    cur_page
                        .saturating_sub(max_vis_pages / 2)
                        .min(total_pages - max_vis_pages)
                };
                let win_end = (win_start + max_vis_pages).min(total_pages);
                let anim_p = domain.drawer.anim_hist_page;
                let dots_w: f32 = (win_start..win_end)
                    .map(|p| {
                        let t = (1.0 - (p as f32 - anim_p).abs()).clamp(0.0, 1.0);
                        dot_inactive_w + (dot_active_w - dot_inactive_w) * t
                    })
                    .sum::<f32>()
                    + ((win_end - win_start).saturating_sub(1) as f32) * dot_gap;
                let bar_w = arrow_w * 2.0 + 16.0 * s + dots_w;
                let mut px = body_x + ((avail_w - bar_w) * 0.5).max(0.0);

                hist_ui.button_styled(
                    ButtonStyle::Ghost,
                    px,
                    py,
                    arrow_w,
                    pbtn_h,
                    pbtn_h * 0.5,
                    "‹",
                    13.0 * s * ui,
                    domain.theme.theme.text_secondary,
                    false,
                    false,
                    true,
                    ClickAction::TranslateHistoryPage(cur_page.saturating_sub(1)),
                );
                px += arrow_w + 8.0 * s;

                let dot_y = py + (pbtn_h - dot_h) * 0.5;
                let acc = domain.theme.theme.accent;
                let is_light = domain.theme.theme.is_light > 0.5;
                let active_col = if is_light {
                    [0.10, 0.11, 0.13, 0.92]
                } else {
                    [acc[0], acc[1], acc[2], 0.95]
                };
                let inactive_col = if is_light {
                    [0.0, 0.0, 0.0, 0.22]
                } else {
                    [1.0, 1.0, 1.0, 0.24]
                };
                for p in win_start..win_end {
                    let t = (1.0 - (p as f32 - anim_p).abs()).clamp(0.0, 1.0);
                    let dw = dot_inactive_w + (dot_active_w - dot_inactive_w) * t;
                    let col = [
                        inactive_col[0] + (active_col[0] - inactive_col[0]) * t,
                        inactive_col[1] + (active_col[1] - inactive_col[1]) * t,
                        inactive_col[2] + (active_col[2] - inactive_col[2]) * t,
                        inactive_col[3] + (active_col[3] - inactive_col[3]) * t,
                    ];
                    let act = ClickAction::TranslateHistoryPage(p);
                    let hov_f = hist_ui.hover_factor(act, false);
                    hist_ui.surface(
                        px,
                        dot_y,
                        dw,
                        dot_h,
                        dot_h * 0.5,
                        0.0,
                        col,
                        col,
                        0.5 * t,
                        hov_f,
                    );
                    hist_ui.hitbox_px(px - 3.0 * s, py, dw + 6.0 * s, pbtn_h, act);
                    px += dw + dot_gap;
                }
                px += 8.0 * s - dot_gap;

                hist_ui.button_styled(
                    ButtonStyle::Ghost,
                    px,
                    py,
                    arrow_w,
                    pbtn_h,
                    pbtn_h * 0.5,
                    "›",
                    13.0 * s * ui,
                    domain.theme.theme.text_secondary,
                    false,
                    false,
                    true,
                    ClickAction::TranslateHistoryPage((cur_page + 1).min(total_pages - 1)),
                );
            }
            capsules.extend(hist_ui.capsules);
            texts.extend(hist_ui.texts);
            hitboxes.extend(hist_ui.hitboxes);
        }

        let cfg_y = if domain.translate.history.is_empty() {
            res_y + res_h + (10.0 * s)
        } else {
            let hy = res_y + res_h + (10.0 * s);
            let start_idx = cur_page * 5;
            let page_len = (start_idx + 5).min(total_hist) - start_idx;
            let board_h = list_hdr_h + (page_len as f32) * list_row_h + (4.0 * s);
            let pag_extra = if total_pages > 1 {
                6.0 * s + 22.0 * s * ui
            } else {
                0.0
            };
            hy + board_h + pag_extra + (10.0 * s)
        };
        {
            let pcfg = &domain.translate.popup_cfg;
            let mut cfg_ui =
                UiFrame::new(s, &domain.theme.theme, domain.drawer.hovered_action);
            cfg_ui.surface(
                body_x,
                cfg_y,
                avail_w,
                cfg_h,
                ui_frame.radius_md,
                0.0,
                glass_card_bg,
                domain.theme.theme.hairline_border,
                0.0,
                0.0,
            );
            cfg_ui.texts.push(TextItem {
                spans: Vec::new(),
                text: "팝업 번역 설정".to_string(),
                left: body_x + cfg_pad,
                top: cfg_y + cfg_pad,
                width: avail_w - cfg_pad * 2.0,
                height: cfg_hdr_h,
                font_size: 10.5 * s * ui,
                color: domain.theme.theme.text_accent,
                bold: true,
                align: TextAlign::Left,
                clip_y: None,
            });

            let p_mode = match TranslateMode::from_str(&pcfg.mode) {
                TranslateMode::Deep => "LLM Wiki",
                other => other.short_label(),
            };
            let p_lang = TargetLang::from_str(&pcfg.target).short_label();
            let p_tone = TranslateTone::from_str(&pcfg.tone).short_label();
            let p_alt = if pcfg.alt_mode { "3안" } else { "1안" };
            let p_dict = if pcfg.use_glossary { "ON" } else { "OFF" };
            let p_size = format!("{}px", pcfg.width);

            let col_gap = 6.0 * s;
            let col_w = (avail_w - cfg_pad * 2.0 - col_gap) * 0.5;
            let grid_top = cfg_y + cfg_pad + cfg_hdr_h + 4.0 * s;
            let items = [
                (format!("엔진: {p_mode}"), ClickAction::PopupCycleMode),
                (format!("타겟: {p_lang}"), ClickAction::PopupCycleTarget),
                (format!("말투: {p_tone}"), ClickAction::PopupCycleTone),
                (format!("대안: {p_alt}"), ClickAction::PopupToggleAlt),
                (format!("내사전: {p_dict}"), ClickAction::PopupToggleGlossary),
                (format!("최대 너비: {p_size}"), ClickAction::PopupSizeCycle),
            ];
            for (idx, (lbl, act)) in items.into_iter().enumerate() {
                let row = idx / 2;
                let col = idx % 2;
                let bx = body_x + cfg_pad + (col as f32) * (col_w + col_gap);
                let by = grid_top + (row as f32) * (cfg_row_h + cfg_row_gap);
                cfg_ui.button_styled(
                    ButtonStyle::Secondary,
                    bx,
                    by,
                    col_w,
                    cfg_row_h,
                    ui_frame.radius_sm,
                    &lbl,
                    10.5 * s * ui,
                    domain.theme.theme.text_primary,
                    false,
                    false,
                    true,
                    act,
                );
            }

            let f_ry = grid_top + 3.0 * (cfg_row_h + cfg_row_gap);
            let f_lbl_w = col_w;
            cfg_ui.texts.push(TextItem {
                spans: Vec::new(),
                text: "팝업 결과 폰트".to_string(),
                left: body_x + cfg_pad + 4.0 * s,
                top: f_ry + (cfg_row_h - 10.5 * s * ui * 1.25) * 0.5,
                width: f_lbl_w - 8.0 * s,
                height: cfg_row_h,
                font_size: 10.5 * s * ui,
                color: domain.theme.theme.text_secondary,
                bold: false,
                align: TextAlign::Left,
                clip_y: None,
            });
            let f_ctrl_x = body_x + cfg_pad + col_w + col_gap;
            let step_w = (34.0 * s * ui).min(col_w * 0.26);
            let mid_w = (col_w - step_w * 2.0 - 8.0 * s).max(36.0 * s);
            cfg_ui.button_styled(
                ButtonStyle::Secondary,
                f_ctrl_x,
                f_ry,
                step_w,
                cfg_row_h,
                ui_frame.radius_sm,
                "-",
                12.0 * s * ui,
                domain.theme.theme.text_primary,
                false,
                false,
                true,
                ClickAction::PopupFontDec,
            );
            cfg_ui.texts.push(TextItem {
                spans: Vec::new(),
                text: format!("{:.0} px", pcfg.font_size),
                left: f_ctrl_x + step_w + 4.0 * s,
                top: f_ry + (cfg_row_h - 10.5 * s * ui * 1.25) * 0.5,
                width: mid_w,
                height: cfg_row_h,
                font_size: 10.5 * s * ui,
                color: domain.theme.theme.text_accent,
                bold: true,
                align: TextAlign::Center,
                clip_y: None,
            });
            cfg_ui.button_styled(
                ButtonStyle::Secondary,
                f_ctrl_x + step_w + mid_w + 8.0 * s,
                f_ry,
                step_w,
                cfg_row_h,
                ui_frame.radius_sm,
                "+",
                12.0 * s * ui,
                domain.theme.theme.text_primary,
                false,
                false,
                true,
                ClickAction::PopupFontInc,
            );

            capsules.extend(cfg_ui.capsules);
            texts.extend(cfg_ui.texts);
            hitboxes.extend(cfg_ui.hitboxes);
        }
    }
    capsules.extend(ui_frame.capsules.drain(..));
    icons.extend(ui_frame.icons.drain(..));
    texts.extend(ui_frame.texts.drain(..));
    hitboxes.extend(ui_frame.hitboxes.drain(..));
}

fn truncate_single_line(s: &str, max_px: f32, font_size: f32) -> String {
    let avg_ascii = font_size * 0.58;
    let avg_wide = font_size * 0.98;
    let ellipsis_w = avg_ascii * 1.1;
    let mut used = 0.0f32;
    let mut out = String::new();
    for ch in s.chars() {
        let cw = if ch.is_ascii() { avg_ascii } else { avg_wide };
        if used + cw > max_px {
            while !out.is_empty() && used + ellipsis_w > max_px {
                if let Some(last) = out.pop() {
                    used -= if last.is_ascii() { avg_ascii } else { avg_wide };
                }
            }
            out.push('…');
            return out;
        }
        used += cw;
        out.push(ch);
    }
    out
}
