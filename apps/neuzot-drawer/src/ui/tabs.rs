use crate::renderer::{CapsuleInstance, IconItem, TextAlign, TextItem, TextSpan};
use crate::state::{DomainState, TabId};
use crate::ui::{self, ButtonStyle, ClickAction, HitBox, TextMeasurer, UiFrame};

pub(crate) struct TabDrawCtx<'a> {
    pub metrics: neuzot_ui::shell::ShellMetrics,
    pub s: f32,
    pub ui: f32,
    pub panel_w: f32,
    pub panel_h: f32,
    pub avail_w: f32,
    pub body_x: f32,
    pub body_y: f32,
    pub body_h: f32,
    pub glass_card_bg: [f32; 4],
    pub focused: bool,
    pub cursor_vis: bool,
    pub cursor_bar_col: [f32; 4],
    pub sel_bg_col: [f32; 4],
    pub ime_preedit: &'a str,
    pub capsules: &'a mut Vec<CapsuleInstance>,
    pub icons: &'a mut Vec<IconItem>,
    pub texts: &'a mut Vec<TextItem>,
    pub overlay_capsules: &'a mut Vec<CapsuleInstance>,
    pub overlay_icons: &'a mut Vec<IconItem>,
    pub overlay_texts: &'a mut Vec<TextItem>,
    pub hitboxes: &'a mut Vec<HitBox>,
    pub areas_px: &'a mut super::layout::Areas,
    pub measurer: &'a mut dyn TextMeasurer,
    pub desired_ime_rect: &'a mut Option<[f32; 4]>,
}

pub(crate) fn draw_tab_body(domain: &mut DomainState, mut ctx: TabDrawCtx<'_>) {
    if matches!(domain.drawer.active_tab, TabId::Ai | TabId::Translate) && domain.ai.panel.is_some()
    {
        ui::request::draw(domain, &mut ctx);
        return;
    }
    match domain.drawer.active_tab {
        TabId::Ai => ui::ai_tab::draw_ai_tab(domain, &mut ctx),
        TabId::Translate => ui::translate_tab::draw_translate_tab(domain, &mut ctx),
        TabId::Memo => ui::memo_tab::draw(domain, &mut ctx),
        TabId::Files if domain.apps_active() => ui::apps_tab::draw_apps_tab(domain, &mut ctx),
        TabId::Files => ui::files_tab::draw_files_tab(domain, &mut ctx),
        TabId::Term => draw_term_tab_body(domain, &mut ctx),
        TabId::System => ui::system_tab::draw_system_tab(domain, &mut ctx),
    }
}

/// Keep all five shell slots selectable, including while searching. Reserve the
/// second row for shell state and commands, independent of the selected session.
fn session_widths(avail_w: f32, s: f32, ui: f32, count: usize) -> (f32, f32, f32) {
    let gap = 4.0 * s;
    let plus = if count < 5 { 28.0 * s * ui } else { 0.0 };
    let slot = ((avail_w - plus) / count.max(1) as f32 - gap).clamp(0.0, 108.0 * s * ui);
    let close = if count > 1 {
        (20.0 * s * ui).min(slot * 0.45)
    } else {
        0.0
    };
    (slot - close, close, plus)
}

