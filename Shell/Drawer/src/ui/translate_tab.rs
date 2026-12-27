use crate::state::scrollbar::{ScrollBar, ScrollTarget};
use crate::renderer::{CapsuleInstance, TextAlign, TextItem};
use crate::state::{DomainState, SettingsEditor};
use crate::state::request::Action as RequestAction;
use neuzot_translation::{TargetLang, TranslateMode, TranslateTone};
use crate::ui::tabs::TabDrawCtx;
use crate::ui::{ButtonStyle, ClickAction, UiFrame, selection_range_for_display};

/// All dimensions are physical pixels. The footer is anchored independently
/// of panel visibility, and an open panel consumes space from the bottom up.
struct TranslationLayout {
    tools_y: f32,
    panel_y: f32,
    body_height: f32,
    source_height: f32,
}

fn translation_layout(
    top: f32,
    height: f32,
    ctrl_h: f32,
    gap: f32,
    panel_h: f32,
    lines: usize,
    line_h: f32,
) -> TranslationLayout {
    let tools_y = top + height - ctrl_h;
    let panel_y = tools_y - gap - panel_h;
    let body_height = (panel_y - top - if panel_h > 0.0 { gap } else { 0.0 }).max(0.0);
    let overhead = ctrl_h + 4.0 * gap;
    let min_h = (overhead + line_h).min(body_height * 0.5);
    let max_h = (body_height * 0.45).max(min_h);
    let source_height = (overhead + lines.max(3) as f32 * line_h).min(max_h);
    TranslationLayout {
        tools_y,
        panel_y,
        body_height,
        source_height,
    }
}

