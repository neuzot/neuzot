use crate::OutputTextBox;
use crate::renderer::{CapsuleInstance, IconItem, TextAlign, TextItem};
use crate::services::ai_backend::{AiEffort, AiModel};
use crate::state::DomainState;
use crate::state::ai_state::{AI_SLASH_COMMANDS, AuthPromptStatus};
use crate::ui::markdown::{
    MdBlock, estimate_wrapped_lines, measure_markdown_height, parse_markdown_streaming,
    render_markdown_blocks,
};
use crate::ui::popover::{
    PopoverAnchor, PopoverItem, PopoverList, PopoverPlacement, PopoverRenderCtx,
};
use crate::ui::tabs::TabDrawCtx;
use crate::ui::{ButtonStyle, ClickAction, UiFrame, selection_range_for_display};

struct ModelPopover {
    anchor: PopoverAnchor,
    selected: AiModel,
}

impl PopoverList for ModelPopover {
    fn anchor(&self) -> PopoverAnchor {
        self.anchor
    }

    fn items(&self) -> Vec<PopoverItem> {
        AiModel::ALL
            .iter()
            .enumerate()
            .map(|(idx, &m)| {
                PopoverItem::new(m.display_name(), ClickAction::AiSelectModel(idx))
                    .selected(m == self.selected)
            })
            .collect()
    }

    fn width_bounds(&self, scale: f32) -> (f32, f32) {
        (168.0 * scale, 224.0 * scale)
    }

    fn row_height(&self, scale: f32, ui: f32) -> f32 {
        (29.0 * scale * ui).clamp(26.0 * scale, 36.0 * scale)
    }

    fn font_size(&self, scale: f32, ui: f32) -> f32 {
        (11.5 * scale * ui).clamp(10.5 * scale, 14.0 * scale)
    }
}

struct EffortPopover {
    anchor: PopoverAnchor,
    selected: AiEffort,
    supports_xhigh: bool,
}

impl PopoverList for EffortPopover {
    fn anchor(&self) -> PopoverAnchor {
        self.anchor
    }

    fn items(&self) -> Vec<PopoverItem> {
        AiEffort::ALL
            .iter()
            .enumerate()
            .map(|(idx, &eff)| {
                let downgraded = eff == AiEffort::XHigh && !self.supports_xhigh;
                let lbl = if downgraded {
                    "XHigh → High"
                } else {
                    eff.display_name()
                };
                PopoverItem::new(lbl, ClickAction::AiSelectEffort(idx))
                    .selected(eff == self.selected)
                    .accent(eff.is_high_tier())
                    .muted(downgraded)
            })
            .collect()
    }

    fn width_bounds(&self, scale: f32) -> (f32, f32) {
        (140.0 * scale, 196.0 * scale)
    }

    fn row_height(&self, scale: f32, ui: f32) -> f32 {
        (29.0 * scale * ui).clamp(26.0 * scale, 36.0 * scale)
    }

    fn font_size(&self, scale: f32, ui: f32) -> f32 {
        (11.5 * scale * ui).clamp(10.5 * scale, 14.0 * scale)
    }
}

struct CommandPalettePopover<'a> {
    anchor: PopoverAnchor,
    filtered: &'a [usize],
    selected_row: usize,
    open_t: f32,
    open: bool,
}

impl PopoverList for CommandPalettePopover<'_> {
    fn anchor(&self) -> PopoverAnchor {
        self.anchor
    }

    fn items(&self) -> Vec<PopoverItem> {
        self.filtered
            .iter()
            .map(|&cmd_idx| {
                let (icon, label, prefix, _) = AI_SLASH_COMMANDS[cmd_idx];
                PopoverItem::new(
                    format!("{icon}   {label}"),
                    ClickAction::AiQuickPrompt(cmd_idx),
                )
                .subtitle(prefix)
            })
            .collect()
    }

    fn placement(&self) -> PopoverPlacement {
        PopoverPlacement::Above
    }

    fn width_bounds(&self, _scale: f32) -> (f32, f32) {
        (self.anchor.w, self.anchor.w)
    }

    fn open_progress(&self) -> f32 {
        self.open_t
    }

    fn interactive(&self) -> bool {
        self.open
    }

    fn active_row_hint(&self) -> Option<usize> {
        Some(self.selected_row)
    }

    fn row_height(&self, scale: f32, ui: f32) -> f32 {
        (34.0 * scale * ui).clamp(28.0 * scale, 42.0 * scale)
    }

    fn font_size(&self, scale: f32, ui: f32) -> f32 {
        (12.2 * scale * ui).clamp(11.0 * scale, 15.0 * scale)
    }
}

const SCRAMBLE_CHARS: &str = "!@#$%^&*()_+-=[]{}|;:,.<>?/~`░▒▓█▀▄■□▪▫●○◆◇◈◊※†‡";

/// Motion-style ScrambleText: reveals prefix characters linearly over 600ms while
/// scrambling remaining non-space characters with glyph noise.
fn scramble_text(target: &str, progress: f32, tick: u64) -> String {
    if progress >= 1.0 {
        return target.to_string();
    }
    let palette: Vec<char> = SCRAMBLE_CHARS.chars().collect();
    let chars: Vec<char> = target.chars().collect();
    let reveal = (progress.clamp(0.0, 1.0) * (chars.len() as f32)).floor() as usize;
    let mut out = String::with_capacity(target.len() * 2);
    for (i, &ch) in chars.iter().enumerate() {
        if i < reveal || ch == ' ' {
            out.push(ch);
        } else {
            // Fast deterministic xorshift per character & 33ms tick
            let mut x = tick
                .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                .wrapping_add((i as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9))
                ^ 0x94D0_49BB_1331_11EB;
            x ^= x >> 30;
            x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x ^= x >> 27;
            out.push(palette[(x as usize) % palette.len()]);
        }
    }
    out
}