fn draw_term_tab_body(domain: &mut DomainState, ctx: &mut TabDrawCtx<'_>) {
    let lang = domain.theme.ui_config.language;
    let s = ctx.s;
    let ui = ctx.ui;
    let avail_w = ctx.avail_w;
    let body_x = ctx.body_x;
    let body_y = ctx.body_y;
    let body_h = ctx.body_h;
    let focused = ctx.focused;
    let cursor_vis = ctx.cursor_vis;
    let ime_preedit = ctx.ime_preedit;
    let capsules = &mut *ctx.capsules;
    let texts = &mut *ctx.texts;
    let hitboxes = &mut *ctx.hitboxes;
    let desired_ime_rect_ref = &mut *ctx.desired_ime_rect;

    let mut ui_frame = UiFrame::new(s, &domain.theme.theme, domain.drawer.hovered_action)
        .with_hover_t(domain.drawer.anim_hover_t);

    {
        let top_hairline =
            neuzot_ui::GlassPalette::for_mode(domain.theme.theme.is_light > 0.5).divider;
        let ind_col = domain.theme.theme.accent;
        let sess_bar_y = body_y;
        let sess_bar_h = ctx.metrics.button;
        let actions_y = sess_bar_y + sess_bar_h + ctx.metrics.gap;
        let top_div_y = actions_y + sess_bar_h + 3.0 * s;
        let restart_w = 56.0 * s * ui;
        let find_w = 42.0 * s * ui;
        let sessions = &domain.kbd.term_snapshot.sessions;
        let active_sess = domain.kbd.term_snapshot.active_session;
        let (pill_w, close_w, plus_w) = session_widths(avail_w, s, ui, sessions.len());
        let total_w = pill_w + close_w;
        let mut sx = body_x;
        for (idx, (title, alive)) in sessions.iter().enumerate() {
            let is_act = idx == active_sess;
            let label = if pill_w < 48.0 * s * ui
                || title.chars().count() as f32 * 11.0 * s * ui > pill_w
            {
                format!("{}{}", idx + 1, if *alive { "" } else { "×" })
            } else if *alive {
                title.clone()
            } else {
                format!("{title}·")
            };
            ui_frame.button_styled(
                ButtonStyle::Ghost,
                [sx, sess_bar_y, pill_w, sess_bar_h, 6.0 * s],
                &label,
                (
                    11.0 * s * ui,
                    if is_act {
                        domain.theme.theme.text_accent
                    } else {
                        domain.theme.theme.text_secondary
                    },
                ),
                crate::ui::ButtonFlags {
                    active: is_act,
                    force_hover: false,
                    bold: is_act,
                },
                ClickAction::TermSelectSession(idx),
            );
            if is_act {
                let ind_inset = (8.0 * s).min(total_w * 0.2);
                let ind_h = ctx.metrics.focus_line;
                ui_frame.surface(
                    sx + ind_inset,
                    sess_bar_y + sess_bar_h + s,
                    (total_w - ind_inset * 2.0).max(14.0 * s),
                    ind_h,
                    ind_h * 0.5,
                    0.0,
                    ind_col,
                    ind_col,
                    0.0,
                    0.0,
                );
            }
            if sessions.len() > 1 {
                ui_frame.texts.push(TextItem {
                    spans: Vec::new(),
                    text: "×".to_string(),
                    left: sx + pill_w,
                    top: sess_bar_y + (sess_bar_h - 11.0 * s * ui * 1.25) * 0.5,
                    width: close_w,
                    height: sess_bar_h,
                    font_size: 11.0 * s * ui,
                    color: domain.theme.theme.text_secondary,
                    bold: false,
                    align: TextAlign::Center,
                    clip_y: None,
                });
                ui_frame.hitbox_px(
                    sx + pill_w,
                    sess_bar_y,
                    close_w,
                    sess_bar_h,
                    ClickAction::TermCloseSession(idx),
                );
            }
            sx += total_w + 4.0 * s;
        }
        // '+' new session button (up to 5 sessions)
        if plus_w > 0.0 {
            ui_frame.button_styled(
                ButtonStyle::Ghost,
                [sx, sess_bar_y, plus_w, sess_bar_h, 6.0 * s],
                "+",
                (12.0 * s * ui, domain.theme.theme.text_secondary),
                crate::ui::ButtonFlags {
                    active: false,
                    force_hover: false,
                    bold: false,
                },
                ClickAction::TermNewSession,
            );
        }

        let restart_x = body_x + avail_w - restart_w;
        let find_x = restart_x - find_w - 4.0 * s;
        let terminal_focus = focused && !domain.kbd.term_search_open;
        if let Some((title, alive)) = sessions.get(active_sess) {
            let status = if !alive {
                lang.pick("종료", "Exited")
            } else if !focused {
                lang.pick("입력 대기", "Ready")
            } else if domain.kbd.term_search_open {
                lang.pick("검색 중", "Finding")
            } else {
                lang.pick("입력 중", "Typing")
            };
            let mut status_w = (find_x - body_x - 8.0 * s).max(0.0);
            let status_fs = ctx.metrics.caption;
            let scrollback = domain.kbd.term_snapshot.scrollback;
            let suffix = if scrollback > 0 {
                // Keep the command stable as the offset grows to the 2,000-line limit.
                let full_w = 62.0 * s * ui.max(1.0);
                let (jump_w, jump_label) = if status_w >= full_w + 4.0 * s + 5.0 * status_fs {
                    (full_w, lang.pick("↓ 최신", "↓ Latest"))
                } else {
                    (28.0 * s, "↓")
                };
                status_w = (status_w - jump_w - 4.0 * s).max(0.0);
                ui_frame.button_styled(
                    ButtonStyle::Secondary,
                    [find_x - 4.0 * s - jump_w, actions_y, jump_w, sess_bar_h, 6.0 * s],
                    jump_label,
                    (11.0 * s * ui.max(1.0), domain.theme.theme.text_accent),
                    crate::ui::ButtonFlags {
                        active: false,
                        force_hover: false,
                        bold: true,
                    },
                    ClickAction::TermJumpToLatest,
                );
                format!(" ↑{scrollback}")
            } else {
                String::new()
            };
            let mut label = format!("{title} · {status}{suffix}");
            if label.chars().count() as f32 * status_fs > status_w {
                label = format!("#{} · {status}{suffix}", active_sess + 1);
                if scrollback > 0 && label.chars().count() as f32 * status_fs > status_w {
                    label = format!("↑{scrollback}");
                }
            }
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: label,
                left: body_x + 4.0 * s,
                top: actions_y + (sess_bar_h - status_fs * 1.25) * 0.5,
                width: status_w,
                height: sess_bar_h,
                font_size: status_fs,
                color: if terminal_focus && *alive {
                    domain.theme.theme.text_primary
                } else {
                    domain.theme.theme.text_secondary
                },
                bold: terminal_focus,
                align: TextAlign::Left,
                clip_y: None,
            });
        }
        ui_frame.button_styled(
            ButtonStyle::Ghost,
            [find_x, actions_y, find_w, sess_bar_h, 6.0 * s],
            lang.pick("검색", "Find"),
            (
                11.0 * s * ui,
                if domain.kbd.term_search_open {
                    domain.theme.theme.text_accent
                } else {
                    domain.theme.theme.text_secondary
                },
            ),
            crate::ui::ButtonFlags {
                active: domain.kbd.term_search_open,
                force_hover: false,
                bold: domain.kbd.term_search_open,
            },
            ClickAction::TermToggleSearch,
        );
        ui_frame.button_styled(
            ButtonStyle::Ghost,
            [restart_x, actions_y, restart_w, sess_bar_h, 6.0 * s],
            lang.pick("재시작", "Restart"),
            (11.0 * s * ui, domain.theme.theme.text_secondary),
            crate::ui::ButtonFlags {
                active: false,
                force_hover: false,
                bold: false,
            },
            ClickAction::TermRestart,
        );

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

        let search_bar_h = if domain.kbd.term_search_open {
            26.0 * s * ui
        } else {
            0.0
        };
        if domain.kbd.term_search_open {
            let sby = actions_y + sess_bar_h + 5.0 * s;
            ctx.areas_px.push((ui::layout::Area::TerminalSearch, [body_x, sby, avail_w, search_bar_h]));
            ui_frame.surface(
                body_x,
                sby,
                avail_w,
                search_bar_h,
                6.0 * s,
                1.0 * s,
                domain.theme.theme.bg_elevated,
                if focused { ind_col } else { top_hairline },
                0.0,
                0.0,
            );
            let match_info = if domain.kbd.term_search_query.is_empty() {
                String::new()
            } else if domain.kbd.term_search_matches.is_empty() {
                "0/0".to_string()
            } else {
                format!(
                    "{}/{}",
                    domain.kbd.term_search_idx + 1,
                    domain.kbd.term_search_matches.len()
                )
            };
            let q_display = if domain.kbd.term_search_query.is_empty() {
                if focused && cursor_vis {
                    lang.pick("|  터미널 검색", "|  Find in terminal").to_string()
                } else {
                    lang.pick("   터미널 검색", "   Find in terminal").to_string()
                }
            } else if focused && cursor_vis {
                format!("{}|", domain.kbd.term_search_query)
            } else {
                domain.kbd.term_search_query.clone()
            };
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: q_display,
                left: body_x + 10.0 * s,
                top: sby + (search_bar_h - 11.5 * s * ui * 1.25) * 0.5,
                width: (avail_w - 130.0 * s).max(60.0 * s),
                height: search_bar_h,
                font_size: 11.5 * s * ui,
                color: if domain.kbd.term_search_query.is_empty() {
                    domain.theme.theme.text_secondary
                } else {
                    domain.theme.theme.text_primary
                },
                bold: false,
                align: TextAlign::Left,
                clip_y: None,
            });
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: match_info,
                left: body_x + avail_w - 122.0 * s,
                top: sby + (search_bar_h - 10.5 * s * ui * 1.25) * 0.5,
                width: 96.0 * s,
                height: search_bar_h,
                font_size: 10.5 * s * ui,
                color: domain.theme.theme.text_accent,
                bold: false,
                align: TextAlign::Center,
                clip_y: None,
            });
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: "×".to_string(),
                left: body_x + avail_w - 22.0 * s,
                top: sby + (search_bar_h - 12.0 * s * ui * 1.25) * 0.5,
                width: 20.0 * s,
                height: search_bar_h,
                font_size: 12.0 * s * ui,
                color: domain.theme.theme.text_secondary,
                bold: false,
                align: TextAlign::Center,
                clip_y: None,
            });
            ui_frame.hitbox_px(
                body_x + avail_w - 24.0 * s,
                sby,
                24.0 * s,
                search_bar_h,
                ClickAction::TermToggleSearch,
            );
        }

        let term_y = top_div_y
            + 8.0 * s
            + if search_bar_h > 0.0 {
                search_bar_h + 5.0 * s
            } else {
                0.0
            };
        let term_h = (body_y + body_h - term_y).max(80.0 * s);
        // 5-layer exponential "Perfect Dark Shadow" + 1px subtle rim highlight
        ui_frame.perfect_dark_shadow(body_x, term_y, avail_w, term_h, ui_frame.radius_lg, 0.35);
        let term_bg = crate::theme::srgb_hex_to_linear(0x0B, 0x0B, 0x0C, 0.95);
        let term_border = crate::theme::srgb_hex_to_linear(0xA5, 0xA5, 0xA5, 0.12);
        ui_frame.surface(
            body_x,
            term_y,
            avail_w,
            term_h,
            ui_frame.radius_lg,
            1.0 * s,
            term_bg,
            if terminal_focus { ind_col } else { term_border },
            0.0,
            0.0,
        );

        ctx.areas_px.push((ui::layout::Area::Terminal, [body_x, term_y, avail_w, term_h]));
        let pad_x = 12.0 * s;
        let pad_y = 10.0 * s;
        let inner_x = body_x + pad_x;
        let inner_y = term_y + pad_y;
        let inner_w = (avail_w - pad_x * 2.0).max(80.0 * s);
        let inner_h = (term_h - pad_y * 2.0).max(40.0 * s);

        let term_fs = (12.5 * s * ui).clamp(10.0 * s, 22.0 * s);
        let line_h = (term_fs * 1.32).round();
        // Estimate monospace cell width (IBM Plex Mono / fallback ~0.60 * font_size)
        let cell_w = (term_fs * 0.605).max(5.0 * s);
        let calc_cols = ((inner_w / cell_w).floor() as u16).clamp(24, 240);
        let calc_rows = ((inner_h / line_h).floor() as u16).clamp(6, 120);
        domain.kbd.desired_term_grid = (calc_cols, calc_rows);
        domain.kbd.term_viewport = crate::state::kbd_state::TermViewport {
            inner_x,
            inner_y,
            inner_w,
            inner_h,
            cell_w,
            line_h,
            cols: calc_cols,
            rows: calc_rows,
        };

        let clip = Some([inner_y, inner_y + inner_h]);
        let snap = &domain.kbd.term_snapshot;
        let term_sel = domain.kbd.normalized_term_sel();
        let search_matches = &domain.kbd.term_search_matches;
        let search_active_idx = domain.kbd.term_search_idx;

        for (r_idx, row) in snap.lines.iter().enumerate() {
            let ry = inner_y + (r_idx as f32) * line_h;
            if ry + line_h > inner_y + inner_h + 2.0 * s {
                break;
            }
            // Draw search match highlights for this row
            let r_u16 = r_idx as u16;
            for (m_idx, &(mr, mc, mw)) in search_matches.iter().enumerate() {
                if mr == r_u16 {
                    let mx = inner_x + (mc as f32) * cell_w;
                    let m_px = (mw as f32) * cell_w;
                    let is_cur = m_idx == search_active_idx;
                    ui_frame.surface(
                        mx,
                        ry,
                        m_px.min(inner_w - (mx - inner_x)).max(cell_w),
                        line_h,
                        2.0 * s,
                        if is_cur { 1.0 * s } else { 0.0 },
                        if is_cur {
                            [0.78, 0.36, 0.04, 0.78]
                        } else {
                            [0.92, 0.80, 0.22, 0.32]
                        },
                        if is_cur {
                            [1.0, 0.84, 0.32, 0.95]
                        } else {
                            [0.0; 4]
                        },
                        0.0,
                        0.0,
                    );
                }
            }
            if row.runs.is_empty() {
                continue;
            }
            // Draw background cells first
            for run in &row.runs {
                if let Some([r, g, b]) = run.bg {
                    let bx = inner_x + (run.start_col as f32) * cell_w;
                    let bw = (run.width_cols as f32) * cell_w;
                    ui_frame.surface(
                        bx,
                        ry,
                        bw,
                        line_h,
                        0.0,
                        0.0,
                        [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 0.92],
                        [0.0; 4],
                        0.0,
                        0.0,
                    );
                }
            }
            // Draw selection highlight behind text for this row
            if let Some((c0, c1)) = term_sel.and_then(|range| row.selected_columns(r_u16, range)) {
                let sx = inner_x + (c0 as f32) * cell_w;
                let sw = ((c1 - c0 + 1) as f32) * cell_w;
                ui_frame.surface(
                    sx,
                    ry,
                    sw.min(inner_w - (sx - inner_x)).max(cell_w),
                    line_h,
                    2.0 * s,
                    0.0,
                    [0.224, 0.239, 0.208, 0.78],
                    [0.0; 4],
                    0.0,
                    0.0,
                );
            }
            // Render text runs: anchor wide-char rows per-run at exact `col * cell_w`
            // so CJK/Hangul glyphs never drift away from cursor, IME preedit, or highlights.
            let has_wide = row.runs.iter().any(|r| r.is_wide);
            if has_wide {
                for run in &row.runs {
                    let [r, g, b] = run.fg;
                    let rx = inner_x + (run.start_col as f32) * cell_w;
                    let rw = (run.width_cols as f32) * cell_w;
                    ui_frame.texts.push(TextItem {
                        spans: vec![TextSpan {
                            text: run.text.clone(),
                            bold: run.bold,
                            italic: false,
                            mono: true,
                            color: Some(glyphon::Color::rgb(r, g, b)),
                        }],
                        text: String::new(),
                        left: rx,
                        top: ry,
                        width: if run.is_wide { rw } else { rw + cell_w },
                        height: line_h,
                        font_size: term_fs,
                        color: glyphon::Color::rgb(r, g, b),
                        bold: run.bold,
                        align: if run.is_wide {
                            TextAlign::Center
                        } else {
                            TextAlign::Left
                        },
                        clip_y: clip,
                    });
                }
            } else {
                // Fast path for pure 1-cell rows
                let mut spans = Vec::with_capacity(row.runs.len() * 2);
                let mut cursor_col: u16 = 0;
                for run in &row.runs {
                    if run.start_col > cursor_col {
                        let gap = (run.start_col - cursor_col) as usize;
                        spans.push(TextSpan {
                            text: " ".repeat(gap),
                            bold: false,
                            italic: false,
                            mono: true,
                            color: None,
                        });
                    }
                    let [r, g, b] = run.fg;
                    spans.push(TextSpan {
                        text: run.text.clone(),
                        bold: run.bold,
                        italic: false,
                        mono: true,
                        color: Some(glyphon::Color::rgb(r, g, b)),
                    });
                    cursor_col = run.start_col + run.width_cols;
                }
                ui_frame.texts.push(TextItem {
                    spans,
                    text: String::new(),
                    left: inner_x,
                    top: ry,
                    width: inner_w + cell_w,
                    height: line_h,
                    font_size: term_fs,
                    color: glyphon::Color::rgb(238, 237, 240),
                    bold: false,
                    align: TextAlign::Left,
                    clip_y: clip,
                });
            }
        }

        // PowerShell block cursor & IME preedit overlay
        let cur_x = inner_x + (snap.cursor_col as f32) * cell_w;
        let cur_y = inner_y + (snap.cursor_row as f32) * line_h;
        *desired_ime_rect_ref = terminal_focus.then_some([cur_x, cur_y, cell_w, line_h]);
        if snap.cursor_visible && cur_y + line_h <= inner_y + inner_h + 2.0 * s {
            if terminal_focus && !ime_preedit.is_empty() {
                let pre_cols: f32 = ime_preedit
                    .chars()
                    .map(|c| if c.is_ascii() { 1.0 } else { 2.0 })
                    .sum();
                let pre_w = (pre_cols * cell_w).max(cell_w * 2.0);
                ui_frame.surface(
                    cur_x,
                    cur_y,
                    pre_w,
                    line_h,
                    2.0 * s,
                    1.0 * s,
                    [0.224, 0.239, 0.208, 0.96],
                    [0.639, 0.702, 0.627, 0.90],
                    0.0,
                    0.0,
                );
                ui_frame.texts.push(TextItem {
                    spans: vec![TextSpan {
                        text: ime_preedit.to_string(),
                        bold: false,
                        italic: false,
                        mono: true,
                        color: Some(glyphon::Color::rgb(255, 255, 255)),
                    }],
                    text: String::new(),
                    left: cur_x,
                    top: cur_y,
                    width: pre_w + cell_w,
                    height: line_h,
                    font_size: term_fs,
                    color: glyphon::Color::rgb(255, 255, 255),
                    bold: false,
                    align: TextAlign::Left,
                    clip_y: clip,
                });
            } else if terminal_focus && cursor_vis {
                // Solid translucent cursor synced with kitty #eef0f2
                ui_frame.surface(
                    cur_x,
                    cur_y + 1.0 * s,
                    cell_w.max(6.0 * s),
                    (line_h - 2.0 * s).max(8.0 * s),
                    1.5 * s,
                    0.0,
                    [0.933, 0.941, 0.949, 0.80],
                    [0.0; 4],
                    0.0,
                    0.0,
                );
            } else if !terminal_focus {
                // Unfocused hollow outline block cursor
                ui_frame.surface(
                    cur_x,
                    cur_y + 1.0 * s,
                    cell_w.max(6.0 * s),
                    (line_h - 2.0 * s).max(8.0 * s),
                    1.5 * s,
                    1.0 * s,
                    [0.0; 4],
                    [0.639, 0.702, 0.627, 0.55],
                    0.0,
                    0.0,
                );
            }
        }

        if !snap.alive && !snap.lines.is_empty() {
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: lang.pick("셸이 종료되었습니다. 재시작을 누르세요.", "Shell exited. Select Restart.").to_string(),
                left: inner_x,
                top: term_y + term_h - 22.0 * s,
                width: inner_w,
                height: 18.0 * s,
                font_size: 11.0 * s * ui,
                color: domain.theme.theme.text_secondary,
                bold: false,
                align: TextAlign::Left,
                clip_y: None,
            });
        }

        capsules.append(&mut ui_frame.capsules);
        texts.append(&mut ui_frame.texts);
        hitboxes.append(&mut ui_frame.hitboxes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_terminal_session_fits_next_to_its_close_target() {
        for width in [276.0, 316.0, 436.0] {
            for ui in [0.8, 1.0, 1.15] {
                for count in 1..=5 {
                    let (label, close, plus) = session_widths(width, 1.0, ui, count);
                    assert!(label >= 24.0);
                    assert_eq!(close > 0.0, count > 1);
                    assert_eq!(plus > 0.0, count < 5);
                    assert!((label + close + 4.0) * count as f32 + plus <= width + 0.1);
                }
            }
        }
    }
}