pub(crate) fn draw_translate_tab(domain: &mut DomainState, ctx: &mut TabDrawCtx<'_>) {
    let lang = domain.theme.ui_config.language;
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

    let ctrl_h = ctx.metrics.button;
    let tr_copied = domain
        .drawer
        .copied_feedback_until
        .is_some_and(|u| std::time::Instant::now() < u)
        && domain.drawer.copied_msg_idx.is_none();
    let ctrl_fs = ctx.metrics.label;
    let pal = neuzot_ui::GlassPalette::for_mode(domain.theme.theme.is_light > 0.5);
    let has_input = !domain.translate.input.text.is_empty();
    let has_result = !domain.translate.result.trim().is_empty()
        && !domain.translate.running
        && domain.translate.error.is_empty();
    let settings = domain.translate.settings_open;
    let glossary = domain.translate.glossary_open;
    let right = body_x + avail_w;
    let inset = ctx.metrics.inset;
    let gap = ctx.metrics.gap;
    let quiet = crate::ui::ButtonFlags {
        active: false,
        force_hover: false,
        bold: false,
    };
    domain.translate.panel_rect = None;
    let src_y = if glossary {
        body_y + ctrl_h + gap
    } else {
        body_y
    };
    if glossary {
        ui_frame.button_styled(
            ButtonStyle::Ghost,
            [body_x, body_y, 100.0 * s * ui, ctrl_h, 6.0 * s],
            lang.pick("‹ 돌아가기", "‹ Back"),
            (ctrl_fs, domain.theme.theme.text_primary),
            quiet,
            ClickAction::TranslateToggleGlossary,
        );
    }
    if domain.translate.glossary_open {
        domain.drawer.active_input_box = None;
        domain.translate.panel_rect = Some([
            body_x / s,
            src_y / s,
            avail_w / s,
            (body_y + body_h - src_y) / s,
        ]);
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
            text: format!("{} ({})", lang.pick("내사전", "Glossary"), domain.translate.glossary.len()),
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
            [
                body_x + avail_w - add_w - (10.0 * s),
                src_y + (8.0 * s),
                add_w,
                24.0 * s * ui,
                ui_frame.radius_sm,
            ],
            lang.pick("+ 현재 원문→결과 추가", "+ Add translation"),
            (10.0 * s * ui, domain.theme.theme.text_accent),
            crate::ui::ButtonFlags {
                active: false,
                force_hover: false,
                bold: true,
            },
            ClickAction::TranslateGlossaryAddCurrent,
        );
        let list_top = src_y + (40.0 * s * ui);
        let row_h = 26.0 * s * ui;
        if domain.translate.glossary.is_empty() {
            dict_ui.texts.push(TextItem {
                spans: Vec::new(),
                text: lang.pick("등록된 단어가 없습니다. 원문과 번역어를 만든 뒤 '+ 현재 원문→결과 추가'를 눌러 등록하세요.", "Translate some text, then choose + Add translation.").to_string(),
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
            let start = domain
                .translate
                .glossary_offset
                .min(domain.translate.glossary.len().saturating_sub(max_rows));
            domain.translate.glossary_offset = start;
            for (gidx, (gsrc, gdst)) in domain
                .translate
                .glossary
                .iter()
                .enumerate()
                .skip(start)
                .take(max_rows)
            {
                let ry = list_top + ((gidx - start) as f32) * row_h;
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
        let show_history =
            !settings && domain.translate.history_open && !domain.translate.history.is_empty();
        let panel_open = settings || show_history;
        let focused = focused && !panel_open;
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
        let list_hdr_h = 4.0 * s;
        let pag_h = if total_pages > 1 { ctrl_h } else { 0.0 };
        let hist_h = if !show_history {
            0.0
        } else {
            (12.0 * s) + list_hdr_h + (page_rows as f32) * list_row_h + pag_h
        };
        let cfg_pad = gap;
        let cfg_row_gap = 4.0 * s;
        // Eight control rows and two section headings, scaled down together on short screens.
        let cfg_row_h = (26.0 * s * ui)
            .min(((body_h - ctrl_h - 4.0 * gap - 8.0 * cfg_row_gap) / 10.0).max(1.0));
        let cfg_h = cfg_pad * 2.0 + cfg_row_h * 10.0 + cfg_row_gap * 8.0;
        let panel_h = if settings { cfg_h } else { hist_h };
        let toolbar_w = (72.0 * s * ui).min(avail_w * 0.26);
        let src_fs = ctx.metrics.body;
        let src_text_w = (avail_w - 2.0 * inset).max(1.0);
        let src_is_empty = !has_input && ime_preedit.is_empty();
        let (src_disp, src_cursor_byte) = if src_is_empty {
            (lang.pick("원문 입력 또는 붙여넣기", "Type or paste text").to_string(), 0)
        } else {
            rice_input::format_input_text(
                &domain.translate.input.text,
                domain.translate.input.cursor,
                ime_preedit,
            )
        };
        // Match the renderer and IME's 1.25 line metric for hit testing and clipping.
        let line_h = src_fs * 1.25;
        let input_lines = measurer
            .measure_wrapped_line_count(&src_disp, src_text_w, src_fs)
            .max(1);
        let split_lines = if let Some(original) = domain.translate.pending_source.as_ref()
            && domain.translate.running
            && original != &src_disp
        {
            measurer.measure_wrapped_line_count(original, src_text_w, src_fs)
        } else {
            input_lines
        };
        let TranslationLayout {
            tools_y,
            panel_y,
            body_height: content_h,
            source_height: src_h,
        } = translation_layout(src_y, body_h, ctrl_h, gap, panel_h, split_lines, line_h);
        let res_y = src_y + src_h;
        let res_h = content_h - src_h;
        let running = domain.translate.running;
        if panel_open {
            domain.translate.panel_rect = Some([body_x / s, panel_y / s, avail_w / s, panel_h / s]);
            domain.drawer.active_input_box = None;
        }
        if src_h >= ctrl_h + 4.0 * gap + line_h {
            ctx.areas_px.push((super::layout::Area::TranslationResult, [body_x, res_y, avail_w, res_h]));
            ui_frame.surface(
                body_x,
                src_y,
                avail_w,
                content_h,
                ui_frame.radius_md,
                if focused { s } else { 0.0 },
                pal.card_bg,
                if focused {
                    let mut col = domain.theme.theme.accent;
                    col[3] = 0.38;
                    col
                } else {
                    pal.divider
                },
                0.0,
                0.0,
            );
            capsules.append(&mut ui_frame.capsules);
            texts.append(&mut ui_frame.texts);
            hitboxes.append(&mut ui_frame.hitboxes);

            texts.push(TextItem {
                spans: Vec::new(),
                text: lang.pick("원문", "Source").into(),
                left: body_x + inset,
                top: src_y + gap + (ctrl_h - ctrl_fs * 1.25) * 0.5,
                width: avail_w * 0.35,
                height: ctrl_h,
                font_size: ctrl_fs,
                color: domain.theme.theme.text_secondary,
                bold: true,
                align: TextAlign::Left,
                clip_y: None,
            });
            for (offset, label, act, show) in [
                (0.0, lang.pick("붙여넣기", "Paste"), ClickAction::TranslatePaste, true),
                (
                    1.0,
                    lang.pick("지우기", "Clear"),
                    ClickAction::TranslateClear,
                    has_input || has_result,
                ),
            ] {
                if show {
                    ui_frame.button_styled(
                        ButtonStyle::Ghost,
                        [
                            right - gap - (offset + 1.0) * toolbar_w,
                            src_y + gap,
                            toolbar_w,
                            ctrl_h,
                            6.0 * s,
                        ],
                        label,
                        (ctrl_fs, domain.theme.theme.text_secondary),
                        crate::ui::ButtonFlags {
                            active: false,
                            force_hover: false,
                            bold: false,
                        },
                        act,
                    );
                }
            }
            let src_text_left = body_x + inset;
            let src_text_top = src_y + ctrl_h + 2.0 * gap;
            let src_text_h = src_h - ctrl_h - 2.0 * gap - inset;
            if !panel_open {
                domain.drawer.active_input_box =
                    Some((src_text_left, src_text_top, src_text_w, src_text_h, src_fs));
            }
            let input_key = (
                domain.translate.input.cursor,
                domain.translate.input.text.len(),
                ime_preedit.len(),
            );
            if domain.translate.last_cursor != Some(input_key) {
                domain.translate.manual_scroll = false;
                domain.translate.last_cursor = Some(input_key);
            }
            let max_scroll = (input_lines as f32 * line_h - src_text_h).max(0.0);
            domain.translate.input_scroll_max = max_scroll;
            let mut tr_in_scroll = domain.translate.input_scroll.clamp(0.0, max_scroll);
            let (cx, cy) = if src_is_empty {
                tr_in_scroll = 0.0;
                (-3.0 * s, 0.0)
            } else {
                let pos = measurer.measure_cursor_offset(
                    &src_disp,
                    src_cursor_byte,
                    src_text_w,
                    100_000.0,
                    src_fs,
                );
                if !domain.translate.manual_scroll && !panel_open {
                    tr_in_scroll = tr_in_scroll
                        .max(pos.1 + line_h - src_text_h)
                        .min(pos.1)
                        .max(0.0);
                }
                pos
            };
            if !panel_open {
                domain.translate.input_scroll = tr_in_scroll;
                *desired_ime_rect_ref = Some([
                    src_text_left + cx.max(0.0),
                    (src_text_top + cy - tr_in_scroll)
                        .clamp(src_text_top, src_text_top + src_text_h),
                    2.0 * s,
                    line_h,
                ]);
            }
            if !panel_open {
                ui_frame.scroll_indicator(
                    right, src_text_top, src_text_h,
                    ScrollBar::new(ScrollTarget::TranslateSource, max_scroll.ceil() as usize,
                        src_text_h as usize, tr_in_scroll.round() as usize),
                );
            }
            if !src_is_empty
                && let Some((sel_s, sel_e)) =
                    selection_range_for_display(&domain.translate.input, ime_preedit)
            {
                let rects = measurer.measure_selection_range_rects(
                    &src_disp, src_text_w, 100_000.0, src_fs, sel_s, sel_e,
                );
                for [rx, ry, rw, rh] in rects {
                    let top = (src_text_top + ry - tr_in_scroll).max(src_text_top);
                    let bot =
                        (src_text_top + ry - tr_in_scroll + rh).min(src_text_top + src_text_h);
                    if bot > top {
                        capsules.push(CapsuleInstance {
                            rect: [src_text_left + rx - 2.0 * s, top, rw + 4.0 * s, bot - top],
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

            let meta_h = 18.0 * s * ui;
            let failed = !domain.translate.error.is_empty();
            let res_disp = if failed {
                let cause = format!(
                    "{} · {}",
                    lang.pick("번역 실패", "Translation failed"),
                    domain.translate.error
                );
                if domain.translate.last_run.is_some() && !domain.translate.result.trim().is_empty()
                {
                    format!("{cause}\n{}", domain.translate.result.trim())
                } else {
                    cause
                }
            } else {
                domain.translate.result.trim().to_string()
            };
            let res_fs = src_fs;
            let res_line_h = line_h;
            let res_text_w = src_text_w;
            let res_lines = measurer.measure_wrapped_line_count(&res_disp, res_text_w, res_fs);

            ui_frame.surface(
                body_x + inset,
                res_y,
                avail_w - 2.0 * inset,
                s,
                0.0,
                0.0,
                pal.divider,
                [0.0; 4],
                0.0,
                0.0,
            );
            let status_badge = if tr_copied {
                Some((
                    lang.pick("✓ 복사됨", "✓ Copied"),
                    domain.theme.theme.success,
                    domain.theme.theme.text_success,
                ))
            } else if domain.translate.running {
                Some((
                    lang.pick("● 번역 중", "● Translating"),
                    domain.theme.theme.accent,
                    domain.theme.theme.text_accent,
                ))
            } else {
                None
            };
            let badge_w = if status_badge.is_some() {
                68.0 * s * ui
            } else {
                0.0
            };
            let target = lang.pick(domain.translate.force_target.drawer_label(), domain.translate.force_target.short_label());
            let target_w = (82.0 * s * ui).min(avail_w * 0.32);
            let row_y = res_y + gap;
            // Match the first glyph of the source heading and both text columns.
            let target_action = ClickAction::TranslateCycleTarget;
            ui_frame.hitbox_px(body_x + gap, row_y, target_w, ctrl_h, target_action);
            texts.push(TextItem {
                spans: Vec::new(),
                text: format!("{target} ▾"),
                left: body_x + inset,
                top: row_y + (ctrl_h - ctrl_fs * 1.25) * 0.5,
                width: target_w - gap,
                height: ctrl_h,
                font_size: ctrl_fs,
                color: if ui_frame.is_hovered(target_action) {
                    domain.theme.theme.text_primary
                } else {
                    domain.theme.theme.text_accent
                },
                bold: true,
                align: TextAlign::Left,
                clip_y: None,
            });
            let copy_w = if has_result { ctrl_h } else { 0.0 };
            if has_result {
                let t = if tr_copied {
                    domain.drawer.anim_copy_t.max(0.01)
                } else {
                    0.0
                };
                ui_frame.animated_copy_button(
                    right - gap - ctrl_h,
                    row_y,
                    ctrl_h,
                    t,
                    ClickAction::TranslateCopy,
                );
                ui_frame.button_styled(
                    ButtonStyle::Ghost,
                    [
                        right - gap - ctrl_h - toolbar_w,
                        row_y,
                        toolbar_w,
                        ctrl_h,
                        6.0 * s,
                    ],
                    lang.pick("역번역", "Reverse"),
                    (ctrl_fs, domain.theme.theme.text_secondary),
                    crate::ui::ButtonFlags {
                        active: false,
                        force_hover: false,
                        bold: false,
                    },
                    ClickAction::TranslateSwap,
                );
            }
            let reserved = copy_w + if has_result { toolbar_w } else { 0.0 };
            if (has_result || domain.translate.last_run.is_some()) && !tr_copied {
                let engine = match domain.translate.active_mode.as_str() {
                    "papago" => "Papago",
                    "fast" => "Google",
                    "wiki" => "Wiki",
                    _ => "LLM",
                };
                let room = avail_w - target_w - reserved - 4.0 * gap;
                if room >= 76.0 * s * ui {
                    let label = if let Some((route, report)) = &domain.translate.last_run {
                        ui_frame.hitbox_px(
                            body_x + target_w + 2.0 * gap,
                            row_y,
                            room,
                            ctrl_h,
                            ClickAction::Request(RequestAction::TranslationInfo),
                        );
                        super::popover::fit_label(&report.summary(route, lang), room, ctrl_fs)
                    } else {
                        format!("{engine} · {}", domain.translate.target_lang.to_uppercase())
                    };
                    texts.push(TextItem {
                        spans: Vec::new(),
                        text: label,
                        left: body_x + target_w + 2.0 * gap,
                        top: row_y + (ctrl_h - ctrl_fs * 1.25) * 0.5,
                        width: room,
                        height: ctrl_h,
                        font_size: ctrl_fs,
                        color: domain.theme.theme.text_secondary,
                        bold: false,
                        align: TextAlign::Left,
                        clip_y: None,
                    });
                }
            }
            if let Some((b_lbl, b_col, b_fg)) =
                status_badge.filter(|_| avail_w > target_w + reserved + badge_w + 3.0 * gap)
            {
                let bx = right - reserved - badge_w - gap;
                let by = row_y + (ctrl_h - meta_h) * 0.5;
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

            let res_body_top = res_y + ctrl_h + 2.0 * gap;
            let res_body_h = (res_h - ctrl_h - 2.0 * gap - inset).max(24.0 * s);
            let res_vis_lines = ((res_body_h / res_line_h).floor() as usize).max(1);
            let max_tr_scroll = res_lines.saturating_sub(res_vis_lines);
            let result_scroll = domain.translate.scroll.min(max_tr_scroll);
            if !panel_open {
                domain.translate.scroll = result_scroll;
            }
            if !panel_open {
                ui_frame.scroll_indicator(
                    body_x + avail_w, res_body_top, res_body_h,
                    ScrollBar::new(ScrollTarget::TranslateResult, max_tr_scroll, res_vis_lines, result_scroll),
                );
            }
            capsules.append(&mut ui_frame.capsules);

            texts.push(TextItem {
                spans: Vec::new(),
                text: res_disp,
                left: body_x + inset,
                top: res_body_top - (result_scroll as f32) * res_line_h,
                width: res_text_w,
                height: 100_000.0,
                font_size: res_fs,
                color: if failed {
                    domain.theme.theme.text_danger
                } else {
                    domain.theme.theme.text_primary
                },
                bold: false,
                align: TextAlign::Left,
                clip_y: Some([res_body_top, res_body_top + res_body_h]),
            });
        } else if panel_open && content_h >= line_h + 2.0 * gap {
            // Compact read-only preview keeps the active draft in view on a short screen.
            let result = domain.translate.result.trim();
            let preview = if result.is_empty() {
                src_disp
            } else {
                format!(
                    "{}  →  {}",
                    src_disp.lines().next().unwrap_or_default(),
                    result
                )
            };
            ui_frame.surface(
                body_x,
                src_y,
                avail_w,
                content_h,
                ui_frame.radius_md,
                0.0,
                pal.card_bg,
                pal.divider,
                0.0,
                0.0,
            );
            texts.push(TextItem {
                spans: Vec::new(),
                text: preview,
                left: body_x + inset,
                top: src_y + gap,
                width: src_text_w,
                height: content_h - 2.0 * gap,
                font_size: src_fs,
                color: domain.theme.theme.text_secondary,
                bold: false,
                align: TextAlign::Left,
                clip_y: Some([src_y + gap, src_y + content_h - gap]),
            });
        }
        let run_w = (98.0 * s * ui).min(avail_w * 0.29);
        let aux_w = ((avail_w - run_w - gap) / 3.0).min(78.0 * s * ui);
        for (x, w, label, action, visible, active) in [
            (
                body_x,
                aux_w,
                lang.pick("설정", "Settings"),
                ClickAction::TranslateToggleSettings,
                true,
                settings,
            ),
            (
                body_x + aux_w,
                aux_w,
                lang.pick("기록", "History"),
                ClickAction::TranslateToggleHistory,
                total_hist > 0,
                show_history,
            ),
            (
                right - run_w - gap - aux_w,
                aux_w,
                if aux_w < 68.0 * s * ui {
                    lang.pick("심층", "Deep")
                } else {
                    lang.pick("심층 번역", "Deep translate")
                },
                ClickAction::TranslateRetryDeep,
                has_input && !running,
                false,
            ),
            (
                right - run_w,
                run_w,
                if running {
                    lang.pick("중지", "Stop")
                } else if !domain.translate.error.is_empty() {
                    lang.pick("재시도", "Retry")
                } else {
                    lang.pick("번역", "Translate")
                },
                if !running
                    && !domain.translate.error.is_empty()
                    && domain.translate.last_run.is_some()
                {
                    ClickAction::Request(RequestAction::RetryTranslation)
                } else {
                    ClickAction::TranslateRun
                },
                true,
                false,
            ),
        ] {
            if !visible {
                continue;
            }
            let primary = action == ClickAction::TranslateRun;
            ui_frame.button_styled(
                if primary {
                    ButtonStyle::Primary
                } else {
                    ButtonStyle::Ghost
                },
                [x, tools_y, w, ctrl_h, 7.0 * s],
                label,
                (
                    ctrl_fs,
                    if primary || active {
                        domain.theme.theme.text_accent
                    } else {
                        domain.theme.theme.text_secondary
                    },
                ),
                crate::ui::ButtonFlags {
                    active,
                    force_hover: false,
                    bold: primary || active,
                },
                action,
            );
        }
        if show_history {
            let hy = panel_y;
            let start_idx = cur_page * 5;
            let page_slice = &domain.translate.history[start_idx..(start_idx + 5).min(total_hist)];
            let board_h = list_hdr_h + (page_slice.len() as f32) * list_row_h + (4.0 * s);
            let mut hist_ui = UiFrame::new(s, &domain.theme.theme, domain.drawer.hovered_action)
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
                let src_line =
                    truncate_single_line(&src_clean, (src_w - 6.0 * s).max(20.0 * s), row_fs);
                let res_line =
                    truncate_single_line(&res_clean, (res_w - 18.0 * s).max(20.0 * s), row_fs);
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
                    [px, py, arrow_w, pbtn_h, pbtn_h * 0.5],
                    "‹",
                    (13.0 * s * ui, domain.theme.theme.text_secondary),
                    crate::ui::ButtonFlags {
                        active: false,
                        force_hover: false,
                        bold: true,
                    },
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
                    [px, py, arrow_w, pbtn_h, pbtn_h * 0.5],
                    "›",
                    (13.0 * s * ui, domain.theme.theme.text_secondary),
                    crate::ui::ButtonFlags {
                        active: false,
                        force_hover: false,
                        bold: true,
                    },
                    ClickAction::TranslateHistoryPage((cur_page + 1).min(total_pages - 1)),
                );
            }
            capsules.extend(hist_ui.capsules);
            texts.extend(hist_ui.texts);
            hitboxes.extend(hist_ui.hitboxes);
        }

        if settings {
            let cfg_y = panel_y;
            let pcfg = &domain.popup_cfg;
            let mut cfg_ui = UiFrame::new(s, &domain.theme.theme, domain.drawer.hovered_action);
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
            let p_mode = match TranslateMode::parse_or_default(&pcfg.mode) {
                TranslateMode::Deep => "LLM",
                other => other.short_label(),
            };
            let p_lang = TargetLang::parse_or_default(&pcfg.target).short_label();
            let tone = TranslateTone::parse_or_default(&pcfg.tone);
            let p_tone = lang.pick(tone.short_label(), tone.english_label());
            let p_alt = if pcfg.alt_mode { lang.pick("3안", "3") } else { lang.pick("1안", "1") };
            let p_dict = if pcfg.use_glossary { "ON" } else { "OFF" };
            let p_size = format!("{}px", pcfg.width);

            let col_gap = 6.0 * s;
            let col_w = (avail_w - cfg_pad * 2.0 - col_gap) * 0.5;
            let step = cfg_row_h + cfg_row_gap;
            let first = cfg_y + cfg_pad;
            let second = first + step * 4.0;
            let setup = &domain.translate.setup;
            let model = setup
                .profile
                .model(&setup.backend)
                .unwrap_or(lang.pick("자동", "Auto"));
            let effort = setup
                .profile
                .effort(&setup.backend)
                .map_or(lang.pick("자동", "Auto"), |e| e.display_name());
            for (title, y, width) in [
                (lang.pick("드로어 번역", "Drawer"), first, avail_w - 2.0 * inset),
                (lang.pick("커서 옆 팝업", "Cursor popup"), second, col_w + cfg_pad - inset),
            ] {
                cfg_ui.texts.push(TextItem {
                    spans: Vec::new(),
                    text: title.into(),
                    left: body_x + inset,
                    top: y + (cfg_row_h - ctrl_fs * 1.25) * 0.5,
                    width,
                    height: cfg_row_h,
                    font_size: ctrl_fs,
                    color: domain.theme.theme.text_secondary,
                    bold: true,
                    align: TextAlign::Left,
                    clip_y: None,
                });
            }
            let drawer_items = [
                (
                    format!("{} ▾", lang.pick(domain.translate.force_mode.drawer_label(), domain.translate.force_mode.short_label())),
                    ClickAction::TranslateToggleMode,
                ),
                (
                    format!("{} ▾", lang.pick(domain.translate.tone.drawer_label(), domain.translate.tone.english_label())),
                    ClickAction::TranslateCycleTone,
                ),
                (
                    format!("{} · {}", lang.pick("대안", "Options"), if domain.translate.alt_mode { 3 } else { 1 }),
                    ClickAction::TranslateToggleAlt,
                ),
                (
                    format!("{} · {}", lang.pick("내 사전", "Glossary"), domain.translate.glossary.len()),
                    ClickAction::TranslateToggleGlossary,
                ),
                (
                    super::popover::fit_label(
                        &format!("{} · {model}", setup.backend),
                        col_w - 12.0 * s,
                        11.0 * s * ui,
                    ),
                    ClickAction::Request(RequestAction::TranslationModel),
                ),
                (
                    format!("{} · {effort}", lang.pick("추론", "Effort")),
                    ClickAction::Request(RequestAction::TranslationEffort),
                ),
            ];
            for (idx, (label, action)) in drawer_items.into_iter().enumerate() {
                let x = body_x + cfg_pad + (idx % 2) as f32 * (col_w + col_gap);
                let y = first + cfg_row_h + (idx / 2) as f32 * step;
                cfg_ui.button_styled(
                    ButtonStyle::Ghost,
                    [x, y, col_w, cfg_row_h, ui_frame.radius_sm],
                    &label,
                    (11.0 * s * ui, domain.theme.theme.text_primary),
                    crate::ui::ButtonFlags {
                        active: false,
                        force_hover: false,
                        bold: false,
                    },
                    action,
                );
            }
            let editor_fs = ctx.metrics.caption.min((col_w - 8.0 * s) / 7.5);
            cfg_ui.button_styled(
                ButtonStyle::Secondary,
                [right - cfg_pad - col_w, second, col_w, cfg_row_h, ui_frame.radius_sm],
                lang.pick("전체 설정 열기", "All settings"),
                (editor_fs, domain.theme.theme.text_accent),
                crate::ui::ButtonFlags { active: false, force_hover: false, bold: true },
                ClickAction::OpenSettingsEditor(SettingsEditor::Popup),
            );
            let grid_top = second + cfg_row_h;

            let items = [
                (format!("{}: {p_mode}", lang.pick("엔진", "Engine")), ClickAction::PopupCycleMode),
                (format!("{}: {p_lang}", lang.pick("번역어", "Target")), ClickAction::PopupCycleTarget),
                (format!("{}: {p_tone}", lang.pick("말투", "Tone")), ClickAction::PopupCycleTone),
                (format!("{}: {p_alt}", lang.pick("대안", "Options")), ClickAction::PopupToggleAlt),
                (
                    format!("{}: {p_dict}", lang.pick("내사전", "Glossary")),
                    ClickAction::PopupToggleGlossary,
                ),
                (format!("{}: {p_size}", lang.pick("최대 너비", "Width")), ClickAction::PopupSizeCycle),
            ];
            for (idx, (lbl, act)) in items.into_iter().enumerate() {
                let row = idx / 2;
                let col = idx % 2;
                let bx = body_x + cfg_pad + (col as f32) * (col_w + col_gap);
                let by = grid_top + (row as f32) * (cfg_row_h + cfg_row_gap);
                cfg_ui.button_styled(
                    ButtonStyle::Ghost,
                    [bx, by, col_w, cfg_row_h, ui_frame.radius_sm],
                    &lbl,
                    (10.5 * s * ui, domain.theme.theme.text_primary),
                    crate::ui::ButtonFlags {
                        active: false,
                        force_hover: false,
                        bold: false,
                    },
                    act,
                );
            }

            let f_ry = grid_top + 3.0 * (cfg_row_h + cfg_row_gap);
            let f_lbl_w = col_w;
            cfg_ui.texts.push(TextItem {
                spans: Vec::new(),
                text: lang.pick("결과 글자 크기", "Result text size").to_string(),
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
                [f_ctrl_x, f_ry, step_w, cfg_row_h, ui_frame.radius_sm],
                "-",
                (12.0 * s * ui, domain.theme.theme.text_primary),
                crate::ui::ButtonFlags {
                    active: false,
                    force_hover: false,
                    bold: true,
                },
                ClickAction::PopupFontDec,
            );
            cfg_ui.texts.push(TextItem {
                spans: Vec::new(),
                text: format!("{} px", pcfg.font_size),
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
                [
                    f_ctrl_x + step_w + mid_w + 8.0 * s,
                    f_ry,
                    step_w,
                    cfg_row_h,
                    ui_frame.radius_sm,
                ],
                "+",
                (12.0 * s * ui, domain.theme.theme.text_primary),
                crate::ui::ButtonFlags {
                    active: false,
                    force_hover: false,
                    bold: true,
                },
                ClickAction::PopupFontInc,
            );

            let chrome_y = f_ry + step;
            cfg_ui.button_styled(
                ButtonStyle::Secondary,
                [body_x + cfg_pad, chrome_y, col_w, cfg_row_h, ui_frame.radius_sm],
                &format!("{}: {}", lang.pick("팝업 사용", "Popup"),
                    if pcfg.popup_enabled { lang.pick("켬", "On") } else { lang.pick("끔", "Off") }),
                (10.5 * s * ui, domain.theme.theme.text_primary),
                crate::ui::ButtonFlags {
                    active: pcfg.popup_enabled,
                    force_hover: false,
                    bold: pcfg.popup_enabled,
                },
                ClickAction::PopupToggleEnabled,
            );
            cfg_ui.button_styled(
                ButtonStyle::Secondary,
                [f_ctrl_x, chrome_y, col_w, cfg_row_h, ui_frame.radius_sm],
                &format!("{}: {}", lang.pick("메뉴 크게", "Large controls"),
                    if pcfg.large_chrome { lang.pick("켬", "On") } else { lang.pick("끔", "Off") }),
                (10.5 * s * ui, domain.theme.theme.text_primary),
                crate::ui::ButtonFlags {
                    active: pcfg.large_chrome,
                    force_hover: false,
                    bold: pcfg.large_chrome,
                },
                ClickAction::PopupToggleLargeChrome,
            );

            capsules.extend(cfg_ui.capsules);
            texts.extend(cfg_ui.texts);
            hitboxes.extend(cfg_ui.hitboxes);
        }
    }
    capsules.append(&mut ui_frame.capsules);
    icons.append(&mut ui_frame.icons);
    texts.append(&mut ui_frame.texts);
    hitboxes.append(&mut ui_frame.hitboxes);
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

#[cfg(test)]
mod geometry_tests {
    use super::*;
    #[test]
    fn source_expands_to_three_lines_then_caps_at_forty_five_percent() {
        let layout = |lines| translation_layout(90.0, 610.0, 28.0, 8.0, 0.0, lines, 17.5);
        assert_eq!(layout(1).source_height, layout(3).source_height);
        assert_eq!(layout(1).source_height, 60.0 + 3.0 * 17.5);
        assert!(layout(7).source_height > layout(3).source_height);
        let long = layout(500);
        assert_eq!(long.source_height, long.body_height * 0.45);
    }

    #[test]
    fn panels_and_text_never_move_the_action_row() {
        for height in [440.0, 600.0, 780.0] {
            for scale in [1.0, 2.0] {
                let layout = |n, panel| {
                    translation_layout(
                        90.0 * scale,
                        height * scale,
                        32.0 * scale,
                        8.0 * scale,
                        panel * scale,
                        n,
                        20.0 * scale,
                    )
                };
                let baseline = layout(1, 0.0);
                for panel in [60.0, 210.0, 270.0] {
                    let open = layout(80, panel);
                    assert_eq!(baseline.tools_y, open.tools_y);
                    assert!(open.panel_y + panel * scale < open.tools_y);
                    assert!(open.body_height + 90.0 * scale < open.panel_y);
                    assert!(open.source_height <= open.body_height * 0.5);
                }
            }
        }
    }
}