pub(crate) fn draw_ai_tab(domain: &mut DomainState, ctx: &mut TabDrawCtx<'_>) {
    let s = ctx.s;
    let ui = ctx.ui;
    let avail_w = ctx.avail_w;
    let body_x = ctx.body_x;
    let body_y = ctx.body_y;
    let body_h = ctx.body_h;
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

    let ui_cfg = &domain.theme.ui_config;
    let is_light_top = domain.theme.theme.is_light > 0.5;
    let top_hairline = if is_light_top {
        [0.0, 0.0, 0.0, 0.08]
    } else {
        [1.0, 1.0, 1.0, 0.08]
    };

    // Raycast-style minimal top strip: History (N) ▾  |  + New  (zero box clutter)
    let top_bar_h = 28.0 * s * ui;
    let hist_lbl = if domain.ai.history_open {
        format!("← Back ({})", domain.ai.sessions.len())
    } else {
        format!("History ({}) ▾", domain.ai.sessions.len())
    };
    let hist_w = ((hist_lbl.chars().count() as f32 * 6.8) + 18.0).clamp(84.0, 140.0) * s * ui;
    ui_frame.button_styled(
        ButtonStyle::Ghost,
        body_x,
        body_y,
        hist_w,
        top_bar_h,
        6.0 * s,
        &hist_lbl,
        11.0 * s * ui,
        if domain.ai.history_open {
            domain.theme.theme.text_accent
        } else {
            domain.theme.theme.text_secondary
        },
        domain.ai.history_open,
        false,
        domain.ai.history_open,
        ClickAction::AiToggleHistory,
    );

    let new_w = 58.0 * s * ui;
    ui_frame.button_styled(
        ButtonStyle::Ghost,
        body_x + avail_w - new_w,
        body_y,
        new_w,
        top_bar_h,
        6.0 * s,
        "+ New",
        11.0 * s * ui,
        domain.theme.theme.text_secondary,
        false,
        false,
        false,
        ClickAction::AiClear,
    );

    let top_div_y = body_y + top_bar_h + 3.0 * s;
    ui_frame.surface(
        body_x,
        top_div_y,
        avail_w,
        1.0 * s,
        0.0,
        0.0,
        top_hairline,
        [0.0; 4],
        0.0,
        0.0,
    );

    let body_y = top_div_y + 6.0 * s;
    let body_h = (body_h - (top_bar_h + 10.0 * s)).max(120.0 * s);

    // Raycast-style AI Chat Session History panel
    if domain.ai.history_open {
        domain.drawer.active_input_box = None;
        let row_h = 44.0 * s * ui;
        let max_rows = ((body_h - 12.0 * s) / row_h).floor().max(1.0) as usize;
        if domain.ai.sessions.is_empty() {
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: "저장된 채팅 세션이 없습니다. 대화를 완료하거나 + New를 누르면 자동 저장됩니다."
                    .to_string(),
                left: body_x + 12.0 * s,
                top: body_y + 28.0 * s,
                width: (avail_w - 24.0 * s).max(80.0 * s),
                height: 40.0 * s,
                font_size: 12.0 * s * ui,
                color: domain.theme.theme.text_secondary,
                bold: false,
                align: TextAlign::Center,
                clip_y: None,
            });
        } else {
            for (idx, sess) in domain.ai.sessions.iter().take(max_rows).enumerate() {
                let ry = body_y + (idx as f32) * row_h;
                let del_w = 28.0 * s * ui;
                let load_w = (avail_w - del_w - 6.0 * s).max(100.0 * s);
                let is_active_sess =
                    domain.ai.active_session_id.as_deref() == Some(sess.id.as_str());
                let is_hov =
                    domain.drawer.hovered_action == Some(ClickAction::AiLoadSession(idx));
                if is_active_sess || is_hov {
                    ui_frame.surface(
                        body_x,
                        ry + 1.0 * s,
                        load_w,
                        row_h - 2.0 * s,
                        8.0 * s,
                        0.0,
                        if is_light_top {
                            [0.0, 0.0, 0.0, if is_active_sess { 0.06 } else { 0.035 }]
                        } else {
                            [1.0, 1.0, 1.0, if is_active_sess { 0.085 } else { 0.045 }]
                        },
                        [0.0; 4],
                        0.0,
                        0.0,
                    );
                }
                let title_disp: String = if sess.title.chars().count() > 38 {
                    let mut t: String = sess.title.chars().take(37).collect();
                    t.push('…');
                    t
                } else {
                    sess.title.clone()
                };
                ui_frame.texts.push(TextItem {
                    spans: Vec::new(),
                    text: title_disp,
                    left: body_x + 10.0 * s,
                    top: ry + 7.0 * s,
                    width: (load_w - 20.0 * s).max(60.0 * s),
                    height: 18.0 * s * ui,
                    font_size: 12.5 * s * ui,
                    color: if is_active_sess {
                        domain.theme.theme.text_accent
                    } else {
                        domain.theme.theme.text_primary
                    },
                    bold: is_active_sess,
                    align: TextAlign::Left,
                    clip_y: None,
                });
                let meta = format!("{} · {} msgs", sess.model, sess.messages.len());
                ui_frame.texts.push(TextItem {
                    spans: Vec::new(),
                    text: meta,
                    left: body_x + 10.0 * s,
                    top: ry + 24.0 * s,
                    width: (load_w - 20.0 * s).max(60.0 * s),
                    height: 16.0 * s * ui,
                    font_size: 10.5 * s * ui,
                    color: domain.theme.theme.text_secondary,
                    bold: false,
                    align: TextAlign::Left,
                    clip_y: None,
                });
                ui_frame.hitbox_px(body_x, ry, load_w, row_h, ClickAction::AiLoadSession(idx));

                ui_frame.button_styled(
                    ButtonStyle::Ghost,
                    body_x + load_w + 4.0 * s,
                    ry + (row_h - 24.0 * s) * 0.5,
                    del_w,
                    24.0 * s,
                    6.0 * s,
                    "×",
                    12.5 * s * ui,
                    domain.theme.theme.text_secondary,
                    false,
                    false,
                    false,
                    ClickAction::AiDeleteSession(idx),
                );
            }
        }
        capsules.extend(ui_frame.capsules);
        icons.extend(ui_frame.icons);
        texts.extend(ui_frame.texts);
        hitboxes.extend(ui_frame.hitboxes);
        return;
    }

    let chat_my = ui_cfg.chat_margin_y.clamp(0.0, 48.0) * s;
    let in_pad = ui_cfg.input_padding.clamp(14.0, 24.0) * s;
    let out_pad = ui_cfg.output_padding.clamp(4.0, 48.0) * s;
    let in_rad = 12.0 * s;

    let has_messages = !domain.ai.messages.is_empty()
        || !domain.ai.streaming.trim().is_empty()
        || !domain.ai.error.trim().is_empty()
        || domain.ai.auth_prompt.is_some();
    let has_attachments = !domain.ai.attachments.is_empty();
    let att_row_h = if has_attachments { 30.0 * s * ui } else { 0.0 };
    let toolbar_h = 34.0 * s * ui;
    let base_input_h = (ui_cfg.input_h * ui).clamp(108.0, 180.0) * s + att_row_h;

    // Empty State: Animated AI Chat처럼 화면 중앙에 히어로 + 유리 입력 카드 + 4개 퀵 커맨드 배치
    let is_wide_chips = avail_w >= 430.0 * s;
    let qc_h = 30.0 * s * ui;
    let qc_gap = 8.0 * s;
    let qc_total_h = if is_wide_chips {
        qc_h
    } else {
        qc_h * 2.0 + qc_gap
    };

    let (input_x, input_y, input_w, input_h) = if !has_messages {
        let card_w = (avail_w * 0.85).max(620.0 * s).min(avail_w);
        let card_h = (base_input_h - att_row_h).clamp(132.0 * s, 168.0 * s) + att_row_h;
        let card_x = body_x + (avail_w - card_w) * 0.5;

        let elapsed_s = domain.drawer.anim_hero_scramble_epoch.elapsed().as_secs_f32();
        let loop_on = domain.theme.ui_config.ai_hero_loop_refresh;
        let hero_words = &domain.theme.ui_config.ai_hero_words;
        let active_t = (elapsed_s - 1.5).max(0.0);
        let hero_target: &str = if !hero_words.is_empty() {
            let w_idx = if loop_on && elapsed_s >= 1.5 {
                ((active_t / 5.0) as usize) % hero_words.len()
            } else {
                0
            };
            hero_words[w_idx].as_str()
        } else {
            "Welcome to the Matrix, Neo."
        };
        let hero_chars = hero_target.chars().count().max(1) as f32;
        let fit_fs = (card_w * 0.92) / (hero_chars * 0.62);
        let hero_title_fs = (26.0 * s * ui).min(fit_fs).clamp(16.0 * s, 36.0 * s);
        let hero_block_h = hero_title_fs * 1.35 + 24.0 * s;
        let stack_h = hero_block_h + card_h + 16.0 * s + qc_total_h;
        let stack_top = body_y + ((body_h - stack_h) * 0.44).max(18.0 * s);
        let progress = if elapsed_s < 1.5 {
            1.0
        } else {
            let cycle_s = if loop_on { active_t % 5.0 } else { active_t };
            (cycle_s / 1.0).min(1.0)
        };
        let tick = ((elapsed_s * 30.0) as u64).wrapping_add(1);
        let hero_disp = scramble_text(hero_target, progress, tick);

        texts.push(TextItem {
            spans: vec![crate::renderer::TextSpan {
                text: hero_disp.clone(),
                bold: false,
                italic: false,
                mono: false,
                color: Some(domain.theme.theme.text_primary),
            }],
            text: hero_disp,
            left: card_x,
            top: stack_top,
            width: card_w,
            height: hero_title_fs * 1.35,
            font_size: hero_title_fs,
            color: domain.theme.theme.text_primary,
            bold: false,
            align: TextAlign::Center,
            clip_y: None,
        });
        /*
        let hero_sub_fs = (12.0 * s * ui).clamp(10.5 * s, 16.0 * s);
        texts.push(TextItem {
            spans: Vec::new(),
            text: "Type a command or ask a question".to_string(),
            left: card_x,
            top: stack_top + hero_title_fs * 1.35 + 4.0 * s,
            width: card_w,
            height: hero_sub_fs * 1.35,
            font_size: hero_sub_fs,
            color: domain.theme.theme.text_secondary,
            bold: false,
            align: TextAlign::Center,
            clip_y: None,
        });
        */

        let card_y = stack_top + hero_block_h;
        (card_x, card_y, card_w, card_h)
    } else {
        (
            body_x,
            body_y + body_h - base_input_h,
            avail_w,
            base_input_h,
        )
    };

    // Raycast-faithful whisper-soft translucent input surface (no heavy opaque box)
    let is_light = domain.theme.theme.is_light > 0.5;
    let input_bg = if is_light {
        [0.0, 0.0, 0.0, 0.03]
    } else {
        [1.0, 1.0, 1.0, 0.008]
    };
    let card_border = if is_light {
        [0.0, 0.0, 0.0, 0.10]
    } else {
        [1.0, 1.0, 1.0, 0.024]
    };

    ui_frame.surface(
        input_x,
        input_y,
        input_w,
        input_h,
        in_rad,
        1.0 * s,
        input_bg,
        card_border,
        0.0,
        0.0,
    );

    let input_is_empty = domain.ai.input.text.is_empty() && ime_preedit.is_empty();
    let has_sendable = !input_is_empty || has_attachments;
    let input_fs = (ui_cfg.input_font_size * ui).clamp(11.5, 22.0) * s;
    let toolbar_y = input_y + input_h - in_pad * 0.75 - toolbar_h;
    let div_y = toolbar_y - 8.0 * s;
    let att_y = div_y - att_row_h;
    let input_text_left = input_x + in_pad;
    let input_text_top = input_y + in_pad;
    let input_text_w = (input_w - in_pad * 2.0).max(40.0 * s);
    let input_text_h = (att_y - input_text_top - 4.0 * s).max(24.0 * s);
    domain.drawer.active_input_box = Some((
        input_text_left,
        input_text_top,
        input_text_w,
        input_text_h,
        input_fs,
    ));
    let (input_disp, input_cursor_byte) = if input_is_empty {
        let placeholder = if domain.ai.is_waiting_auth_code() {
            "인증 코드를 붙여넣고 Enter를 누르세요...".to_string()
        } else {
            format!("Ask {} a question...", domain.ai.model.display_name())
        };
        (placeholder, 0)
    } else {
        rice_input::format_input_text(&domain.ai.input.text, domain.ai.input.cursor, ime_preedit)
    };
    let (cx, cy) = if input_is_empty {
        domain.ai.input_scroll = 0.0;
        (0.0, 0.0)
    } else {
        let pos = measurer.measure_cursor_offset(
            &input_disp,
            input_cursor_byte,
            input_text_w,
            100_000.0,
            input_fs,
        );
        let line_h = input_fs * 1.25;
        if pos.1 < domain.ai.input_scroll {
            domain.ai.input_scroll = pos.1;
        } else if pos.1 + line_h > domain.ai.input_scroll + input_text_h {
            domain.ai.input_scroll = pos.1 + line_h - input_text_h;
        }
        domain.ai.input_scroll = domain.ai.input_scroll.max(0.0);
        pos
    };
    let in_scroll = domain.ai.input_scroll;
    *desired_ime_rect_ref = Some([
        input_text_left + cx.max(0.0),
        (input_text_top + cy - in_scroll).clamp(input_text_top, input_text_top + input_text_h),
        2.0 * s,
        input_fs * 1.25,
    ]);
    if !input_is_empty
        && let Some((sel_s, sel_e)) = selection_range_for_display(&domain.ai.input, ime_preedit)
    {
        let rects = measurer.measure_selection_range_rects(
            &input_disp,
            input_text_w,
            100_000.0,
            input_fs,
            sel_s,
            sel_e,
        );
        for [rx, ry, rw, rh] in rects {
            let top = (input_text_top + ry - in_scroll).max(input_text_top);
            let bot = (input_text_top + ry - in_scroll + rh).min(input_text_top + input_text_h);
            if bot > top {
                ui_frame.surface(
                    input_text_left + rx - 2.0 * s,
                    top,
                    rw + 4.0 * s,
                    bot - top,
                    3.0 * s,
                    0.0,
                    sel_bg_col,
                    sel_bg_col,
                    0.0,
                    0.0,
                );
            }
        }
    }
    if focused && (cursor_vis || !ime_preedit.is_empty()) {
        let cur_y = input_text_top + cy - in_scroll + input_fs * 0.08;
        let cur_h = input_fs * 1.15;
        if cur_y + cur_h >= input_text_top && cur_y <= input_text_top + input_text_h {
            let clipped_y = cur_y.max(input_text_top);
            let clipped_bot = (cur_y + cur_h).min(input_text_top + input_text_h);
            ui_frame.surface(
                input_text_left + cx,
                clipped_y,
                1.5 * s,
                (clipped_bot - clipped_y).max(2.0 * s),
                0.5 * s,
                0.0,
                cursor_bar_col,
                cursor_bar_col,
                0.0,
                0.0,
            );
        }
    }
    texts.push(TextItem {
        spans: Vec::new(),
        text: input_disp,
        left: input_text_left,
        top: input_text_top - in_scroll,
        width: input_text_w,
        height: 100_000.0,
        font_size: input_fs,
        color: if input_is_empty {
            domain.theme.theme.text_secondary
        } else {
            domain.theme.theme.text_primary
        },
        bold: false,
        align: TextAlign::Left,
        clip_y: Some([input_text_top, input_text_top + input_text_h]),
    });

    // 첨부 파일 필 칩 행 (clip-1.txt ×)
    if has_attachments {
        let mut ax = input_text_left;
        let att_h = 22.0 * s * ui;
        let att_fs = 10.5 * s * ui;
        for (aidx, att) in domain.ai.attachments.iter().enumerate() {
            let lbl = format!("{}  ×", att.label);
            let aw = (lbl.chars().count() as f32 * att_fs * 0.62 + 16.0 * s).min(150.0 * s);
            if ax + aw > input_x + input_w - in_pad {
                break;
            }
            ui_frame.button_styled(
                ButtonStyle::Subtle,
                ax,
                att_y + 2.0 * s,
                aw,
                att_h,
                6.0 * s,
                &lbl,
                att_fs,
                domain.theme.theme.text_secondary,
                false,
                false,
                false,
                ClickAction::AiRemoveAttachment(aidx),
            );
            ax += aw + 6.0 * s;
        }
    }

    // 하단 컴포저 툴바: 좌측 초미니멀 Ghost 아이콘([+] [⌘]) · 미세 구분선 · [agy ▾] [General ▾] ([Clear]) / 우측 원형 CTA([↑] / [■])
    let btn_h = (toolbar_h * 0.88).clamp(26.0 * s, 32.0 * s);
    let btn_y = toolbar_y + (toolbar_h - btn_h) * 0.5;
    let pill_rad = btn_h * 0.5;
    let accent = domain.theme.theme.accent;
    let accent_pill_bg = [accent[0], accent[1], accent[2], 0.14];
    let accent_pill_border = [accent[0], accent[1], accent[2], 0.30];
    let sep_col = if is_light {
        [0.0, 0.0, 0.0, 0.10]
    } else {
        [1.0, 1.0, 1.0, 0.10]
    };

    // 우측 원형 전송/중지 버튼 좌표를 먼저 계산해 좌측 버튼과 겹치지 않게 보장
    let is_auth_inject =
        domain.ai.generating && domain.ai.is_waiting_auth_code() && !input_is_empty;
    let send_h = (toolbar_h * 0.90).clamp(28.0 * s, 32.0 * s);
    let send_w = if is_auth_inject {
        (68.0 * s * ui).clamp(60.0 * s, 84.0 * s)
    } else {
        send_h
    };
    let send_x = input_x + input_w - in_pad - send_w;
    let send_y = toolbar_y + (toolbar_h - send_h) * 0.5;
    let left_limit_x = send_x - 8.0 * s;

    let mut tx = input_text_left - 2.0 * s;

    // 1) 파일 첨부 (Lucide paperclip.svg) 원형 Ghost 아이콘 버튼
    let attach_hov = ui_frame.hover_factor(ClickAction::AiAttachFile, false);
    let attach_fg = if domain.drawer.hovered_action == Some(ClickAction::AiAttachFile)
        || has_attachments
    {
        domain.theme.theme.text_primary
    } else {
        domain.theme.theme.text_secondary
    };
    ui_frame.surface(
        tx,
        btn_y,
        btn_h,
        btn_h,
        pill_rad,
        0.0,
        [0.0, 0.0, 0.0, 0.0],
        domain.theme.theme.hairline_border,
        0.0,
        attach_hov,
    );
    let tb_icon_sz = (14.5 * s * ui).clamp(13.0 * s, btn_h * 0.56);
    ui_frame.lucide_icon(
        "paperclip",
        attach_fg,
        tx + (btn_h - tb_icon_sz) * 0.5,
        btn_y + (btn_h - tb_icon_sz) * 0.5,
        tb_icon_sz,
    );
    ui_frame.hitbox_px(tx, btn_y, btn_h, btn_h, ClickAction::AiAttachFile);
    if has_attachments {
        let dot_sz = 5.0 * s;
        ui_frame.surface(
            tx + btn_h - dot_sz - 2.5 * s,
            btn_y + 2.5 * s,
            dot_sz,
            dot_sz,
            dot_sz * 0.5,
            0.0,
            accent,
            [0.0; 4],
            0.0,
            0.0,
        );
    }
    tx += btn_h + 2.0 * s;

    // 2) 슬래시 커맨드 팔레트 (Lucide command.svg) 원형 Ghost / 활성 액센트 틴트 버튼
    let cmd_open = domain.ai.is_cmd_palette_visible();
    let cmd_hov = ui_frame.hover_factor(ClickAction::AiToggleCmdPalette, false);
    let cmd_fg = if cmd_open {
        domain.theme.theme.text_accent
    } else if domain.drawer.hovered_action == Some(ClickAction::AiToggleCmdPalette) {
        domain.theme.theme.text_primary
    } else {
        domain.theme.theme.text_secondary
    };
    let cmd_icon_sz = (14.0 * s * ui).clamp(12.5 * s, btn_h * 0.54);
    if cmd_open {
        ui_frame.surface(
            tx,
            btn_y,
            btn_h,
            btn_h,
            pill_rad,
            1.0 * s,
            accent_pill_bg,
            accent_pill_border,
            0.25,
            cmd_hov,
        );
    } else {
        ui_frame.surface(
            tx,
            btn_y,
            btn_h,
            btn_h,
            pill_rad,
            0.0,
            [0.0, 0.0, 0.0, 0.0],
            domain.theme.theme.hairline_border,
            0.0,
            cmd_hov,
        );
    }
    ui_frame.lucide_icon(
        "command",
        cmd_fg,
        tx + (btn_h - cmd_icon_sz) * 0.5,
        btn_y + (btn_h - cmd_icon_sz) * 0.5,
        cmd_icon_sz,
    );
    ui_frame.hitbox_px(tx, btn_y, btn_h, btn_h, ClickAction::AiToggleCmdPalette);
    tx += btn_h + 6.0 * s;

    // 3) 아이콘 그룹과 모델/모드 그룹 사이 미세 1px 세로 구분선
    let sep_h = 14.0 * s;
    ui_frame.surface(
        tx,
        btn_y + (btn_h - sep_h) * 0.5,
        1.0 * s,
        sep_h,
        0.5 * s,
        0.0,
        sep_col,
        [0.0; 4],
        0.0,
        0.0,
    );
    tx += 7.0 * s;

    // 4) LLM 모델 선택기 (예: Neon 4.0 ▾, Opus 5.5 ▾)
    let chip_fs = (11.5 * s * ui).clamp(10.5 * s, btn_h * 0.46);
    let model_lbl = format!("{} ▾", domain.ai.model.display_name());
    let model_w = (model_lbl.chars().count() as f32 * chip_fs * 0.60 + 18.0 * s).max(66.0 * s);
    let model_btn_x = tx;
    let model_open = domain.ai.model_menu_open;
    if tx + model_w <= left_limit_x {
        if model_open {
            let m_hov = ui_frame.hover_factor(ClickAction::AiToggleModelMenu, false);
            ui_frame.surface(
                tx,
                btn_y,
                model_w,
                btn_h,
                pill_rad,
                1.0 * s,
                accent_pill_bg,
                accent_pill_border,
                0.20,
                m_hov,
            );
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: model_lbl,
                left: tx,
                top: btn_y + (btn_h - chip_fs * 1.25) * 0.5,
                width: model_w,
                height: btn_h,
                font_size: chip_fs,
                color: domain.theme.theme.text_accent,
                bold: true,
                align: TextAlign::Center,
                clip_y: None,
            });
            ui_frame.hitbox_px(tx, btn_y, model_w, btn_h, ClickAction::AiToggleModelMenu);
        } else {
            let model_fg = if domain.drawer.hovered_action == Some(ClickAction::AiToggleModelMenu) {
                domain.theme.theme.text_primary
            } else {
                domain.theme.theme.text_secondary
            };
            ui_frame.button_styled(
                ButtonStyle::Ghost,
                tx,
                btn_y,
                model_w,
                btn_h,
                pill_rad,
                &model_lbl,
                chip_fs,
                model_fg,
                false,
                false,
                false,
                ClickAction::AiToggleModelMenu,
            );
        }
        tx += model_w + 2.0 * s;
    }

    // 5) 추론 깊이 선택기 (Low / Medium / High / XHigh ▾ — High/XHigh일 때 은은한 액센트 도트)
    let effort = domain.ai.effort;
    let effort_high = effort.is_high_tier();
    let effort_open = domain.ai.effort_menu_open;
    let effort_lbl = format!("{} ▾", effort.display_name());
    let dot_extra = if effort_high { 10.0 * s } else { 0.0 };
    let effort_w =
        (effort_lbl.chars().count() as f32 * chip_fs * 0.60 + 16.0 * s + dot_extra).max(56.0 * s);
    let effort_btn_x = tx;
    if tx + effort_w <= left_limit_x {
        if effort_high || effort_open {
            let e_hov = ui_frame.hover_factor(ClickAction::AiToggleEffortMenu, false);
            ui_frame.surface(
                tx,
                btn_y,
                effort_w,
                btn_h,
                pill_rad,
                1.0 * s,
                accent_pill_bg,
                accent_pill_border,
                0.20,
                e_hov,
            );
            if effort_high {
                let dot_sz = 5.5 * s;
                ui_frame.surface(
                    tx + 9.0 * s,
                    btn_y + (btn_h - dot_sz) * 0.5,
                    dot_sz,
                    dot_sz,
                    dot_sz * 0.5,
                    0.0,
                    accent,
                    [0.0; 4],
                    0.0,
                    0.0,
                );
            }
            let txt_left = if effort_high { tx + 16.0 * s } else { tx };
            let txt_w = if effort_high {
                effort_w - 22.0 * s
            } else {
                effort_w
            };
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: effort_lbl,
                left: txt_left,
                top: btn_y + (btn_h - chip_fs * 1.25) * 0.5,
                width: txt_w,
                height: btn_h,
                font_size: chip_fs,
                color: domain.theme.theme.text_accent,
                bold: true,
                align: TextAlign::Center,
                clip_y: None,
            });
            ui_frame.hitbox_px(tx, btn_y, effort_w, btn_h, ClickAction::AiToggleEffortMenu);
        } else {
            let effort_fg = if domain.drawer.hovered_action == Some(ClickAction::AiToggleEffortMenu) {
                domain.theme.theme.text_primary
            } else {
                domain.theme.theme.text_secondary
            };
            ui_frame.button_styled(
                ButtonStyle::Ghost,
                tx,
                btn_y,
                effort_w,
                btn_h,
                pill_rad,
                &effort_lbl,
                chip_fs,
                effort_fg,
                false,
                false,
                false,
                ClickAction::AiToggleEffortMenu,
            );
        }
        tx += effort_w + 2.0 * s;
    }

    // 6) 대화 초기화 (Lucide trash.svg) — 대화 있을 때만, 우측 버튼과 충돌 없을 때 표시
    if has_messages && tx + btn_h <= left_limit_x {
        let clr_hov = ui_frame.hover_factor(ClickAction::AiClear, false);
        let clr_fg = if domain.drawer.hovered_action == Some(ClickAction::AiClear) {
            domain.theme.theme.text_primary
        } else {
            domain.theme.theme.text_secondary
        };
        ui_frame.surface(
            tx,
            btn_y,
            btn_h,
            btn_h,
            pill_rad,
            0.0,
            [0.0, 0.0, 0.0, 0.0],
            domain.theme.theme.hairline_border,
            0.0,
            clr_hov,
        );
        let trash_sz = (14.0 * s * ui).clamp(12.5 * s, btn_h * 0.54);
        ui_frame.lucide_icon(
            "trash",
            clr_fg,
            tx + (btn_h - trash_sz) * 0.5,
            btn_y + (btn_h - trash_sz) * 0.5,
            trash_sz,
        );
        ui_frame.hitbox_px(tx, btn_y, btn_h, btn_h, ClickAction::AiClear);
    }

    // 7) 우측 원형 Primary CTA (Lucide arrow-up.svg / square.svg / [↳ 주입])
    let s_hover_f = ui_frame.hover_factor(ClickAction::AiSendOrStop, false);
    let solid_bg = if is_light {
        [0.10, 0.11, 0.13, 0.96]
    } else {
        [0.96, 0.96, 0.97, 0.96]
    };
    let solid_fg = if is_light {
        glyphon::Color::rgb(0xFF, 0xFF, 0xFF)
    } else {
        glyphon::Color::rgb(0x11, 0x12, 0x15)
    };

    if is_auth_inject {
        ui_frame.surface(
            send_x,
            send_y,
            send_w,
            send_h,
            send_h * 0.5,
            0.0,
            solid_bg,
            [0.0; 4],
            0.85,
            s_hover_f,
        );
        let inj_fs = (11.5 * s * ui).clamp(10.5 * s, send_h * 0.44);
        texts.push(TextItem {
            spans: Vec::new(),
            text: "↳ 주입".to_string(),
            left: send_x,
            top: send_y + (send_h - inj_fs * 1.25) * 0.5,
            width: send_w,
            height: send_h,
            font_size: inj_fs,
            color: solid_fg,
            bold: true,
            align: TextAlign::Center,
            clip_y: None,
        });
    } else if domain.ai.generating {
        // 생성 중: 고대비 원형 + Lucide square.svg
        ui_frame.surface(
            send_x,
            send_y,
            send_w,
            send_h,
            send_h * 0.5,
            0.0,
            solid_bg,
            [0.0; 4],
            0.70,
            s_hover_f,
        );
        let sq = (send_h * 0.44).clamp(11.0 * s, 14.0 * s);
        ui_frame.lucide_icon(
            "square",
            solid_fg,
            send_x + (send_w - sq) * 0.5,
            send_y + (send_h - sq) * 0.5,
            sq,
        );
    } else if has_sendable {
        // 입력 있음: 고대비 원형 + Lucide arrow-up.svg
        ui_frame.surface(
            send_x,
            send_y,
            send_w,
            send_h,
            send_h * 0.5,
            0.0,
            solid_bg,
            [0.0; 4],
            if domain.drawer.submit_armed { 1.0 } else { 0.45 },
            s_hover_f,
        );
        let arr_sz = (send_h * 0.54).clamp(14.0 * s, 18.0 * s);
        ui_frame.lucide_icon(
            "arrow-up",
            solid_fg,
            send_x + (send_w - arr_sz) * 0.5,
            send_y + (send_h - arr_sz) * 0.5,
            arr_sz,
        );
    } else {
        // 입력 비어 있음: 저대비 반투명 원형 + muted Lucide arrow-up.svg
        let idle_bg = if is_light {
            [0.0, 0.0, 0.0, 0.07]
        } else {
            [1.0, 1.0, 1.0, 0.015]
        };
        ui_frame.surface(
            send_x,
            send_y,
            send_w,
            send_h,
            send_h * 0.5,
            0.0,
            idle_bg,
            [0.0; 4],
            0.0,
            s_hover_f * 0.5,
        );
        let arr_sz = (send_h * 0.52).clamp(13.5 * s, 17.5 * s);
        ui_frame.lucide_icon(
            "arrow-up",
            domain.theme.theme.text_secondary,
            send_x + (send_w - arr_sz) * 0.5,
            send_y + (send_h - arr_sz) * 0.5,
            arr_sz,
        );
    }
    ui_frame.hitbox_px(send_x, send_y, send_w, send_h, ClickAction::AiSendOrStop);

    // Empty State 하단 4개 퀵 커맨드 버튼 행 (Raycast 극세 반투명 글래스 칩)
    if !has_messages {
        let qc_y = input_y + input_h + 14.0 * s;
        let qc_fs = (12.5 * s * ui).clamp(11.0 * s, 16.0 * s);
        let chip_bg = if is_light {
            [0.0, 0.0, 0.0, 0.03]
        } else {
            [1.0, 1.0, 1.0, 0.007]
        };
        let chip_bd = if is_light {
            [0.0, 0.0, 0.0, 0.10]
        } else {
            [1.0, 1.0, 1.0, 0.022]
        };
        if is_wide_chips {
            let max_chip_w = ((input_w - qc_gap * 3.0) / 4.0).max(60.0 * s);
            let chip_widths: Vec<f32> = AI_SLASH_COMMANDS
                .iter()
                .map(|(icon, label, _, _)| {
                    let lbl = format!("{icon}   {label}");
                    (lbl.chars().count() as f32 * qc_fs * 0.62 + 24.0 * s)
                        .clamp(82.0 * s, max_chip_w)
                })
                .collect();
            let total_w: f32 =
                chip_widths.iter().sum::<f32>() + qc_gap * ((AI_SLASH_COMMANDS.len() - 1) as f32);
            let mut qx = input_x + ((input_w - total_w) * 0.5).max(0.0);
            for (idx, (icon, label, _, _)) in AI_SLASH_COMMANDS.iter().enumerate() {
                let cw = chip_widths[idx];
                let action = ClickAction::AiQuickPrompt(idx);
                let is_hovered = domain.drawer.hovered_action == Some(action);
                let fg = if is_hovered {
                    domain.theme.theme.text_primary
                } else {
                    domain.theme.theme.text_secondary
                };
                ui_frame.surface(
                    qx,
                    qc_y,
                    cw,
                    qc_h,
                    8.0 * s,
                    1.0 * s,
                    chip_bg,
                    chip_bd,
                    0.0,
                    if is_hovered { 0.5 } else { 0.0 },
                );
                ui_frame.button_styled(
                    ButtonStyle::Ghost,
                    qx,
                    qc_y,
                    cw,
                    qc_h,
                    8.0 * s,
                    &format!("{icon}   {label}"),
                    qc_fs,
                    fg,
                    false,
                    false,
                    false,
                    action,
                );
                qx += cw + qc_gap;
            }
        } else {
            let col_w = ((input_w - qc_gap) * 0.5).min(156.0 * s);
            let row_w = col_w * 2.0 + qc_gap;
            let base_x = input_x + ((input_w - row_w) * 0.5).max(0.0);
            for (idx, (icon, label, _, _)) in AI_SLASH_COMMANDS.iter().enumerate() {
                let col = idx % 2;
                let row = idx / 2;
                let qx = base_x + (col as f32) * (col_w + qc_gap);
                let qy = qc_y + (row as f32) * (qc_h + qc_gap);
                let action = ClickAction::AiQuickPrompt(idx);
                let is_hovered = domain.drawer.hovered_action == Some(action);
                let fg = if is_hovered {
                    domain.theme.theme.text_primary
                } else {
                    domain.theme.theme.text_secondary
                };
                ui_frame.surface(
                    qx,
                    qy,
                    col_w,
                    qc_h,
                    8.0 * s,
                    1.0 * s,
                    chip_bg,
                    chip_bd,
                    0.0,
                    if is_hovered { 0.5 } else { 0.0 },
                );
                ui_frame.button_styled(
                    ButtonStyle::Ghost,
                    qx,
                    qy,
                    col_w,
                    qc_h,
                    8.0 * s,
                    &format!("{icon}   {label}"),
                    qc_fs,
                    fg,
                    false,
                    false,
                    false,
                    action,
                );
            }
        }
    }

    capsules.extend(ui_frame.capsules.drain(..));
    icons.extend(ui_frame.icons.drain(..));
    texts.extend(ui_frame.texts.drain(..));
    hitboxes.extend(ui_frame.hitboxes.drain(..));

    // Liquid Glass 인라인 OAuth 인증 카드 (입력창 바로 위)
    let mut feed_bottom_y = input_y;
    if let Some(auth) = domain.ai.auth_prompt.clone() {
        let auth_pad = 10.0 * s;
        let auth_btn_h = (28.0 * s * ui).clamp(24.0 * s, 34.0 * s);
        let auth_title_fs = (11.5 * s * ui).clamp(10.0 * s, 15.0 * s);
        let auth_hint_fs = (10.5 * s * ui).clamp(9.5 * s, 13.5 * s);
        let auth_h = auth_pad * 2.0 + auth_title_fs * 1.3 + auth_hint_fs * 1.25 + 10.0 * s + auth_btn_h;
        let auth_x = input_x;
        let auth_w = input_w;
        let auth_y = (input_y - auth_h - 8.0 * s).max(body_y + 4.0 * s);
        feed_bottom_y = auth_y;

        let mut a_ui = UiFrame::new(s, &domain.theme.theme, domain.drawer.hovered_action)
            .with_hover_t(domain.drawer.anim_hover_t);
        let mut auth_bg = domain.theme.theme.bg_surface_high;
        auth_bg[3] = auth_bg[3].max(0.92);
        let (status_col, status_title) = match auth.status {
            AuthPromptStatus::WaitingCode => (
                domain.theme.theme.warning,
                "󰌆  agy OAuth 인증 대기".to_string(),
            ),
            AuthPromptStatus::CodeSent => (
                domain.theme.theme.success,
                "✓  인증 코드 전송됨".to_string(),
            ),
            AuthPromptStatus::ProcessExited => (
                domain.theme.theme.danger,
                "󰀦  agy 인증 세션 종료됨".to_string(),
            ),
        };
        let auth_border = [status_col[0], status_col[1], status_col[2], 0.45];
        a_ui.surface(
            auth_x,
            auth_y,
            auth_w,
            auth_h,
            12.0 * s,
            1.2 * s,
            auth_bg,
            auth_border,
            0.22,
            0.0,
        );

        let dot_sz = 6.5 * s;
        let title_y = auth_y + auth_pad;
        a_ui.surface(
            auth_x + auth_pad,
            title_y + (auth_title_fs * 1.25 - dot_sz) * 0.5,
            dot_sz,
            dot_sz,
            dot_sz * 0.5,
            0.0,
            status_col,
            [0.0; 4],
            0.0,
            0.0,
        );

        let close_sz = 20.0 * s;
        a_ui.texts.push(TextItem {
            spans: Vec::new(),
            text: status_title,
            left: auth_x + auth_pad + dot_sz + 7.0 * s,
            top: title_y,
            width: (auth_w - auth_pad * 2.0 - dot_sz - close_sz - 12.0 * s).max(60.0 * s),
            height: auth_title_fs * 1.35,
            font_size: auth_title_fs,
            color: domain.theme.theme.text_primary,
            bold: true,
            align: TextAlign::Left,
            clip_y: None,
        });

        let close_x = auth_x + auth_w - auth_pad - close_sz;
        let close_y = title_y - 2.0 * s;
        let close_hov = a_ui.hover_factor(ClickAction::AiAuthDismiss, false);
        let close_fg = if domain.drawer.hovered_action == Some(ClickAction::AiAuthDismiss) {
            domain.theme.theme.text_primary
        } else {
            domain.theme.theme.text_secondary
        };
        a_ui.surface(
            close_x,
            close_y,
            close_sz,
            close_sz,
            6.0 * s,
            0.0,
            [0.0, 0.0, 0.0, 0.0],
            domain.theme.theme.hairline_border,
            0.0,
            close_hov,
        );
        let x_sz = (12.5 * s).clamp(11.0 * s, close_sz * 0.68);
        a_ui.lucide_icon(
            "x",
            close_fg,
            close_x + (close_sz - x_sz) * 0.5,
            close_y + (close_sz - x_sz) * 0.5,
            x_sz,
        );
        a_ui.hitbox_px(
            close_x,
            close_y,
            close_sz,
            close_sz,
            ClickAction::AiAuthDismiss,
        );

        let hint_y = title_y + auth_title_fs * 1.3 + 2.0 * s;
        a_ui.texts.push(TextItem {
            spans: Vec::new(),
            text: auth.hint,
            left: auth_x + auth_pad,
            top: hint_y,
            width: (auth_w - auth_pad * 2.0).max(60.0 * s),
            height: auth_hint_fs * 1.35,
            font_size: auth_hint_fs,
            color: domain.theme.theme.text_secondary,
            bold: false,
            align: TextAlign::Left,
            clip_y: None,
        });

        let btn_y = auth_y + auth_h - auth_pad - auth_btn_h;
        let btn_fs = (11.0 * s * ui).clamp(9.8 * s, auth_btn_h * 0.46);
        let btn_gap = 6.0 * s;
        let auth_ic_sz = (13.0 * s * ui).clamp(11.5 * s, auth_btn_h * 0.52);
        let mut bx = auth_x + auth_pad;
        let max_right = auth_x + auth_w - auth_pad;

        let draw_auth_btn = |a_ui: &mut UiFrame<'_>,
                             style: ButtonStyle,
                             x: f32,
                             y: f32,
                             w: f32,
                             h: f32,
                             icon_name: &'static str,
                             label: &str,
                             bold: bool,
                             action: ClickAction| {
            let active = matches!(style, ButtonStyle::Primary);
            let fg = if active {
                if is_light {
                    glyphon::Color::rgb(0xFF, 0xFF, 0xFF)
                } else {
                    glyphon::Color::rgb(0x11, 0x12, 0x15)
                }
            } else {
                domain.theme.theme.text_primary
            };
            a_ui.button_styled(
                style,
                x,
                y,
                w,
                h,
                8.0 * s,
                "",
                btn_fs,
                fg,
                active,
                false,
                bold,
                action,
            );
            let pad_l = 10.0 * s;
            a_ui.lucide_icon(
                icon_name,
                fg,
                x + pad_l,
                y + (h - auth_ic_sz) * 0.5,
                auth_ic_sz,
            );
            let txt_x = x + pad_l + auth_ic_sz + 5.0 * s;
            a_ui.texts.push(TextItem {
                spans: Vec::new(),
                text: label.to_string(),
                left: txt_x,
                top: y + (h - btn_fs * 1.25) * 0.5,
                width: (x + w - txt_x - 6.0 * s).max(20.0 * s),
                height: h,
                font_size: btn_fs,
                color: fg,
                bold,
                align: TextAlign::Left,
                clip_y: None,
            });
        };

        if auth.url.is_some() {
            let lbl = "로그인 열기";
            let bw = (lbl.chars().count() as f32 * btn_fs * 0.90 + auth_ic_sz + 24.0 * s)
                .clamp(92.0 * s, 148.0 * s);
            if bx + bw <= max_right {
                draw_auth_btn(
                    &mut a_ui,
                    ButtonStyle::Secondary,
                    bx,
                    btn_y,
                    bw,
                    auth_btn_h,
                    "globe",
                    lbl,
                    false,
                    ClickAction::AiAuthOpenUrl,
                );
                bx += bw + btn_gap;
            }
        }

        let can_inject = domain.ai.generating && auth.status != AuthPromptStatus::ProcessExited;
        if can_inject {
            let lbl = "클립보드 주입";
            let bw = (lbl.chars().count() as f32 * btn_fs * 0.90 + auth_ic_sz + 26.0 * s)
                .clamp(104.0 * s, 166.0 * s);
            if bx + bw <= max_right {
                draw_auth_btn(
                    &mut a_ui,
                    ButtonStyle::Primary,
                    bx,
                    btn_y,
                    bw,
                    auth_btn_h,
                    "clipboard-paste",
                    lbl,
                    true,
                    ClickAction::AiAuthInjectClipboard,
                );
                bx += bw + btn_gap;
            }
        }

        let term_lbl = "터미널 로그인";
        let term_bw = (term_lbl.chars().count() as f32 * btn_fs * 0.90 + auth_ic_sz + 24.0 * s)
            .clamp(98.0 * s, 158.0 * s)
            .min((max_right - bx).max(70.0 * s));
        if bx + 48.0 * s <= max_right {
            let term_style = if auth.status == AuthPromptStatus::ProcessExited {
                ButtonStyle::Primary
            } else {
                ButtonStyle::Subtle
            };
            draw_auth_btn(
                &mut a_ui,
                term_style,
                bx,
                btn_y,
                term_bw,
                auth_btn_h,
                "terminal",
                term_lbl,
                auth.status == AuthPromptStatus::ProcessExited,
                ClickAction::AiAuthOpenTerminal,
            );
        }

        capsules.extend(a_ui.capsules);
        icons.extend(a_ui.icons);
        texts.extend(a_ui.texts);
        hitboxes.extend(a_ui.hitboxes);
    }

    // 하단 플로팅 [Neon 4.0]  Thinking  • • • 필 (Animated AI Chat Thinking indicator)
    if domain.ai.generating && domain.ai.auth_prompt.is_none() {
        let model_badge = domain.ai.model.display_name();
        let pill_h = 30.0 * s * ui;
        let pill_fs = 11.5 * s * ui;
        let badge_fs = 9.5 * s * ui;
        let badge_w = (model_badge.chars().count() as f32 * badge_fs * 0.62 + 14.0 * s).max(52.0 * s);
        let badge_h = 18.0 * s * ui;
        let pill_w = (badge_w + 124.0 * s * ui).min(input_w);
        let pill_x = input_x + (input_w - pill_w) * 0.5;
        let pill_y = if !has_messages {
            (input_y + input_h + 16.0 * s + qc_total_h + 18.0 * s)
                .min(body_y + body_h - pill_h - 6.0 * s)
        } else {
            input_y - pill_h - 10.0 * s
        };
        let mut p_ui = UiFrame::new(s, &domain.theme.theme, None);
        let mut pill_bg = domain.theme.theme.bg_surface_high;
        pill_bg[3] = pill_bg[3].max(0.92);
        p_ui.surface(
            pill_x,
            pill_y,
            pill_w,
            pill_h,
            pill_h * 0.5,
            1.4 * s,
            pill_bg,
            card_border,
            0.15,
            0.0,
        );
        let bx = pill_x + 8.0 * s;
        let by = pill_y + (pill_h - badge_h) * 0.5;
        p_ui.surface(
            bx,
            by,
            badge_w,
            badge_h,
            badge_h * 0.5,
            0.0,
            domain.theme.theme.bg_elevated,
            [0.0; 4],
            0.0,
            0.0,
        );
        p_ui.texts.push(TextItem {
            spans: Vec::new(),
            text: model_badge.to_string(),
            left: bx,
            top: by + (badge_h - badge_fs * 1.25) * 0.5,
            width: badge_w,
            height: badge_h,
            font_size: badge_fs,
            color: domain.theme.theme.text_primary,
            bold: true,
            align: TextAlign::Center,
            clip_y: None,
        });
        p_ui.texts.push(TextItem {
            spans: Vec::new(),
            text: "Thinking".to_string(),
            left: bx + badge_w + 8.0 * s,
            top: pill_y + (pill_h - pill_fs * 1.25) * 0.5,
            width: 62.0 * s * ui,
            height: pill_h,
            font_size: pill_fs,
            color: domain.theme.theme.text_secondary,
            bold: false,
            align: TextAlign::Left,
            clip_y: None,
        });
        let dot_sz = 4.2 * s;
        let dot_gap = 4.0 * s;
        let dx0 = pill_x + pill_w - 14.0 * s - (dot_sz * 3.0 + dot_gap * 2.0);
        let clk = domain.drawer.anim_clock * 6.5;
        for i in 0..3 {
            let phase = (i as f32) * 0.85;
            let wave = (0.5 + 0.5 * (clk - phase).sin()).powi(2);
            let dy = pill_y + (pill_h - dot_sz) * 0.5 - wave * 3.0 * s;
            p_ui.surface(
                dx0 + (i as f32) * (dot_sz + dot_gap),
                dy,
                dot_sz,
                dot_sz,
                dot_sz * 0.5,
                0.0,
                [accent[0], accent[1], accent[2], 0.35 + 0.65 * wave],
                [0.0; 4],
                0.0,
                0.0,
            );
        }
        capsules.extend(p_ui.capsules);
        texts.extend(p_ui.texts);
    }

    let feed_y = body_y;
    let feed_h = (feed_bottom_y - chat_my - feed_y).max(60.0 * s);
    let out_fs = domain.theme.ui_config.output_font_size * s * ui;
    let line_h = out_fs * 1.25;

    domain.ai.sync_md_cache();

    struct ChatCard {
        msg_idx: Option<usize>,
        is_user: bool,
        is_error: bool,
        is_streaming_card: bool,
        use_last_msg_fade: bool,
        header: String,
        body: String,
        md_blocks: Option<Vec<MdBlock>>,
    }
    let ai_label = domain.ai.model.display_name().to_string();
    let last_msg_idx = domain.ai.messages.len().checked_sub(1);
    let mut cards: Vec<ChatCard> = Vec::new();
    for (idx, m) in domain.ai.messages.iter().enumerate() {
        let md_blocks = if m.is_user {
            None
        } else {
            domain.ai.md_cache.get(idx).and_then(|c| c.clone())
        };
        let use_last_msg_fade = !m.is_user
            && !domain.ai.generating
            && last_msg_idx == Some(idx)
            && !domain.ai.last_msg_marks.is_empty();
        cards.push(ChatCard {
            msg_idx: if m.is_user { None } else { Some(idx) },
            is_user: m.is_user,
            is_error: false,
            is_streaming_card: false,
            use_last_msg_fade,
            header: if m.is_user {
                String::new()
            } else {
                ai_label.clone()
            },
            body: m.content.trim().to_string(),
            md_blocks,
        });
    }
    if domain.ai.generating || !domain.ai.streaming.trim().is_empty() {
        let body = if domain.ai.streaming.trim().is_empty() {
            "응답 생성 중...".to_string()
        } else {
            domain.ai.streaming.trim().to_string()
        };
        let md_blocks = Some(parse_markdown_streaming(&body, true));
        cards.push(ChatCard {
            msg_idx: None,
            is_user: false,
            is_error: false,
            is_streaming_card: true,
            use_last_msg_fade: false,
            header: if domain.ai.generating {
                format!("{ai_label} · 생성 중")
            } else {
                ai_label.clone()
            },
            body,
            md_blocks,
        });
    }
    if !domain.ai.error.trim().is_empty() {
        cards.push(ChatCard {
            msg_idx: None,
            is_user: false,
            is_error: true,
            is_streaming_card: false,
            use_last_msg_fade: false,
            header: "󰀦 Error".to_string(),
            body: domain.ai.error.trim().to_string(),
            md_blocks: None,
        });
    }

    let copy_active_now = domain
        .drawer
        .copied_feedback_until
        .is_some_and(|u| std::time::Instant::now() < u);

    if !cards.is_empty() {
        let feed_inner_x = body_x + out_pad;
        let feed_inner_w = (avail_w - out_pad * 2.0).max(60.0 * s);
        let feed_col_w = feed_inner_w.min(ui_cfg.feed_max_width.clamp(200.0, 4000.0) * s);
        let feed_col_x = feed_inner_x + (feed_inner_w - feed_col_w) * ui_cfg.feed_align.clamp(0.0, 1.0);
        let ai_right_pad = (feed_col_w * 0.05).clamp(16.0 * s, 24.0 * s);
        let user_pad_x = 13.0 * s;
        let user_pad_y = 9.0 * s;
        let err_pad = 12.0 * s;
        let ai_header_h = (out_fs * 1.35).max(20.0 * s);
        let max_user_w = (feed_col_w * ui_cfg.user_bubble_ratio.clamp(0.3, 1.0)).max(120.0 * s).min(feed_col_w);
        let max_user_text_w = (max_user_w - user_pad_x * 2.0).max(40.0 * s);

        let gap_between = |prev_is_user: bool, next_is_user: bool| -> f32 {
            if prev_is_user == next_is_user {
                6.0 * s
            } else if prev_is_user && !next_is_user {
                10.0 * s
            } else {
                18.0 * s
            }
        };

        struct CardLayout {
            x: f32,
            w: f32,
            h: f32,
            body_left: f32,
            body_top_off: f32,
            body_w: f32,
            body_bot_pad: f32,
        }

        let mut layouts: Vec<CardLayout> = Vec::with_capacity(cards.len());
        let mut total_content_h = 0.0_f32;
        for (i, c) in cards.iter().enumerate() {
            let layout = if c.is_user {
                let mut nat_w = 0.0_f32;
                for line in c.body.split('\n') {
                    if line.is_empty() {
                        continue;
                    }
                    let lw = measurer
                        .measure_cursor_offset(line, line.len(), 100_000.0, 100_000.0, out_fs)
                        .0;
                    if lw > nat_w {
                        nat_w = lw;
                    }
                    if nat_w >= max_user_text_w {
                        nat_w = max_user_text_w;
                        break;
                    }
                }
                let text_w = (nat_w + 4.0 * s).clamp(26.0 * s, max_user_text_w);
                let cw = (text_w + user_pad_x * 2.0).clamp(52.0 * s, max_user_w);
                let cx = feed_col_x + feed_col_w - cw;
                let lines = measurer
                    .measure_wrapped_line_count(&c.body, text_w, out_fs)
                    .max(1);
                let body_h_est = (lines as f32) * line_h;
                let ch = user_pad_y * 2.0 + body_h_est;
                CardLayout {
                    x: cx,
                    w: cw,
                    h: ch,
                    body_left: cx + user_pad_x,
                    body_top_off: user_pad_y,
                    body_w: text_w,
                    body_bot_pad: user_pad_y * 0.8,
                }
            } else if c.is_error {
                let text_w = (feed_col_w - err_pad * 2.0).max(40.0 * s);
                let n = estimate_wrapped_lines(&c.body, text_w, out_fs);
                let body_h_est = (n as f32) * line_h;
                let ch = err_pad * 1.5 + ai_header_h + body_h_est + 4.0 * s;
                CardLayout {
                    x: feed_col_x,
                    w: feed_col_w,
                    h: ch,
                    body_left: feed_col_x + err_pad,
                    body_top_off: err_pad * 0.75 + ai_header_h,
                    body_w: text_w,
                    body_bot_pad: err_pad * 0.6,
                }
            } else {
                let ai_col_w = (feed_col_w - ai_right_pad).max(60.0 * s);
                let body_left = feed_col_x + 4.0 * s;
                let text_w = (ai_col_w - 4.0 * s).max(40.0 * s);
                let body_h_est = if let Some(blocks) = &c.md_blocks {
                    measure_markdown_height(
                        &domain.theme.theme,
                        blocks,
                        text_w,
                        out_fs,
                        s,
                        measurer,
                    )
                } else {
                    let n = measurer
                        .measure_wrapped_line_count(&c.body, text_w, out_fs)
                        .max(1);
                    (n as f32) * line_h
                };
                let ch = ai_header_h + 4.0 * s + body_h_est + 2.0 * s;
                CardLayout {
                    x: feed_col_x,
                    w: ai_col_w,
                    h: ch,
                    body_left,
                    body_top_off: ai_header_h + 4.0 * s,
                    body_w: text_w,
                    body_bot_pad: 2.0 * s,
                }
            };
            total_content_h += layout.h;
            if i + 1 < cards.len() {
                total_content_h += gap_between(c.is_user, cards[i + 1].is_user);
            }
            layouts.push(layout);
        }

        let view_h = (feed_h - out_pad * 2.0).max(40.0 * s);
        let max_scroll_px = (total_content_h - view_h).max(0.0);
        let max_scroll_steps = (max_scroll_px / line_h).ceil() as usize;
        let clamped_scroll = domain.ai.scroll.min(max_scroll_steps);
        domain.ai.scroll = clamped_scroll;

        let scroll_px = domain.drawer.anim_ai_scroll_px.min(max_scroll_px);
        let mut cur_y = feed_y + out_pad + (view_h - total_content_h).min(0.0) + scroll_px;
        let clip_top = feed_y + out_pad * 0.5;
        let clip_bottom = feed_y + feed_h - out_pad * 0.5;

        // Whisper-soft Raycast translucent user bubble (zero border box clutter)
        let user_bg = if is_light {
            [0.0, 0.0, 0.0, 0.055]
        } else {
            [1.0, 1.0, 1.0, 0.068]
        };
        let user_border = [0.0, 0.0, 0.0, 0.0];
        let turn_div_col = if is_light {
            [0.0, 0.0, 0.0, 0.06]
        } else {
            [1.0, 1.0, 1.0, 0.06]
        };

        let mut card_ui = UiFrame::new(s, &domain.theme.theme, domain.drawer.hovered_action)
            .with_hover_t(domain.drawer.anim_hover_t);
        let card_roles: Vec<bool> = cards.iter().map(|c| c.is_user).collect();
        for (card_idx, (c, lay)) in cards.into_iter().zip(layouts.into_iter()).enumerate() {
            let card_top = cur_y;
            let card_bottom = cur_y + lay.h;
            let next_gap = if card_idx + 1 < card_roles.len() {
                gap_between(c.is_user, card_roles[card_idx + 1])
            } else {
                0.0
            };
            cur_y += lay.h + next_gap;

            // 대화 턴 전환(AI -> 다음 You) 사이 미세 1px 헤어라인 디바이더
            if card_idx > 0 && c.is_user && !card_roles[card_idx - 1] {
                let div_y_turn = card_top - 9.0 * s;
                if div_y_turn >= clip_top && div_y_turn <= clip_bottom {
                    capsules.push(CapsuleInstance {
                        rect: [feed_col_x, div_y_turn, feed_col_w, 1.0 * s],
                        params: [0.0, 0.0, 0.0, 0.0],
                        bg_color: turn_div_col,
                        border_color: [0.0; 4],
                        accent_color: [0.0; 4],
                    });
                }
            }

            if card_bottom < clip_top || card_top > clip_bottom {
                continue;
            }
            let draw_top = card_top.max(clip_top);
            let draw_bottom = card_bottom.min(clip_bottom);
            let draw_h = draw_bottom - draw_top;
            if draw_h < 6.0 * s {
                continue;
            }

            let cx = lay.x;
            let cw = lay.w;
            if c.is_error {
                let d = domain.theme.theme.danger;
                capsules.push(CapsuleInstance {
                    rect: [cx, draw_top, cw, draw_h],
                    params: [12.0 * s, ui_frame.border_w, 0.35, 0.0],
                    bg_color: [d[0], d[1], d[2], 0.14],
                    border_color: domain.theme.theme.hairline_border,
                    accent_color: d,
                });

                let head_fs = (out_fs * 0.86).max(10.0 * s);
                let head_y = card_top + err_pad * 0.75;
                if head_y + ai_header_h > clip_top && head_y < clip_bottom {
                    texts.push(TextItem {
                        spans: Vec::new(),
                        text: c.header,
                        left: cx + err_pad,
                        top: head_y,
                        width: (cw - err_pad * 2.0).max(40.0 * s),
                        height: ai_header_h,
                        font_size: head_fs,
                        color: domain.theme.theme.text_danger,
                        bold: true,
                        align: TextAlign::Left,
                        clip_y: Some([clip_top, clip_bottom]),
                    });
                }
            } else if c.is_user {
                // 우측 플로팅 Liquid Glass 유리 버블 (헤더 생략)
                capsules.push(CapsuleInstance {
                    rect: [cx, draw_top, cw, draw_h],
                    params: [14.0 * s, 1.0 * s, 0.0, 0.0],
                    bg_color: user_bg,
                    border_color: user_border,
                    accent_color: accent,
                });
            } else {
                // 좌측 보더리스 에디토리얼 AI 응답 (배경 박스 없음 + ✦ 원형 배지 + 모델명 + 우측 복사 버튼)
                let head_fs = (out_fs * 0.84).max(10.0 * s);
                let head_y = card_top;
                if head_y + ai_header_h > clip_top && head_y < clip_bottom {
                    let badge_sz = 18.0 * s;
                    let badge_y = head_y + (ai_header_h - badge_sz) * 0.5;
                    if badge_y >= clip_top && badge_y + badge_sz <= clip_bottom {
                        capsules.push(CapsuleInstance {
                            rect: [cx, badge_y, badge_sz, badge_sz],
                            params: [badge_sz * 0.5, 1.0 * s, 0.0, 0.0],
                            bg_color: [accent[0], accent[1], accent[2], 0.16],
                            border_color: [accent[0], accent[1], accent[2], 0.35],
                            accent_color: accent,
                        });
                        let star_sz = 11.5 * s;
                        icons.push(IconItem::lucide(
                            "sparkles",
                            domain.theme.theme.text_accent,
                            cx + (badge_sz - star_sz) * 0.5,
                            badge_y + (badge_sz - star_sz) * 0.5,
                            star_sz,
                        ));
                    }
                    texts.push(TextItem {
                        spans: Vec::new(),
                        text: c.header,
                        left: cx + badge_sz + 7.0 * s,
                        top: head_y + (ai_header_h - head_fs * 1.25) * 0.5,
                        width: (cw - badge_sz - 44.0 * s).max(40.0 * s),
                        height: ai_header_h,
                        font_size: head_fs,
                        color: domain.theme.theme.text_secondary,
                        bold: true,
                        align: TextAlign::Left,
                        clip_y: Some([clip_top, clip_bottom]),
                    });
                }

                if let Some(m_idx) = c.msg_idx {
                    let is_copied =
                        copy_active_now && domain.drawer.copied_msg_idx == Some(m_idx);
                    let cp_sz = (ai_header_h + 2.0 * s).clamp(20.0 * s, 26.0 * s);
                    let cp_x = cx + cw - cp_sz;
                    let cp_y = card_top + (ai_header_h - cp_sz) * 0.5;
                    if cp_y >= clip_top && cp_y + cp_sz <= clip_bottom {
                        let cp_t = if is_copied {
                            domain.drawer.anim_copy_t.max(0.01)
                        } else {
                            0.0
                        };
                        card_ui.animated_copy_button(
                            cp_x,
                            cp_y,
                            cp_sz,
                            cp_t,
                            ClickAction::CopyAiMessage(m_idx),
                        );
                    }
                }
            }

            let body_top = card_top + lay.body_top_off;
            let body_full_h = (card_bottom - body_top - lay.body_bot_pad).max(12.0 * s);
            if body_top + body_full_h > clip_top && body_top < clip_bottom {
                let body_left = lay.body_left;
                let body_w = lay.body_w;
                if let Some(blocks) = &c.md_blocks {
                    let fade_marks = if c.is_streaming_card {
                        Some(domain.ai.stream_marks.as_slice())
                    } else if c.use_last_msg_fade {
                        Some(domain.ai.last_msg_marks.as_slice())
                    } else {
                        None
                    };
                    let copied_cb = if copy_active_now {
                        domain.drawer.copied_code_block
                    } else {
                        None
                    };
                    render_markdown_blocks(
                        &domain.theme.theme,
                        blocks,
                        body_left,
                        body_top,
                        body_w,
                        out_fs,
                        s,
                        clip_top,
                        clip_bottom,
                        card_idx,
                        c.msg_idx,
                        copied_cb,
                        domain.drawer.anim_copy_t,
                        domain.drawer.hovered_action,
                        domain.drawer.anim_hover_t,
                        domain.drawer.output_sel,
                        fade_marks,
                        measurer,
                        &mut *capsules,
                        &mut *icons,
                        &mut *texts,
                        &mut *hitboxes,
                        &mut domain.drawer.output_text_boxes,
                    );
                } else {
                    let plain_box_id = (card_idx + 1) * 10_000;
                    domain.drawer.output_text_boxes.push(OutputTextBox {
                        card_idx: plain_box_id,
                        text: c.body.clone(),
                        left: body_left,
                        top: body_top,
                        width: body_w,
                        bottom: card_bottom - lay.body_bot_pad,
                        font_size: out_fs,
                        clip_top,
                        clip_bottom,
                    });
                    if let Some((sel_s, sel_e)) = domain
                        .drawer
                        .output_sel
                        .and_then(|sel| sel.range_for_box(plain_box_id, c.body.len()))
                    {
                        let rects = measurer.measure_selection_range_rects(
                            &c.body, body_w, 100_000.0, out_fs, sel_s, sel_e,
                        );
                        let sel_col = [
                            domain.theme.theme.accent[0],
                            domain.theme.theme.accent[1],
                            domain.theme.theme.accent[2],
                            0.32,
                        ];
                        for [rx, ry, rw, rh] in rects {
                            let top = (body_top + ry).max(clip_top);
                            let bot = (body_top + ry + rh).min(clip_bottom);
                            if bot > top {
                                capsules.push(CapsuleInstance {
                                    rect: [body_left + rx - 2.0 * s, top, rw + 4.0 * s, bot - top],
                                    params: [3.0 * s, 0.0, 0.0, 0.0],
                                    bg_color: sel_col,
                                    border_color: [0.0; 4],
                                    accent_color: [0.0; 4],
                                });
                            }
                        }
                    }
                    texts.push(TextItem {
                        spans: Vec::new(),
                        text: c.body,
                        left: body_left,
                        top: body_top,
                        width: body_w,
                        height: body_full_h,
                        font_size: out_fs,
                        color: domain.theme.theme.text_primary,
                        bold: false,
                        align: TextAlign::Left,
                        clip_y: Some([clip_top, clip_bottom]),
                    });
                }
            }
        }

        let total_steps = ((total_content_h / line_h).ceil() as usize).max(1);
        let vis_steps = ((view_h / line_h).floor() as usize).max(1);
        let top_offset = max_scroll_steps.saturating_sub(clamped_scroll);
        card_ui.scroll_indicator(
            body_x + avail_w,
            feed_y,
            feed_h,
            total_steps,
            vis_steps,
            top_offset,
        );
        capsules.extend(card_ui.capsules);
        icons.extend(card_ui.icons);
        texts.extend(card_ui.texts);
        hitboxes.extend(card_ui.hitboxes);
    }

    // 슬래시 커맨드 팔레트 팝오버 (PopoverList 상속 + 오버레이 패스)
    let cmd_t = domain.drawer.anim_cmd_palette_t.clamp(0.0, 1.0);
    let filtered_cmds = domain.ai.filtered_slash_commands();
    if (cmd_open || cmd_t > 0.01) && !filtered_cmds.is_empty() {
        let sel_row = domain.ai.cmd_palette_selected.min(filtered_cmds.len() - 1);
        let popover = CommandPalettePopover {
            anchor: PopoverAnchor::new(input_x, input_y, input_w, input_h),
            filtered: &filtered_cmds,
            selected_row: sel_row,
            open_t: if cmd_open { cmd_t.max(0.02) } else { cmd_t },
            open: cmd_open,
        };
        let mut pop_ctx = PopoverRenderCtx {
            theme: &domain.theme.theme,
            scale: s,
            ui,
            bounds_w: ctx.panel_w,
            bounds_h: ctx.panel_h,
            hovered_action: domain.drawer.hovered_action,
            anim_hover_t: domain.drawer.anim_hover_t,
            overlay_capsules: ctx.overlay_capsules,
            overlay_icons: ctx.overlay_icons,
            overlay_texts: ctx.overlay_texts,
            hitboxes,
        };
        popover.render(&mut pop_ctx);
    }

    // LLM 모델 선택 드롭다운 (PopoverList 상속 + Auto 배치 + 오버레이 패스)
    if domain.ai.model_menu_open {
        let popover = ModelPopover {
            anchor: PopoverAnchor::new(model_btn_x, btn_y, model_w, btn_h),
            selected: domain.ai.model,
        };
        let mut pop_ctx = PopoverRenderCtx {
            theme: &domain.theme.theme,
            scale: s,
            ui,
            bounds_w: ctx.panel_w,
            bounds_h: ctx.panel_h,
            hovered_action: domain.drawer.hovered_action,
            anim_hover_t: domain.drawer.anim_hover_t,
            overlay_capsules: ctx.overlay_capsules,
            overlay_icons: ctx.overlay_icons,
            overlay_texts: ctx.overlay_texts,
            hitboxes,
        };
        popover.render(&mut pop_ctx);
    }

    // 추론 깊이(Effort) 선택 드롭다운 (PopoverList 상속 + Auto 배치 + 오버레이 패스)
    if domain.ai.effort_menu_open {
        let popover = EffortPopover {
            anchor: PopoverAnchor::new(effort_btn_x, btn_y, effort_w, btn_h),
            selected: domain.ai.effort,
            supports_xhigh: domain.ai.model.supports_xhigh(),
        };
        let mut pop_ctx = PopoverRenderCtx {
            theme: &domain.theme.theme,
            scale: s,
            ui,
            bounds_w: ctx.panel_w,
            bounds_h: ctx.panel_h,
            hovered_action: domain.drawer.hovered_action,
            anim_hover_t: domain.drawer.anim_hover_t,
            overlay_capsules: ctx.overlay_capsules,
            overlay_icons: ctx.overlay_icons,
            overlay_texts: ctx.overlay_texts,
            hitboxes,
        };
        popover.render(&mut pop_ctx);
    }
}
