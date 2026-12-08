use crate::renderer::{CapsuleInstance, IconItem, TextAlign, TextItem, TextSpan};
use crate::state::kbd_state::TermSubMode;
use crate::state::{DomainState, TabId};
use crate::ui::{self, ClickAction, HitBox, TextMeasurer, UiFrame};

pub(crate) struct TabDrawCtx<'a> {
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
    pub measurer: &'a mut dyn TextMeasurer,
    pub desired_ime_rect: &'a mut Option<[f32; 4]>,
}

pub(crate) fn draw_tab_body(domain: &mut DomainState, mut ctx: TabDrawCtx<'_>) {
    match domain.drawer.active_tab {
        TabId::Ai => ui::ai_tab::draw_ai_tab(domain, &mut ctx),
        TabId::Translate => ui::translate_tab::draw_translate_tab(domain, &mut ctx),
        TabId::Apps => ui::apps_tab::draw_apps_tab(domain, &mut ctx),
        TabId::Term => draw_term_tab_body(domain, &mut ctx),
    }
}

fn draw_term_tab_body(domain: &mut DomainState, ctx: &mut TabDrawCtx<'_>) {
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
    let ime_preedit = ctx.ime_preedit;
    let capsules = &mut *ctx.capsules;
    let texts = &mut *ctx.texts;
    let hitboxes = &mut *ctx.hitboxes;
    let measurer = &mut *ctx.measurer;
    let desired_ime_rect_ref = &mut *ctx.desired_ime_rect;

    let mut ui_frame = UiFrame::new(s, &domain.theme.theme, domain.drawer.hovered_action)
        .with_hover_t(domain.drawer.anim_hover_t);

    // ── Term 탭 상단 서브모드 바: [ CLI ] [ Keymap ] ... [ Restart ] [ Kitty ] ──
    let bar_h = 30.0 * s * ui;
    let is_cli = domain.kbd.term_mode == TermSubMode::Cli;
    let tab_btn_w = 74.0 * s * ui;
    ui_frame.pill_button(
        body_x,
        body_y,
        tab_btn_w,
        bar_h,
        "CLI",
        12.0 * s * ui,
        if is_cli {
            domain.theme.theme.text_primary
        } else {
            domain.theme.theme.text_secondary
        },
        is_cli,
        is_cli,
        false,
        ClickAction::SetTermSubMode(true),
    );
    ui_frame.pill_button(
        body_x + tab_btn_w + 6.0 * s,
        body_y,
        tab_btn_w + 8.0 * s,
        bar_h,
        "Keymap",
        12.0 * s * ui,
        if !is_cli {
            domain.theme.theme.text_primary
        } else {
            domain.theme.theme.text_secondary
        },
        !is_cli,
        !is_cli,
        false,
        ClickAction::SetTermSubMode(false),
    );

    if is_cli {
        let kitty_w = 56.0 * s * ui;
        let restart_w = 66.0 * s * ui;
        let kitty_x = body_x + avail_w - kitty_w;
        let restart_x = kitty_x - restart_w - 6.0 * s;
        ui_frame.pill_button(
            restart_x,
            body_y,
            restart_w,
            bar_h,
            "Restart",
            11.0 * s * ui,
            domain.theme.theme.text_secondary,
            false,
            false,
            false,
            ClickAction::TermRestart,
        );
        ui_frame.pill_button(
            kitty_x,
            body_y,
            kitty_w,
            bar_h,
            "Kitty",
            11.0 * s * ui,
            domain.theme.theme.text_secondary,
            false,
            false,
            false,
            ClickAction::LaunchKitty,
        );
        if domain.kbd.term_snapshot.scrollback > 0 {
            let sb_text = format!("↑{}", domain.kbd.term_snapshot.scrollback);
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: sb_text,
                left: restart_x - 56.0 * s,
                top: body_y + (bar_h - 11.0 * s * ui * 1.25) * 0.5,
                width: 50.0 * s,
                height: bar_h,
                font_size: 11.0 * s * ui,
                color: domain.theme.theme.text_primary,
                bold: true,
                align: TextAlign::Center,
                clip_y: None,
            });
        }

        let sess_bar_y = body_y + bar_h + 6.0 * s;
        let sess_bar_h = 24.0 * s * ui;
        let sessions = domain.kbd.term_snapshot.sessions.clone();
        let active_sess = domain.kbd.term_snapshot.active_session;
        let mut sx = body_x;
        for (idx, (title, alive)) in sessions.iter().enumerate() {
            let is_act = idx == active_sess;
            let pill_w = 58.0 * s * ui;
            let close_w = if sessions.len() > 1 { 18.0 * s * ui } else { 0.0 };
            let total_w = pill_w + close_w;
            if sx + total_w > body_x + avail_w - 88.0 * s * ui {
                break;
            }
            let bg = if is_act {
                [0.14, 0.16, 0.13, 0.92]
            } else {
                [0.05, 0.06, 0.05, 0.72]
            };
            let border = if is_act {
                [0.53, 0.59, 0.52, 0.55]
            } else {
                [0.33, 0.35, 0.31, 0.28]
            };
            ui_frame.surface(
                sx,
                sess_bar_y,
                total_w,
                sess_bar_h,
                6.0 * s,
                1.0 * s,
                bg,
                border,
                0.0,
                0.0,
            );
            let label = if *alive {
                title.clone()
            } else {
                format!("{title}·")
            };
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: label,
                left: sx + 6.0 * s,
                top: sess_bar_y + (sess_bar_h - 11.0 * s * ui * 1.25) * 0.5,
                width: (pill_w - 8.0 * s).max(20.0 * s),
                height: sess_bar_h,
                font_size: 11.0 * s * ui,
                color: if is_act {
                    glyphon::Color::rgb(240, 246, 255)
                } else {
                    glyphon::Color::rgb(160, 178, 208)
                },
                bold: is_act,
                align: TextAlign::Left,
                clip_y: None,
            });
            ui_frame.hitbox_px(
                sx,
                sess_bar_y,
                pill_w,
                sess_bar_h,
                ClickAction::TermSelectSession(idx),
            );
            if sessions.len() > 1 {
                ui_frame.texts.push(TextItem {
                    spans: Vec::new(),
                    text: "×".to_string(),
                    left: sx + pill_w,
                    top: sess_bar_y + (sess_bar_h - 11.0 * s * ui * 1.25) * 0.5,
                    width: close_w,
                    height: sess_bar_h,
                    font_size: 11.0 * s * ui,
                    color: glyphon::Color::rgb(170, 190, 220),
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
            sx += total_w + 5.0 * s;
        }
        // '+' new session button (up to 5 sessions)
        if sessions.len() < 5 {
            let plus_w = 24.0 * s * ui;
            ui_frame.pill_button(
                sx,
                sess_bar_y,
                plus_w,
                sess_bar_h,
                "+",
                12.0 * s * ui,
                glyphon::Color::rgb(210, 228, 255),
                false,
                false,
                false,
                ClickAction::TermNewSession,
            );
        }
        // Right-aligned Find toggle button
        let find_w = 48.0 * s * ui;
        ui_frame.pill_button(
            body_x + avail_w - find_w,
            sess_bar_y,
            find_w,
            sess_bar_h,
            "Find",
            10.5 * s * ui,
            if domain.kbd.term_search_open {
                glyphon::Color::rgb(255, 244, 175)
            } else {
                domain.theme.theme.text_secondary
            },
            domain.kbd.term_search_open,
            domain.kbd.term_search_open,
            false,
            ClickAction::TermToggleSearch,
        );

        let search_bar_h = if domain.kbd.term_search_open {
            26.0 * s * ui
        } else {
            0.0
        };
        if domain.kbd.term_search_open {
            let sby = sess_bar_y + sess_bar_h + 5.0 * s;
            ui_frame.surface(
                body_x,
                sby,
                avail_w,
                search_bar_h,
                6.0 * s,
                1.0 * s,
                [0.06, 0.07, 0.06, 0.94],
                [0.53, 0.59, 0.52, 0.55],
                0.0,
                0.0,
            );
            let match_info = if domain.kbd.term_search_query.is_empty() {
                "Ctrl+Shift+F · 검색어 입력".to_string()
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
                if cursor_vis {
                    "|  Search terminal...".to_string()
                } else {
                    "   Search terminal...".to_string()
                }
            } else if cursor_vis {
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
                    glyphon::Color::rgb(140, 165, 200)
                } else {
                    glyphon::Color::rgb(250, 252, 255)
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
                color: glyphon::Color::rgb(249, 241, 165),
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
                color: glyphon::Color::rgb(190, 210, 240),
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

        let term_y = sess_bar_y + sess_bar_h + 6.0 * s + if search_bar_h > 0.0 { search_bar_h + 5.0 * s } else { 0.0 };
        let term_h = (body_y + body_h - term_y).max(80.0 * s);
        // Synced with ~/.config/kitty/kitty.conf (#000000 @ 0.88 opacity)
        let term_bg = if domain.theme.theme.is_light > 0.5 {
            [0.0, 0.0, 0.0, 0.90]
        } else {
            [0.0, 0.0, 0.0, 0.88]
        };
        let term_border = [0.333, 0.349, 0.314, 0.55];
        ui_frame.surface(
            body_x,
            term_y,
            avail_w,
            term_h,
            ui_frame.radius_lg,
            1.0 * s,
            term_bg,
            term_border,
            0.0,
            0.0,
        );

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
            // Draw selection highlight behind text for this row
            if let Some(((sr, sc), (er, ec))) = term_sel {
                if r_u16 >= sr && r_u16 <= er {
                    let c0 = if r_u16 == sr { sc } else { 0 };
                    let c1 = if r_u16 == er {
                        ec
                    } else {
                        snap.cols.saturating_sub(1)
                    };
                    if c1 >= c0 {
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
        *desired_ime_rect_ref = Some([cur_x, cur_y, cell_w, line_h]);
        if snap.cursor_visible && cur_y + line_h <= inner_y + inner_h + 2.0 * s {
            if focused && !ime_preedit.is_empty() {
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
            } else if focused && cursor_vis {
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
            } else if !focused {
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
                text: "Shell exited — Restart 클릭 또는 아무 키나 누르세요".to_string(),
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

        capsules.extend(ui_frame.capsules.drain(..));
        texts.extend(ui_frame.texts.drain(..));
        hitboxes.extend(ui_frame.hitboxes.drain(..));
        return;
    }

    let body_y = body_y + bar_h + 10.0 * s;
    let body_h = (body_h - bar_h - 10.0 * s).max(60.0 * s);

    let search_h = 38.0 * s * ui;
    let search_fs = 13.0 * s * ui;
    ui_frame.surface(
        body_x,
        body_y,
        avail_w,
        search_h,
        ui_frame.radius_md,
        0.0,
        glass_card_bg,
        domain.theme.theme.hairline_border,
        0.0,
        0.0,
    );
    let term_q_raw = if !ime_preedit.is_empty() {
        rice_input::format_input_text(&domain.kbd.input.text, domain.kbd.input.cursor, ime_preedit)
            .0
    } else {
        domain.kbd.input.text.clone()
    };
    let query_is_empty = domain.kbd.input.text.is_empty() && ime_preedit.is_empty();
    let search_text_top = body_y + (search_h - search_fs * 1.25) * 0.5;
    let count_w = 64.0 * s;
    let search_text_left = body_x + (12.0 * s);
    let search_text_w = (avail_w - count_w - 24.0 * s).max(60.0 * s);
    domain.drawer.active_input_box = Some((
        search_text_left,
        search_text_top,
        search_text_w,
        search_h,
        search_fs,
    ));
    let (search_text, search_cursor_byte) = if query_is_empty {
        ("프리셋 · 단축키 검색... (예: btop, Super, resize)".to_string(), 0)
    } else {
        rice_input::format_input_text(&domain.kbd.input.text, domain.kbd.input.cursor, ime_preedit)
    };
    let (term_cx, term_cy) = if query_is_empty {
        (-3.0 * s, 0.0)
    } else {
        measurer.measure_cursor_offset(
            &search_text,
            search_cursor_byte,
            search_text_w,
            search_h,
            search_fs,
        )
    };
    *desired_ime_rect_ref = Some([
        search_text_left + term_cx.max(0.0),
        search_text_top + term_cy,
        2.0 * s,
        search_fs * 1.25,
    ]);
    if focused && (cursor_vis || !ime_preedit.is_empty()) {
        ui_frame.surface(
            search_text_left + term_cx,
            search_text_top + term_cy + search_fs * 0.08,
            1.5 * s,
            search_fs * 1.15,
            0.5 * s,
            0.0,
            cursor_bar_col,
            cursor_bar_col,
            0.0,
            0.0,
        );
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
            domain.theme.theme.text_secondary
        } else {
            domain.theme.theme.text_primary
        },
        bold: false,
        align: TextAlign::Left,
        clip_y: None,
    });
    let total_matches: usize = if query_is_empty {
        domain
            .kbd
            .cheatsheet_sections
            .iter()
            .map(|sec| sec.items.len())
            .sum()
    } else {
        let ql = term_q_raw.trim().to_lowercase();
        let preset_matches = crate::TERM_PRESETS
            .iter()
            .filter(|(t, d, cmd)| {
                t.to_lowercase().contains(&ql)
                    || d.to_lowercase().contains(&ql)
                    || cmd.to_lowercase().contains(&ql)
            })
            .count();
        let shortcut_matches: usize = domain
            .kbd
            .cheatsheet_sections
            .iter()
            .map(|sec| {
                if sec.title.to_lowercase().contains(&ql) {
                    sec.items.len()
                } else {
                    sec.items
                        .iter()
                        .filter(|it| {
                            it.combo.to_lowercase().contains(&ql)
                                || it.desc.to_lowercase().contains(&ql)
                                || it
                                    .qmk_hint
                                    .as_deref()
                                    .is_some_and(|h| h.to_lowercase().contains(&ql))
                        })
                        .count()
                }
            })
            .sum();
        preset_matches + shortcut_matches
    };
    if !query_is_empty {
        let clr_w = 22.0 * s * ui;
        let clr_h = 22.0 * s * ui;
        let clr_x = body_x + avail_w - count_w - clr_w - 14.0 * s;
        let clr_y = body_y + (search_h - clr_h) * 0.5;
        ui_frame.pill_button(
            clr_x,
            clr_y,
            clr_w,
            clr_h,
            "×",
            12.0 * s * ui,
            domain.theme.theme.text_secondary,
            false,
            false,
            true,
            ClickAction::ClearTermSearch,
        );
    }
    ui_frame.texts.push(TextItem {
        spans: Vec::new(),
        text: format!("{total_matches}개"),
        left: body_x + avail_w - count_w - 8.0 * s,
        top: search_text_top + 1.0 * s,
        width: count_w,
        height: search_h,
        font_size: 11.0 * s * ui,
        color: domain.theme.theme.text_secondary,
        bold: false,
        align: TextAlign::Center,
        clip_y: None,
    });

    let sub_y = body_y + search_h + (12.0 * s);
    let sub_h = (body_h - search_h - (12.0 * s)).max(60.0 * s);
    ui::term::draw_term_tab(
        &mut ui_frame,
        &domain.theme.theme,
        &domain.kbd.keymap,
        domain.kbd.layer,
        domain.kbd.hangul,
        &domain.kbd.cheatsheet_sections,
        &term_q_raw,
        &mut domain.kbd.term_scroll,
        &mut domain.kbd.term_max_scroll,
        s,
        ui,
        body_x,
        sub_y,
        avail_w,
        sub_h,
        glass_card_bg,
    );
    capsules.extend(ui_frame.capsules.drain(..));
    texts.extend(ui_frame.texts.drain(..));
    hitboxes.extend(ui_frame.hitboxes.drain(..));
}
