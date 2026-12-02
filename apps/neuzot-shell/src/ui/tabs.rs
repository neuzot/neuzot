use crate::renderer::{CapsuleInstance, IconItem, TextAlign, TextItem};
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
