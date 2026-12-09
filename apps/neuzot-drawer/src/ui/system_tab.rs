use crate::renderer::{TextAlign, TextItem};
use crate::services::qmk_service::KbdOption;
use crate::state::DomainState;
use crate::state::kbd_state::SystemSubTab;
use crate::theme;
use crate::ui::popover::{PopoverAnchor, PopoverItem, PopoverList, PopoverRenderCtx};
use crate::ui::tabs::TabDrawCtx;
use crate::ui::{self, ButtonStyle, ClickAction, UiFrame};

struct KbdSelectPopover<'a> {
    anchor: PopoverAnchor,
    keyboards: &'a [KbdOption],
}

impl PopoverList for KbdSelectPopover<'_> {
    fn anchor(&self) -> PopoverAnchor {
        self.anchor
    }

    fn items(&self) -> Vec<PopoverItem> {
        self.keyboards
            .iter()
            .enumerate()
            .map(|(idx, kb)| {
                let dot = if kb.connected { "●" } else { "○" };
                PopoverItem::new(format!("{dot} {}", kb.name), ClickAction::SelectKeyboard(idx))
                    .selected(kb.active)
            })
            .collect()
    }

    fn width_bounds(&self, scale: f32) -> (f32, f32) {
        (132.0 * scale, 192.0 * scale)
    }

    fn row_height(&self, scale: f32, ui: f32) -> f32 {
        (28.0 * scale * ui).clamp(24.0 * scale, 34.0 * scale)
    }

    fn font_size(&self, scale: f32, ui: f32) -> f32 {
        (11.0 * scale * ui).clamp(10.0 * scale, 13.5 * scale)
    }
}

pub(crate) fn draw_system_tab(domain: &mut DomainState, ctx: &mut TabDrawCtx<'_>) {
    let s = ctx.s;
    let ui = ctx.ui;
    let avail_w = ctx.avail_w;
    let body_x = ctx.body_x;
    let body_y = ctx.body_y;
    let body_h = ctx.body_h;
    let glass_card_bg = ctx.glass_card_bg;

    let mut ui_frame = UiFrame::new(s, &domain.theme.theme, domain.drawer.hovered_action)
        .with_hover_t(domain.drawer.anim_hover_t);

    // ── Raycast-style minimal top strip: Appearance  Keyboard (zero box clutter) ──
    let is_light_top = domain.theme.theme.is_light > 0.5;
    let top_hairline = if is_light_top {
        [0.0, 0.0, 0.0, 0.08]
    } else {
        [1.0, 1.0, 1.0, 0.08]
    };
    let sys_cfg = &domain.theme.ui_config.system;
    let bar_h = sys_cfg.sub_bar_h.clamp(20.0, 48.0) * s * ui;
    let top_div_y = body_y + bar_h + 3.0 * s;
    let ind_col = [
        domain.theme.theme.accent[0],
        domain.theme.theme.accent[1],
        domain.theme.theme.accent[2],
        0.95,
    ];

    let mut cx = body_x;
    for sub in SystemSubTab::ALL {
        let active = domain.kbd.system_tab == sub;
        let label = sub.label();
        let btn_w = ((label.chars().count() as f32 * 7.2) + 20.0).clamp(72.0, 128.0) * s * ui;
        ui_frame.button_styled(
            ButtonStyle::Ghost,
            cx,
            body_y,
            btn_w,
            bar_h,
            6.0 * s,
            label,
            11.0 * s * ui,
            if active {
                domain.theme.theme.text_accent
            } else {
                domain.theme.theme.text_secondary
            },
            active,
            false,
            active,
            ClickAction::SetSystemSubTab(sub),
        );
        if active {
            let ind_inset = 10.0 * s;
            let ind_h = (2.0 * s).max(2.0);
            ui_frame.surface(
                cx + ind_inset,
                top_div_y - ind_h + 1.0 * s,
                (btn_w - ind_inset * 2.0).max(16.0 * s),
                ind_h,
                ind_h * 0.5,
                0.0,
                ind_col,
                ind_col,
                0.0,
                0.0,
            );
        }
        cx += btn_w + 4.0 * s;
    }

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

    let sub_pad_x = sys_cfg.sub_pad_x.clamp(0.0, 200.0) * s;
    let sub_x = body_x + sub_pad_x;
    let sub_w = (avail_w - sub_pad_x * 2.0).max(160.0 * s);
    let sub_gap = sys_cfg.sub_body_gap.clamp(0.0, 48.0) * s;
    let sub_y = top_div_y + sub_gap;
    let sub_h = (body_h - (bar_h + 4.0 * s + sub_gap)).max(60.0 * s);

    let mut kbd_menu_anchor: Option<PopoverAnchor> = None;

    match domain.kbd.system_tab {
        SystemSubTab::Appearance => {
            draw_appearance_panel(&mut ui_frame, domain, s, ui, sub_x, sub_y, sub_w);
        }
        SystemSubTab::Keyboard => {
            kbd_menu_anchor = ui::term::draw_term_tab(
                &mut ui_frame,
                &domain.theme.theme,
                &domain.theme.ui_config,
                &domain.kbd.keymap,
                domain.kbd.layer,
                domain.kbd.kbd_menu_open,
                &domain.kbd.cheatsheet_sections,
                ui::term::TermSearchCtx {
                    raw_text: &domain.kbd.input.text,
                    cursor_byte: domain.kbd.input.cursor,
                    ime_preedit: ctx.ime_preedit,
                    focused: ctx.focused,
                    cursor_vis: ctx.cursor_vis,
                    cursor_bar_col: ctx.cursor_bar_col,
                    measurer: &mut *ctx.measurer,
                    active_input_box: &mut domain.drawer.active_input_box,
                    desired_ime_rect: &mut *ctx.desired_ime_rect,
                },
                &mut domain.kbd.term_scroll,
                &mut domain.kbd.term_max_scroll,
                s,
                ui,
                sub_x,
                sub_y,
                sub_w,
                sub_h,
                glass_card_bg,
            );
        }
    }

    ctx.capsules.extend(ui_frame.capsules.drain(..));
    ctx.texts.extend(ui_frame.texts.drain(..));
    ctx.hitboxes.extend(ui_frame.hitboxes.drain(..));

    if domain.kbd.system_tab == SystemSubTab::Keyboard
        && domain.kbd.kbd_menu_open
        && let Some(anchor) = kbd_menu_anchor
    {
        let popover = KbdSelectPopover {
            anchor,
            keyboards: &domain.kbd.keymap.keyboards,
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
            hitboxes: ctx.hitboxes,
        };
        popover.render(&mut pop_ctx);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_appearance_panel(
    ui_frame: &mut UiFrame<'_>,
    domain: &DomainState,
    s: f32,
    ui: f32,
    body_x: f32,
    body_y: f32,
    avail_w: f32,
) {
    let theme = &domain.theme.theme;
    let cfg = &domain.theme.ui_config;
    let pad = 6.0 * s;
    let inner_w = (avail_w - pad * 2.0).max(160.0 * s);
    let sec_fs = 11.5 * s * ui;
    let label_fs = 12.0 * s * ui;
    let btn_h = 26.0 * s * ui;
    let row_step = cfg.system.row_step.clamp(24.0, 64.0) * s * ui;
    let hairline = if theme.is_light > 0.5 {
        [0.0, 0.0, 0.0, 0.08]
    } else {
        [1.0, 1.0, 1.0, 0.08]
    };
    let mut cur_y = body_y;

    // ── 1. Theme & Color ──
    let theme_card_h = pad + 24.0 * s * ui + row_step * 3.0;
    let mut ry = cur_y + pad;
    ui_frame.texts.push(TextItem {
        spans: Vec::new(),
        text: "Theme & Color".to_string(),
        left: body_x + pad,
        top: ry,
        width: inner_w,
        height: 20.0 * s * ui,
        font_size: sec_fs,
        color: theme.text_accent,
        bold: true,
        align: TextAlign::Left,
        clip_y: None,
    });
    ry += 22.0 * s * ui;

    // Row 1: Color Scheme + Matugen Sync
    draw_setting_label(ui_frame, theme, body_x + pad, ry, btn_h, label_fs, "Color Scheme");
    let matugen_w = 88.0 * s * ui;
    let scheme_w = 84.0 * s * ui;
    let scheme_label = if theme.is_light > 0.5 { "Light" } else { "Dark" };
    ui_frame.pill_button(
        body_x + avail_w - pad - matugen_w - scheme_w - 6.0 * s,
        ry,
        scheme_w,
        btn_h,
        scheme_label,
        11.0 * s * ui,
        theme.text_primary,
        true,
        false,
        true,
        ClickAction::SettingsToggleColorScheme,
    );
    ui_frame.pill_button(
        body_x + avail_w - pad - matugen_w,
        ry,
        matugen_w,
        btn_h,
        "Matugen",
        11.0 * s * ui,
        theme.text_secondary,
        false,
        false,
        true,
        ClickAction::SettingsSyncMatugen,
    );
    ry += row_step;

    // Row 2: Accent Color swatches
    draw_setting_label(ui_frame, theme, body_x + pad, ry, btn_h, label_fs, "Accent");
    let chip_count = theme::ACCENT_PRESETS.len();
    let chip_gap = 6.0 * s;
    let chip_w = 24.0 * s * ui;
    let chips_total_w = (chip_count as f32) * chip_w + ((chip_count.saturating_sub(1)) as f32) * chip_gap;
    let chip_start_x = body_x + avail_w - pad - chips_total_w;
    for (i, &(hex, r, g, b)) in theme::ACCENT_PRESETS.iter().enumerate() {
        let cx = chip_start_x + (i as f32) * (chip_w + chip_gap);
        let is_cur = domain.theme.accent_override.as_deref() == Some(hex);
        let chip_col = theme::srgb_hex_to_linear(r, g, b, 1.0);
        let border = if is_cur {
            [1.0, 1.0, 1.0, 0.9]
        } else {
            theme.hairline_border
        };
        ui_frame.surface(
            cx,
            ry + (btn_h - chip_w) * 0.5,
            chip_w,
            chip_w,
            chip_w * 0.5,
            if is_cur { 2.0 * s } else { 1.0 * s },
            chip_col,
            border,
            0.0,
            0.0,
        );
        ui_frame.hitbox_px(
            cx,
            ry + (btn_h - chip_w) * 0.5,
            chip_w,
            chip_w,
            ClickAction::SettingsAccent(i),
        );
    }
    ry += row_step;

    // Row 3: Background Opacity (drawer_bg_alpha)
    draw_setting_label(ui_frame, theme, body_x + pad, ry, btn_h, label_fs, "Background Opacity");
    let step_btn_w = 32.0 * s * ui;
    let val_w = 54.0 * s * ui;
    let right_x = body_x + avail_w - pad;
    ui_frame.pill_button(
        right_x - step_btn_w,
        ry,
        step_btn_w,
        btn_h,
        "+",
        13.0 * s * ui,
        theme.text_primary,
        false,
        false,
        true,
        ClickAction::SettingsBgAlphaInc,
    );
    ui_frame.texts.push(TextItem {
        spans: Vec::new(),
        text: format!("{}%", (cfg.drawer_bg_alpha * 100.0).round() as i32),
        left: right_x - step_btn_w - val_w - 4.0 * s,
        top: ry + (btn_h - 11.5 * s * ui * 1.25) * 0.5,
        width: val_w,
        height: btn_h,
        font_size: 11.5 * s * ui,
        color: theme.text_primary,
        bold: true,
        align: TextAlign::Center,
        clip_y: None,
    });
    ui_frame.pill_button(
        right_x - step_btn_w * 2.0 - val_w - 8.0 * s,
        ry,
        step_btn_w,
        btn_h,
        "−",
        13.0 * s * ui,
        theme.text_primary,
        false,
        false,
        true,
        ClickAction::SettingsBgAlphaDec,
    );

    cur_y += theme_card_h + 6.0 * s;
    ui_frame.surface(
        body_x + pad,
        cur_y,
        inner_w,
        1.0 * s,
        0.0,
        0.0,
        hairline,
        [0.0; 4],
        0.0,
        0.0,
    );
    cur_y += 10.0 * s;

    // ── 2. Typography & Icons ──
    let mut ty = cur_y + pad;
    ui_frame.texts.push(TextItem {
        spans: Vec::new(),
        text: "Typography & Icons".to_string(),
        left: body_x + pad,
        top: ty,
        width: inner_w,
        height: 20.0 * s * ui,
        font_size: sec_fs,
        color: theme.text_accent,
        bold: true,
        align: TextAlign::Left,
        clip_y: None,
    });
    ty += 22.0 * s * ui;

    // UI Font Size
    draw_setting_label(ui_frame, theme, body_x + pad, ty, btn_h, label_fs, "UI Font Size");
    ui_frame.pill_button(
        right_x - step_btn_w,
        ty,
        step_btn_w,
        btn_h,
        "+",
        13.0 * s * ui,
        theme.text_primary,
        false,
        false,
        true,
        ClickAction::SettingsFontInc,
    );
    ui_frame.texts.push(TextItem {
        spans: Vec::new(),
        text: format!("{:.0}px", domain.drawer.font_size),
        left: right_x - step_btn_w - val_w - 4.0 * s,
        top: ty + (btn_h - 11.5 * s * ui * 1.25) * 0.5,
        width: val_w,
        height: btn_h,
        font_size: 11.5 * s * ui,
        color: theme.text_primary,
        bold: true,
        align: TextAlign::Center,
        clip_y: None,
    });
    ui_frame.pill_button(
        right_x - step_btn_w * 2.0 - val_w - 8.0 * s,
        ty,
        step_btn_w,
        btn_h,
        "−",
        13.0 * s * ui,
        theme.text_primary,
        false,
        false,
        true,
        ClickAction::SettingsFontDec,
    );
    ty += row_step;

    // Icon Theme
    draw_setting_label(ui_frame, theme, body_x + pad, ty, btn_h, label_fs, "Icon Theme");
    let icon_btn_w = 136.0 * s * ui;
    let icon_theme_label = if theme.icon_theme.is_empty() {
        "Auto"
    } else {
        theme.icon_theme.as_str()
    };
    ui_frame.pill_button(
        right_x - icon_btn_w,
        ty,
        icon_btn_w,
        btn_h,
        icon_theme_label,
        11.0 * s * ui,
        theme.text_primary,
        false,
        false,
        true,
        ClickAction::SettingsCycleIconTheme,
    );
    ty += row_step;

    // Icon Size
    draw_setting_label(ui_frame, theme, body_x + pad, ty, btn_h, label_fs, "Icon Size");
    ui_frame.pill_button(
        right_x - step_btn_w,
        ty,
        step_btn_w,
        btn_h,
        "+",
        13.0 * s * ui,
        theme.text_primary,
        false,
        false,
        true,
        ClickAction::SettingsIconSizeInc,
    );
    ui_frame.texts.push(TextItem {
        spans: Vec::new(),
        text: format!("{:.0}px", theme.icon_size),
        left: right_x - step_btn_w - val_w - 4.0 * s,
        top: ty + (btn_h - 11.5 * s * ui * 1.25) * 0.5,
        width: val_w,
        height: btn_h,
        font_size: 11.5 * s * ui,
        color: theme.text_primary,
        bold: true,
        align: TextAlign::Center,
        clip_y: None,
    });
    ui_frame.pill_button(
        right_x - step_btn_w * 2.0 - val_w - 8.0 * s,
        ty,
        step_btn_w,
        btn_h,
        "−",
        13.0 * s * ui,
        theme.text_primary,
        false,
        false,
        true,
        ClickAction::SettingsIconSizeDec,
    );
    ty += row_step;

    // Open ui.json
    draw_setting_label(ui_frame, theme, body_x + pad, ty, btn_h, label_fs, "Config File");
    let cfg_btn_w = 112.0 * s * ui;
    ui_frame.pill_button(
        right_x - cfg_btn_w,
        ty,
        cfg_btn_w,
        btn_h,
        "ui.json 열기",
        11.0 * s * ui,
        theme.text_accent,
        false,
        false,
        true,
        ClickAction::SettingsOpenConfig,
    );
}

fn draw_setting_label(
    ui_frame: &mut UiFrame<'_>,
    theme: &theme::Theme,
    x: f32,
    y: f32,
    h: f32,
    fs: f32,
    text: &str,
) {
    ui_frame.texts.push(TextItem {
        spans: Vec::new(),
        text: text.to_string(),
        left: x,
        top: y + (h - fs * 1.25) * 0.5,
        width: 160.0,
        height: h,
        font_size: fs,
        color: theme.text_primary,
        bold: false,
        align: TextAlign::Left,
        clip_y: None,
    });
}
