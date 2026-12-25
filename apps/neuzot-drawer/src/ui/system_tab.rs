use crate::state::scrollbar::{ScrollBar, ScrollTarget};
mod files;
mod keyhub;
mod keyboard;
mod pointer;
use crate::config::{UiColorField, UiLanguage, UiNumField};
use crate::renderer::{TextAlign, TextItem};
use crate::services::qmk_service::KbdOption;
use crate::state::DomainState;
use crate::state::kbd_state::SystemSubTab;
use crate::theme;
use crate::ui::popover::{PopoverAnchor, PopoverItem, PopoverList, PopoverRenderCtx};
use crate::ui::tabs::TabDrawCtx;
use crate::ui::{self, ButtonStyle, ClickAction, UiFrame};
pub(crate) use pointer::action_label as pointer_action_label;

pub(crate) fn settings_section(lang: UiLanguage, index: u8) -> &'static str {
    match index {
        0 => lang.pick("테마와 색상", "Theme and colors"),
        1 => lang.pick("불투명도", "Opacity"),
        2 => lang.pick("글꼴과 아이콘", "Fonts and icons"),
        3 => lang.pick("드로어와 헤더", "Drawer and header"),
        4 => lang.pick("대화와 입력", "Chat and input"),
        5 => lang.pick("대화 시작 문구", "Chat greetings"),
        6 => lang.pick("사용자 색상", "Custom colors"),
        7 => lang.pick("키보드 배치", "Keyboard layout"),
        8 => lang.pick("시스템 탭 배치", "System tab layout"),
        9 => lang.pick("창과 화면 효과", "Windows and effects"),
        _ => lang.pick("설정 섹션", "Settings section"),
    }
}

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
                PopoverItem::new(
                    format!("{dot} {}", kb.name),
                    ClickAction::SelectKeyboard(idx),
                )
                .selected(kb.active)
            })
            .collect()
    }

    fn width_bounds(&self, scale: f32) -> (f32, f32) {
        (132.0 * scale, 192.0 * scale)
    }
}

pub(crate) fn draw_system_tab(domain: &mut DomainState, ctx: &mut TabDrawCtx<'_>) {
    let s = ctx.s;
    let ui = ctx.ui;
    let avail_w = ctx.avail_w;
    // Keep the last subtab reachable even during the horizontal tab transition.
    let body_x = ctx.body_x.clamp(0., (ctx.panel_w - avail_w).max(0.));
    let body_y = ctx.body_y;
    let body_h = ctx.body_h;
    let glass_card_bg = ctx.glass_card_bg;

    let mut ui_frame = UiFrame::new(s, &domain.theme.theme, domain.drawer.hovered_action)
        .with_hover_t(domain.drawer.anim_hover_t);

    // Keep every system tab accessible at the minimum drawer width.
    let is_light_top = domain.theme.theme.is_light > 0.5;
    let top_hairline = if is_light_top {
        [0.0, 0.0, 0.0, 0.08]
    } else {
        [1.0, 1.0, 1.0, 0.08]
    };
    let lang = domain.theme.ui_config.language;
    let sys_cfg = &domain.theme.ui_config.system;
    let bar_h = (sys_cfg.sub_bar_h.clamp(20.0, 48.0) * s * ui).max(24.0 * s);
    let count = SystemSubTab::ALL.len();
    let cols = if avail_w < 284. * s {
        3
    } else if avail_w < 450. * s {
        4
    } else {
        count
    };
    let bar_step = bar_h + 3. * s;
    let top_div_y = body_y + count.div_ceil(cols) as f32 * bar_step;
    let btn_w = (avail_w - 4. * s * (cols - 1) as f32) / cols as f32;
    // Reserve the moving underline for the main navigation.
    ui_frame.surface(
        body_x,
        body_y,
        avail_w,
        top_div_y - body_y - 3. * s,
        ui_frame.radius_sm,
        0.,
        domain.theme.theme.bg_elevated,
        [0.; 4],
        0.,
        0.,
    );

    for (index, sub) in SystemSubTab::ALL.into_iter().enumerate() {
        let active = domain.kbd.system_tab == sub;
        let cx = body_x + (index % cols) as f32 * (btn_w + 4. * s);
        let cy = body_y + (index / cols) as f32 * bar_step;
        let label = match sub {
            SystemSubTab::Control if btn_w < ctx.metrics.caption * 9. => {
                lang.pick("제어", "Control")
            }
            SystemSubTab::Keyboard if btn_w < ctx.metrics.caption * 5. => {
                lang.pick("키보드", "Keys")
            }
            SystemSubTab::Graphic if btn_w < ctx.metrics.caption * 5. => lang.pick("그래픽", "GPU"),
            SystemSubTab::Files if btn_w < ctx.metrics.caption * 8.5 => {
                lang.pick("파일 설정", "File prefs")
            }
            _ => sub.label(lang),
        };
        let units: f32 = label
            .chars()
            .map(|ch| {
                if ch == ' ' {
                    0.35
                } else if ch.is_ascii() {
                    0.58
                } else {
                    1.05
                }
            })
            .sum();
        let font_size = ctx
            .metrics
            .caption
            .min((btn_w - 4. * s) / units)
            .max(11. * s);
        let action = ClickAction::SetSystemSubTab(sub);
        ui_frame.menu_highlight([cx, cy, btn_w, bar_h], action, active, false, 1.);
        ui_frame.button_styled(
            ButtonStyle::Ghost,
            [cx, cy, btn_w, bar_h, 6.0 * s],
            label,
            (
                font_size,
                if active {
                    domain.theme.theme.text_accent
                } else {
                    domain.theme.theme.text_secondary
                },
            ),
            crate::ui::ButtonFlags {
                active,
                force_hover: false,
                bold: active,
            },
            action,
        );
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

    let sub_pad_x =
        (sys_cfg.sub_pad_x.clamp(0.0, 200.0) * s).min(((avail_w - 160. * s) * 0.5).max(0.));
    let sub_x = body_x + sub_pad_x;
    let sub_w = (avail_w - sub_pad_x * 2.0).max(160.0 * s);
    let sub_gap = sys_cfg.sub_body_gap.clamp(0.0, 48.0) * s;
    let language_y = top_div_y + sub_gap;
    let m = ctx.metrics;
    let row_h = (m.button / s).round() * s + m.gap;
    let sub_y = language_y + row_h;
    let sub_h = (body_y + body_h - sub_y - s).max(60.0 * s);

    // Match the two rightmost action columns in the compact KeyHub layout.
    let button_w = ((sub_w - 2.0 * m.tight) / 3.0).min(m.caption * 7.5);
    let label_w = sub_w - 2.0 * (button_w + m.tight);
    let label_fs = m.label.min(label_w / 5.4);
    ui_frame.texts.push(TextItem {
        spans: Vec::new(),
        text: lang.pick("표시 언어", "Language").into(),
        left: sub_x,
        top: language_y + (m.button - label_fs * 1.25) * 0.5,
        width: label_w,
        height: m.button,
        font_size: label_fs,
        color: domain.theme.theme.text_primary,
        bold: false,
        align: TextAlign::Left,
        clip_y: None,
    });
    for (index, (choice, label)) in [(UiLanguage::Ko, "한국어"), (UiLanguage::En, "English")]
        .into_iter()
        .enumerate()
    {
        let active = lang == choice;
        let x = sub_x + label_w + m.tight + index as f32 * (button_w + m.tight);
        let style = if active {
            ButtonStyle::Primary
        } else {
            ButtonStyle::Secondary
        };
        ui_frame.button_styled(
            style,
            [x, language_y, button_w, m.button, ui_frame.radius_sm],
            label,
            (
                m.caption.min(button_w / 5.3),
                domain.theme.theme.text_primary,
            ),
            ui::ButtonFlags {
                active,
                force_hover: false,
                bold: active,
            },
            ClickAction::SetLanguage(choice),
        );
    }

    let mut kbd_menu_anchor: Option<PopoverAnchor> = None;

    match domain.kbd.system_tab {
        SystemSubTab::Pointer => {
            domain.kbd.term_scroll = 0.;
            domain.kbd.term_max_scroll = 0.;
            pointer::draw(&mut ui_frame, domain, m, [sub_x, sub_y, sub_w, sub_h]);
        }
        SystemSubTab::Files => {
            domain.kbd.term_scroll = 0.;
            domain.kbd.term_max_scroll = 0.;
            files::draw(&mut ui_frame, domain, m, [sub_x, sub_y, sub_w, sub_h]);
        }
        SystemSubTab::Control => {
            domain.kbd.term_scroll = 0.;
            domain.kbd.term_max_scroll = 0.;
            ui::control_center::draw(
                &mut ui_frame,
                &mut domain.control,
                m,
                [sub_x, sub_y, sub_w, sub_h],
                lang,
            );
        }
        SystemSubTab::Appearance => {
            draw_appearance_panel(
                &mut ui_frame,
                &domain.theme,
                &domain.drawer,
                &mut domain.kbd,
                s,
                ui,
                sub_x,
                sub_y,
                sub_w,
                sub_h,
            );
        }
        SystemSubTab::Keyboard => {
            kbd_menu_anchor = keyboard::draw(
                &mut ui_frame,
                &domain.theme.theme,
                &domain.theme.ui_config,
                &domain.kbd.keymap,
                domain.kbd.layer,
                domain.kbd.kbd_menu_open,
                &domain.kbd.cheatsheet_sections,
                &domain.kbd.inspector,
                &domain.kbd.shortcuts,
                keyboard::SearchCtx {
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
        SystemSubTab::KeyHub => {
            keyhub::draw(
                &mut ui_frame,
                &domain.hub,
                &mut domain.kbd,
                ctx.metrics,
                [sub_x, sub_y, sub_w, sub_h],
                lang,
            );
        }
        SystemSubTab::Graphic => {
            draw_graphic_panel(
                &mut ui_frame,
                &domain.theme.theme,
                &mut domain.kbd,
                s,
                ui,
                [sub_x, sub_y, sub_w, sub_h],
                lang,
            );
        }
    }

    ctx.capsules.append(&mut ui_frame.capsules);
    ctx.icons.append(&mut ui_frame.icons);
    ctx.texts.append(&mut ui_frame.texts);
    ctx.hitboxes.append(&mut ui_frame.hitboxes);

    if domain.kbd.system_tab == SystemSubTab::Keyboard
        && domain.kbd.kbd_menu_open
        && let Some(anchor) = kbd_menu_anchor
    {
        let popover = KbdSelectPopover {
            anchor,
            keyboards: &domain.kbd.keymap.keyboards,
        };
        let mut pop_ctx = PopoverRenderCtx {
            progress: domain
                .drawer
                .menu_progress(ClickAction::ToggleKbdMenu)
                .max(0.02),
            interactive: true,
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
    theme_state: &crate::state::theme_state::ThemeState,
    drawer: &crate::state::drawer::DrawerWindowState,
    kbd: &mut crate::state::kbd_state::KbdState,
    s: f32,
    ui: f32,
    body_x: f32,
    body_y: f32,
    avail_w: f32,
    body_h: f32,
) {
    let theme = &theme_state.theme;
    let cfg = &theme_state.ui_config;
    let lang = cfg.language;
    let scroll = kbd.term_scroll;
    let collapsed_mask = kbd.appearance_collapsed_mask;
    let color_edit_field = kbd.color_edit_field;
    let color_edit_buf = kbd.color_edit_buf.as_str();
    let clip_top = body_y;
    let clip_bottom = body_y + body_h;
    let clip = Some([clip_top, clip_bottom]);

    let metrics = neuzot_ui::shell::ShellMetrics::new(s, ui, theme.is_light > 0.5);
    let pad = metrics.tight;
    let inner_w = (avail_w - pad * 2.0).max(160.0 * s);
    let left_x = body_x + pad;
    let right_x = body_x + avail_w - pad;
    let sec_fs = metrics.body;
    let label_fs = metrics.label;
    let btn_h = metrics.button;
    let sec_hdr_h = btn_h;
    let row_step = (cfg.system.row_step.clamp(24.0, 64.0) * s * ui).max(btn_h + metrics.tight);
    let step_btn_w = btn_h;
    let val_w = (inner_w * 0.19).clamp(48.0 * s, 58.0 * s * ui.max(1.0));
    let hairline = if theme.is_light > 0.5 {
        [0.0, 0.0, 0.0, 0.08]
    } else {
        [1.0, 1.0, 1.0, 0.08]
    };

    let row_visible =
        |sy: f32, h: f32| -> bool { sy >= clip_top - 1.0 && sy + h <= clip_bottom + 1.0 };

    let mut cur_y = pad;

    let draw_divider = |ui_frame: &mut UiFrame<'_>, cur_y: &mut f32| {
        *cur_y += 4.0 * s;
        let sy = body_y + *cur_y - scroll;
        if row_visible(sy, 1.0 * s) {
            ui_frame.surface(
                left_x,
                sy,
                inner_w,
                1.0 * s,
                0.0,
                0.0,
                hairline,
                [0.0; 4],
                0.0,
                0.0,
            );
        }
        *cur_y += 10.0 * s;
    };

    let draw_section_header = |ui_frame: &mut UiFrame<'_>, cur_y: &mut f32, sec_idx: u8| -> bool {
        let collapsed = (collapsed_mask & (1u16 << sec_idx)) != 0;
        let sy = body_y + *cur_y - scroll;
        if row_visible(sy, sec_hdr_h) {
            let action = ClickAction::SettingsToggleSection(sec_idx);
            let hover = ui_frame.hover_factor(action, false);
            if hover > 0.0 {
                let mut fill = theme.bg_elevated;
                fill[3] *= hover;
                ui_frame.surface(
                    left_x,
                    sy,
                    inner_w,
                    sec_hdr_h,
                    ui_frame.radius_sm,
                    0.0,
                    fill,
                    [0.0; 4],
                    0.0,
                    0.0,
                );
            }
            // A drawn plus/minus keeps disclosure visible on fonts lacking triangles.
            let cx = right_x - metrics.gap;
            let cy = sy + sec_hdr_h * 0.5;
            ui_frame.surface(
                cx - 5.0 * s,
                cy - s,
                10.0 * s,
                2.0 * s,
                s,
                0.0,
                theme.accent,
                [0.0; 4],
                0.0,
                0.0,
            );
            if collapsed {
                ui_frame.surface(
                    cx - s,
                    cy - 5.0 * s,
                    2.0 * s,
                    10.0 * s,
                    s,
                    0.0,
                    theme.accent,
                    [0.0; 4],
                    0.0,
                    0.0,
                );
            }
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: settings_section(lang, sec_idx).into(),
                left: left_x + metrics.tight,
                top: sy + (sec_hdr_h - sec_fs * 1.25) * 0.5,
                width: inner_w - metrics.inset - metrics.gap,
                height: sec_hdr_h,
                font_size: sec_fs,
                color: theme.text_accent,
                bold: true,
                align: TextAlign::Left,
                clip_y: clip,
            });
            ui_frame.hitbox_px(
                left_x,
                sy,
                inner_w,
                sec_hdr_h,
                ClickAction::SettingsToggleSection(sec_idx),
            );
        }
        *cur_y += sec_hdr_h + 2.0 * s;
        !collapsed
    };

    let draw_num_row = |ui_frame: &mut UiFrame<'_>, cur_y: &mut f32, field: UiNumField| {
        let sy = body_y + *cur_y - scroll;
        if row_visible(sy, btn_h) {
            draw_setting_label(
                ui_frame,
                theme,
                left_x,
                sy,
                btn_h,
                label_fs,
                field.localized_label(lang),
                clip,
            );
            ui_frame.pill_button(
                right_x - step_btn_w,
                sy,
                step_btn_w,
                btn_h,
                "+",
                13.0 * s * ui,
                theme.text_primary,
                false,
                false,
                true,
                ClickAction::SettingsUiNumStep(field, 1),
            );
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: field.format_value(cfg),
                left: right_x - step_btn_w - val_w - 4.0 * s,
                top: sy + (btn_h - 11.5 * s * ui * 1.25) * 0.5,
                width: val_w,
                height: btn_h,
                font_size: 11.5 * s * ui,
                color: theme.text_primary,
                bold: true,
                align: TextAlign::Center,
                clip_y: clip,
            });
            ui_frame.pill_button(
                right_x - step_btn_w * 2.0 - val_w - 8.0 * s,
                sy,
                step_btn_w,
                btn_h,
                "−",
                13.0 * s * ui,
                theme.text_primary,
                false,
                false,
                true,
                ClickAction::SettingsUiNumStep(field, -1),
            );
        }
        *cur_y += row_step;
    };

    let draw_color_row = |ui_frame: &mut UiFrame<'_>, cur_y: &mut f32, field: UiColorField| {
        let sy = body_y + *cur_y - scroll;
        if row_visible(sy, btn_h) {
            draw_setting_label(
                ui_frame,
                theme,
                left_x,
                sy,
                btn_h,
                label_fs,
                field.localized_label(lang),
                clip,
            );
            let editing = color_edit_field == Some(field);
            let raw_str = if editing {
                color_edit_buf
            } else {
                field.get(cfg)
            };
            let parsed = theme::parse_css_color(raw_str.trim());
            let swatch_sz = 18.0 * s * ui;
            let swatch_y = sy + (btn_h - swatch_sz) * 0.5;

            if editing {
                let act_w = 26.0 * s * ui;
                let gap = 4.0 * s;
                let box_w = (inner_w - 138.0 * s * ui - act_w * 2.0 - swatch_sz - gap * 3.0)
                    .clamp(110.0 * s * ui, 220.0 * s * ui);
                let cancel_x = right_x - act_w;
                let save_x = cancel_x - gap - act_w;
                let box_x = save_x - gap - box_w;
                let swatch_x = box_x - gap - swatch_sz;

                let swatch_col = parsed
                    .map(|(r, g, b, a)| theme::srgb_hex_to_linear(r, g, b, a.max(0.25)))
                    .unwrap_or(theme.danger);
                ui_frame.surface(
                    swatch_x,
                    swatch_y,
                    swatch_sz,
                    swatch_sz,
                    swatch_sz * 0.3,
                    1.0 * s,
                    swatch_col,
                    theme.hairline_border,
                    0.0,
                    0.0,
                );

                let border_col = if parsed.is_some() {
                    theme.accent
                } else {
                    theme.danger
                };
                let inp_fill = if theme.is_light > 0.5 {
                    theme.bg_base
                } else {
                    theme::srgb_hex_to_linear(0x28, 0x28, 0x2C, 0.85)
                };
                ui_frame.surface(
                    box_x,
                    sy,
                    box_w,
                    btn_h,
                    ui_frame.radius_sm,
                    1.5 * s,
                    inp_fill,
                    border_col,
                    0.35,
                    0.0,
                );
                let disp = format!("{color_edit_buf}|");
                ui_frame.texts.push(TextItem {
                    spans: Vec::new(),
                    text: disp,
                    left: box_x + 7.0 * s,
                    top: sy + (btn_h - 10.5 * s * ui * 1.25) * 0.5,
                    width: (box_w - 14.0 * s).max(20.0 * s),
                    height: btn_h,
                    font_size: 10.5 * s * ui,
                    color: theme.text_primary,
                    bold: false,
                    align: TextAlign::Left,
                    clip_y: clip,
                });

                ui_frame.pill_button(
                    save_x,
                    sy,
                    act_w,
                    btn_h,
                    "✓",
                    11.5 * s * ui,
                    if parsed.is_some() {
                        theme.text_accent
                    } else {
                        theme.text_secondary
                    },
                    parsed.is_some(),
                    false,
                    true,
                    ClickAction::SettingsUiColorCommit,
                );
                ui_frame.pill_button(
                    cancel_x,
                    sy,
                    act_w,
                    btn_h,
                    "✕",
                    11.0 * s * ui,
                    theme.text_secondary,
                    false,
                    false,
                    true,
                    ClickAction::SettingsUiColorCancel,
                );
            } else {
                let val_btn_w = (inner_w - 150.0 * s * ui - swatch_sz - 6.0 * s)
                    .clamp(120.0 * s * ui, 210.0 * s * ui);
                let val_btn_x = right_x - val_btn_w;
                let swatch_x = val_btn_x - 6.0 * s - swatch_sz;

                let swatch_col = parsed
                    .map(|(r, g, b, a)| theme::srgb_hex_to_linear(r, g, b, a.max(0.25)))
                    .unwrap_or(theme.bg_elevated);
                ui_frame.surface(
                    swatch_x,
                    swatch_y,
                    swatch_sz,
                    swatch_sz,
                    swatch_sz * 0.3,
                    1.0 * s,
                    swatch_col,
                    theme.hairline_border,
                    0.0,
                    0.0,
                );
                ui_frame.hitbox_px(
                    swatch_x,
                    swatch_y,
                    swatch_sz,
                    swatch_sz,
                    ClickAction::SettingsUiColorFocus(field),
                );
                ui_frame.pill_button(
                    val_btn_x,
                    sy,
                    val_btn_w,
                    btn_h,
                    raw_str,
                    10.5 * s * ui,
                    theme.text_primary,
                    false,
                    false,
                    true,
                    ClickAction::SettingsUiColorFocus(field),
                );
            }
        }
        *cur_y += row_step;
    };

    // ── 1. Theme & Color ──
    if draw_section_header(ui_frame, &mut cur_y, 0) {
        // Row: Color Scheme + Matugen Sync
        let sy = body_y + cur_y - scroll;
        if row_visible(sy, btn_h) {
            draw_setting_label(
                ui_frame,
                theme,
                left_x,
                sy,
                btn_h,
                label_fs,
                lang.pick("화면 모드", "Mode"),
                clip,
            );
            let matugen_w = 76.0 * s * ui;
            let scheme_w = 60.0 * s * ui;
            ui_frame.pill_button(
                right_x - matugen_w - scheme_w - 6.0 * s,
                sy,
                scheme_w,
                btn_h,
                theme_state.scheme_label(),
                11.0 * s * ui,
                theme.text_primary,
                true,
                false,
                true,
                ClickAction::SettingsToggleColorScheme,
            );
            ui_frame.pill_button(
                right_x - matugen_w,
                sy,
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
        }
        cur_y += row_step;

        // Row: Accent Color swatches
        let sy = body_y + cur_y - scroll;
        if row_visible(sy, btn_h) {
            draw_setting_label(
                ui_frame,
                theme,
                left_x,
                sy,
                btn_h,
                label_fs,
                lang.pick("강조색", "Accent"),
                clip,
            );
            let chip_count = theme::ACCENT_PRESETS.len();
            let chip_gap = metrics.gap;
            let chip_w =
                (24.0 * s * ui).min((inner_w - label_fs * 4.0) / chip_count as f32 - chip_gap);
            let chips_total_w =
                (chip_count as f32) * chip_w + ((chip_count.saturating_sub(1)) as f32) * chip_gap;
            let chip_start_x = right_x - chips_total_w;
            for (i, &(hex, r, g, b)) in theme::ACCENT_PRESETS.iter().enumerate() {
                let cx = chip_start_x + (i as f32) * (chip_w + chip_gap);
                let is_cur = theme_state.accent_override.as_deref() == Some(hex);
                let chip_col = theme::srgb_hex_to_linear(r, g, b, 1.0);
                let border = if is_cur {
                    if theme.is_light > 0.5 {
                        [0.0, 0.0, 0.0, 0.9]
                    } else {
                        [1.0, 1.0, 1.0, 0.9]
                    }
                } else {
                    theme.hairline_border
                };
                ui_frame.surface(
                    cx,
                    sy + (btn_h - chip_w) * 0.5,
                    chip_w,
                    chip_w,
                    chip_w * 0.5,
                    if is_cur { 2.0 * s } else { 1.0 * s },
                    chip_col,
                    border,
                    0.0,
                    0.0,
                );
                let action = ClickAction::SettingsAccent(i);
                if is_cur {
                    ui_frame.lucide_icon(
                        "check",
                        glyphon::Color::rgb(20, 20, 20),
                        cx + (chip_w - metrics.icon) * 0.5,
                        sy + (btn_h - metrics.icon) * 0.5,
                        metrics.icon,
                    );
                }
                ui_frame.hitbox_px(cx - chip_gap * 0.5, sy, chip_w + chip_gap, btn_h, action);
            }
        }
        cur_y += row_step;

        // Row: Use Custom Colors toggle
        let sy = body_y + cur_y - scroll;
        if row_visible(sy, btn_h) {
            draw_setting_label(
                ui_frame,
                theme,
                left_x,
                sy,
                btn_h,
                label_fs,
                lang.pick("사용자 색상", "Custom colors"),
                clip,
            );
            let toggle_w = 88.0 * s * ui;
            let on = cfg.colors.use_custom_colors;
            ui_frame.pill_button(
                right_x - toggle_w,
                sy,
                toggle_w,
                btn_h,
                if on {
                    lang.pick("켜짐", "On")
                } else {
                    lang.pick("꺼짐", "Off")
                },
                11.0 * s * ui,
                if on {
                    theme.text_accent
                } else {
                    theme.text_secondary
                },
                on,
                false,
                true,
                ClickAction::SettingsToggleCustomColors,
            );
        }
        cur_y += row_step;
    }

    draw_divider(ui_frame, &mut cur_y);

    // ── 2. Opacity ──
    if draw_section_header(ui_frame, &mut cur_y, 1) {
        for &field in UiNumField::OPACITY_FIELDS {
            draw_num_row(ui_frame, &mut cur_y, field);
        }
    }

    draw_divider(ui_frame, &mut cur_y);

    // ── 3. Typography & Icons ──
    if draw_section_header(ui_frame, &mut cur_y, 2) {
        // UI Font Size
        let sy = body_y + cur_y - scroll;
        if row_visible(sy, btn_h) {
            draw_setting_label(
                ui_frame,
                theme,
                left_x,
                sy,
                btn_h,
                label_fs,
                lang.pick("글자 크기", "Font size"),
                clip,
            );
            ui_frame.pill_button(
                right_x - step_btn_w,
                sy,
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
                text: format!("{:.0}px", drawer.font_size),
                left: right_x - step_btn_w - val_w - 4.0 * s,
                top: sy + (btn_h - 11.5 * s * ui * 1.25) * 0.5,
                width: val_w,
                height: btn_h,
                font_size: 11.5 * s * ui,
                color: theme.text_primary,
                bold: true,
                align: TextAlign::Center,
                clip_y: clip,
            });
            ui_frame.pill_button(
                right_x - step_btn_w * 2.0 - val_w - 8.0 * s,
                sy,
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
        }
        cur_y += row_step;

        // Preview the requested size directly, even when the shell has reached
        // its width-dependent scale cap. Reserve the maximum line height so a
        // one-pixel adjustment doesn't move the controls below it.
        let sample_y = body_y + cur_y - scroll;
        let sample_fs = drawer.font_size * s;
        let sample_h = 32. * s * 1.25;
        let sample_w = 5. * 32. * s;
        let note_fs = metrics.caption.min(inner_w / 14.);
        let stacked = inner_w < sample_w + metrics.gap + 14. * note_fs;
        let note_h = note_fs * 1.35;
        let (note_x, note_y, note_w) = if stacked {
            (left_x, sample_y + sample_h, inner_w)
        } else {
            let offset = sample_w + metrics.gap;
            (
                left_x + offset,
                sample_y + (sample_h - note_h) * 0.5,
                inner_w - offset,
            )
        };
        if sample_y < clip_bottom && sample_y + sample_h > clip_top {
            ui_frame.texts.push(TextItem {
                spans: vec![],
                text: "가나다 Aa".into(),
                left: left_x,
                top: sample_y + (sample_h - sample_fs * 1.25) * 0.5,
                width: sample_w.min(inner_w),
                height: sample_h,
                font_size: sample_fs,
                color: theme.text_primary,
                bold: false,
                align: TextAlign::Left,
                clip_y: clip,
            });
        }
        if note_y < clip_bottom && note_y + note_h > clip_top {
            ui_frame.texts.push(TextItem {
                spans: vec![],
                text: lang
                    .pick("드로어 폭에 맞춰 크기 조정", "Text fits the drawer width")
                    .into(),
                left: note_x,
                top: note_y,
                width: note_w,
                height: note_h,
                font_size: note_fs,
                color: theme.text_secondary,
                bold: false,
                align: TextAlign::Left,
                clip_y: clip,
            });
        }
        cur_y += sample_h + if stacked { note_h } else { 0. } + metrics.gap;

        // Icon Theme
        let sy = body_y + cur_y - scroll;
        if row_visible(sy, btn_h) {
            draw_setting_label(
                ui_frame,
                theme,
                left_x,
                sy,
                btn_h,
                label_fs,
                lang.pick("아이콘 테마", "Icon theme"),
                clip,
            );
            let icon_btn_w = 136.0 * s * ui;
            let icon_theme_label = if theme.icon_theme.is_empty() {
                lang.pick("자동", "Auto")
            } else {
                theme.icon_theme.as_str()
            };
            ui_frame.pill_button(
                right_x - icon_btn_w,
                sy,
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
        }
        cur_y += row_step;

        // Icon Size
        let sy = body_y + cur_y - scroll;
        if row_visible(sy, btn_h) {
            draw_setting_label(
                ui_frame,
                theme,
                left_x,
                sy,
                btn_h,
                label_fs,
                lang.pick("아이콘 크기", "Icon size"),
                clip,
            );
            ui_frame.pill_button(
                right_x - step_btn_w,
                sy,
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
                top: sy + (btn_h - 11.5 * s * ui * 1.25) * 0.5,
                width: val_w,
                height: btn_h,
                font_size: 11.5 * s * ui,
                color: theme.text_primary,
                bold: true,
                align: TextAlign::Center,
                clip_y: clip,
            });
            ui_frame.pill_button(
                right_x - step_btn_w * 2.0 - val_w - 8.0 * s,
                sy,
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
        }
        cur_y += row_step;

        let sy = body_y + cur_y - scroll;
        if row_visible(sy, btn_h) {
            draw_setting_label(
                ui_frame,
                theme,
                left_x,
                sy,
                btn_h,
                label_fs,
                lang.pick("설정 파일", "Settings file"),
                clip,
            );
            let cfg_btn_w = 112.0 * s * ui;
            ui_frame.pill_button(
                right_x - cfg_btn_w,
                sy,
                cfg_btn_w,
                btn_h,
                lang.pick("comp.json 열기", "Open comp.json"),
                11.0 * s * ui,
                theme.text_accent,
                false,
                false,
                true,
                ClickAction::SettingsOpenConfig,
            );
        }
        cur_y += row_step;
    }

    draw_divider(ui_frame, &mut cur_y);

    // ── 4. Drawer & Header ──
    if draw_section_header(ui_frame, &mut cur_y, 3) {
        for &field in UiNumField::DRAWER_FIELDS {
            draw_num_row(ui_frame, &mut cur_y, field);
        }
    }

    draw_divider(ui_frame, &mut cur_y);

    // ── 5. Chat & Input ──
    if draw_section_header(ui_frame, &mut cur_y, 4) {
        for &field in UiNumField::CHAT_FIELDS {
            draw_num_row(ui_frame, &mut cur_y, field);
        }
    }

    draw_divider(ui_frame, &mut cur_y);

    // ── 6. AI Hero ──
    if draw_section_header(ui_frame, &mut cur_y, 5) {
        // Loop refresh toggle
        let sy = body_y + cur_y - scroll;
        if row_visible(sy, btn_h) {
            draw_setting_label(
                ui_frame,
                theme,
                left_x,
                sy,
                btn_h,
                label_fs,
                lang.pick("문구 순환", "Rotate greetings"),
                clip,
            );
            let loop_on = cfg.ai_hero_loop_refresh;
            let toggle_w = 88.0 * s * ui;
            ui_frame.pill_button(
                right_x - toggle_w,
                sy,
                toggle_w,
                btn_h,
                if loop_on {
                    lang.pick("켜짐", "On")
                } else {
                    lang.pick("꺼짐", "Off")
                },
                11.0 * s * ui,
                if loop_on {
                    theme.text_accent
                } else {
                    theme.text_secondary
                },
                loop_on,
                false,
                true,
                ClickAction::SettingsToggleHeroLoop,
            );
        }
        cur_y += row_step;

        // Add / Edit word input row
        let sy = body_y + cur_y - scroll;
        if row_visible(sy, btn_h) {
            let save_w = 56.0 * s * ui;
            let inp_w = (inner_w - save_w - 6.0 * s).max(100.0 * s);
            let focused_inp = drawer.settings_word_focused;
            let editing_idx = drawer.settings_word_editing;
            let inp_fill = if theme.is_light > 0.5 {
                theme.bg_base
            } else {
                theme::srgb_hex_to_linear(0x28, 0x28, 0x2C, 0.85)
            };
            ui_frame.surface(
                left_x,
                sy,
                inp_w,
                btn_h,
                ui_frame.radius_sm,
                if focused_inp { 1.5 * s } else { 1.0 * s },
                inp_fill,
                if focused_inp {
                    theme.accent
                } else {
                    theme.hairline_border
                },
                if focused_inp { 0.35 } else { 0.0 },
                0.0,
            );
            let (inp_disp, inp_col) = if drawer.settings_word_input.is_empty() {
                (
                    if focused_inp {
                        lang.pick("| 문구 입력 후 Enter...", "| Type and press Enter")
                            .to_string()
                    } else {
                        lang.pick("새 문구 입력", "New greeting").to_string()
                    },
                    theme.text_secondary,
                )
            } else if focused_inp {
                (
                    format!("{}|", drawer.settings_word_input),
                    theme.text_primary,
                )
            } else {
                (drawer.settings_word_input.clone(), theme.text_primary)
            };
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: inp_disp,
                left: left_x + 8.0 * s,
                top: sy + (btn_h - 11.0 * s * ui * 1.25) * 0.5,
                width: (inp_w - 16.0 * s).max(20.0 * s),
                height: btn_h,
                font_size: 11.0 * s * ui,
                color: inp_col,
                bold: false,
                align: TextAlign::Left,
                clip_y: clip,
            });
            ui_frame.hitbox_px(
                left_x,
                sy,
                inp_w,
                btn_h,
                ClickAction::SettingsWordFocusInput,
            );
            ui_frame.pill_button(
                right_x - save_w,
                sy,
                save_w,
                btn_h,
                if editing_idx.is_some() {
                    lang.pick("수정", "Save")
                } else {
                    lang.pick("추가", "Add")
                },
                11.0 * s * ui,
                theme.text_accent,
                true,
                false,
                true,
                ClickAction::SettingsWordSave,
            );
        }
        cur_y += row_step;

        // Existing hero words list
        for (idx, word) in cfg.ai_hero_words.iter().enumerate() {
            let sy = body_y + cur_y - scroll;
            if row_visible(sy, btn_h) {
                let del_w = 26.0 * s * ui;
                let edit_w = 42.0 * s * ui;
                let text_w = (inner_w - del_w - edit_w - 12.0 * s).max(60.0 * s);
                ui_frame.texts.push(TextItem {
                    spans: Vec::new(),
                    text: word.clone(),
                    left: left_x + 4.0 * s,
                    top: sy + (btn_h - 11.0 * s * ui * 1.25) * 0.5,
                    width: text_w,
                    height: btn_h,
                    font_size: 11.0 * s * ui,
                    color: if drawer.settings_word_editing == Some(idx) {
                        theme.text_accent
                    } else {
                        theme.text_primary
                    },
                    bold: drawer.settings_word_editing == Some(idx),
                    align: TextAlign::Left,
                    clip_y: clip,
                });
                ui_frame.pill_button(
                    right_x - del_w - edit_w - 4.0 * s,
                    sy,
                    edit_w,
                    btn_h,
                    lang.pick("편집", "Edit"),
                    10.5 * s * ui,
                    theme.text_secondary,
                    false,
                    false,
                    true,
                    ClickAction::SettingsWordEdit(idx),
                );
                ui_frame.pill_button(
                    right_x - del_w,
                    sy,
                    del_w,
                    btn_h,
                    "✕",
                    10.5 * s * ui,
                    theme.text_danger,
                    false,
                    false,
                    true,
                    ClickAction::SettingsWordDelete(idx),
                );
            }
            cur_y += row_step;
        }
    }

    draw_divider(ui_frame, &mut cur_y);

    // ── 7. Custom Colors ──
    if draw_section_header(ui_frame, &mut cur_y, 6) {
        for &field in UiColorField::THEME_FIELDS {
            draw_color_row(ui_frame, &mut cur_y, field);
        }
    }

    draw_divider(ui_frame, &mut cur_y);

    // ── 8. Keymap ──
    if draw_section_header(ui_frame, &mut cur_y, 7) {
        for &field in UiNumField::KEYMAP_FIELDS {
            draw_num_row(ui_frame, &mut cur_y, field);
        }
        for &field in UiColorField::KEYMAP_FIELDS {
            draw_color_row(ui_frame, &mut cur_y, field);
        }
    }

    draw_divider(ui_frame, &mut cur_y);

    // ── 9. System Layout ──
    if draw_section_header(ui_frame, &mut cur_y, 8) {
        for &field in UiNumField::SYSTEM_FIELDS {
            draw_num_row(ui_frame, &mut cur_y, field);
        }
    }

    draw_divider(ui_frame, &mut cur_y);

    // ── 10. Window & Compositor (neuzot-comp via ~/.config/neuzot/comp.json) ──
    if draw_section_header(ui_frame, &mut cur_y, 9) {
        let comp = &theme_state.comp_settings;

        // Row: Window Decoration (SSD Borderless / CSD Titlebar / Auto)
        let sy = body_y + cur_y - scroll;
        if row_visible(sy, btn_h) {
            draw_setting_label(
                ui_frame,
                theme,
                left_x,
                sy,
                btn_h,
                label_fs,
                lang.pick("제목 표시줄", "Title bar"),
                clip,
            );
            let deco_w = 132.0 * s * ui;
            let deco_label = match comp.decoration_mode {
                neuzot_proto::WindowDecorationMode::ServerSide => {
                    lang.pick("테두리 없음", "Borderless")
                }
                neuzot_proto::WindowDecorationMode::ClientSide => {
                    lang.pick("앱에서 표시", "App title bar")
                }
                neuzot_proto::WindowDecorationMode::Auto => lang.pick("자동", "Auto"),
            };
            ui_frame.pill_button(
                right_x - deco_w,
                sy,
                deco_w,
                btn_h,
                deco_label,
                11.0 * s * ui,
                theme.text_primary,
                true,
                false,
                true,
                ClickAction::SettingsCompCycleDecoration,
            );
        }
        cur_y += row_step;

        // Row: Default Tiling Layout
        let sy = body_y + cur_y - scroll;
        if row_visible(sy, btn_h) {
            draw_setting_label(
                ui_frame,
                theme,
                left_x,
                sy,
                btn_h,
                label_fs,
                lang.pick("창 배치", "Layout"),
                clip,
            );
            let lay_w = 112.0 * s * ui;
            let lay_label = match comp.default_layout {
                neuzot_proto::CompLayoutMode::Floating => lang.pick("자유 배치", "Floating"),
                neuzot_proto::CompLayoutMode::CenterTile => lang.pick("중앙 타일", "Center tile"),
                neuzot_proto::CompLayoutMode::Tile => lang.pick("타일", "Tile"),
                neuzot_proto::CompLayoutMode::Scroller => lang.pick("스크롤", "Scroll"),
            };
            ui_frame.pill_button(
                right_x - lay_w,
                sy,
                lay_w,
                btn_h,
                lay_label,
                11.0 * s * ui,
                theme.text_primary,
                false,
                false,
                true,
                ClickAction::SettingsCompCycleLayout,
            );
        }
        cur_y += row_step;

        // Row: Window Gaps (- / Npx / +)
        let sy = body_y + cur_y - scroll;
        if row_visible(sy, btn_h) {
            draw_setting_label(
                ui_frame,
                theme,
                left_x,
                sy,
                btn_h,
                label_fs,
                lang.pick("창 간격", "Window gaps"),
                clip,
            );
            let plus_x = right_x - step_btn_w;
            let val_x = plus_x - val_w - 4.0 * s;
            let minus_x = val_x - step_btn_w - 4.0 * s;
            ui_frame.pill_button(
                plus_x,
                sy,
                step_btn_w,
                btn_h,
                "+",
                12.0 * s * ui,
                theme.text_primary,
                false,
                false,
                true,
                ClickAction::SettingsCompGapStep(2),
            );
            ui_frame.texts.push(TextItem {
                spans: Vec::new(),
                text: format!("{}px", comp.gap_inner),
                left: val_x,
                top: sy + (btn_h - label_fs * 1.25) * 0.5,
                width: val_w,
                height: btn_h,
                font_size: label_fs,
                color: theme.text_secondary,
                bold: false,
                align: TextAlign::Center,
                clip_y: clip,
            });
            ui_frame.pill_button(
                minus_x,
                sy,
                step_btn_w,
                btn_h,
                "-",
                12.0 * s * ui,
                theme.text_primary,
                false,
                false,
                true,
                ClickAction::SettingsCompGapStep(-2),
            );
        }
        cur_y += row_step;

        // Row: Background Blur
        let sy = body_y + cur_y - scroll;
        if row_visible(sy, btn_h) {
            draw_setting_label(
                ui_frame,
                theme,
                left_x,
                sy,
                btn_h,
                label_fs,
                lang.pick("배경 흐림", "Background blur"),
                clip,
            );
            let blur_w = 72.0 * s * ui;
            let blur_label = if comp.blur_enabled {
                lang.pick("켜짐", "On")
            } else {
                lang.pick("꺼짐", "Off")
            };
            ui_frame.pill_button(
                right_x - blur_w,
                sy,
                blur_w,
                btn_h,
                blur_label,
                11.0 * s * ui,
                theme.text_primary,
                comp.blur_enabled,
                false,
                true,
                ClickAction::SettingsCompToggleBlur,
            );
        }
        cur_y += row_step;
    }

    let content_h = cur_y + pad;
    kbd.term_max_scroll = (content_h - body_h).max(0.0);
    if kbd.term_scroll > kbd.term_max_scroll {
        kbd.term_scroll = kbd.term_max_scroll;
    }

    if kbd.term_max_scroll > 1.0 {
        let total = content_h.max(1.0) as usize;
        let visible = body_h.max(1.0) as usize;
        let offset = kbd.term_scroll as usize;
        ui_frame.scroll_indicator(
            body_x + avail_w + (6.0 * s),
            body_y,
            body_h,
            ScrollBar::new(
                ScrollTarget::System(kbd.system_tab),
                total.saturating_sub(visible),
                visible,
                offset,
            ),
        );
    }
}

fn draw_graphic_panel(
    ui_frame: &mut UiFrame<'_>,
    theme: &theme::Theme,
    kbd: &mut crate::state::kbd_state::KbdState,
    s: f32,
    ui: f32,
    [body_x, body_y, avail_w, body_h]: [f32; 4],
    lang: UiLanguage,
) {
    let pad = 8.0 * s;
    let x = body_x + pad;
    let w = (avail_w - pad * 2.0).max(160.0 * s);
    let title_fs = 12.5 * s * ui;
    let row_fs = 11.5 * s * ui;
    let btn_h = (28.0 * s * ui).max(24.0 * s);
    let clip = Some([body_y, body_y + body_h]);
    let mut y = body_y + pad - kbd.term_scroll;

    let push = |ui_frame: &mut UiFrame<'_>,
                text: String,
                left: f32,
                top: f32,
                width: f32,
                height: f32,
                fs: f32,
                color: glyphon::Color,
                bold: bool| {
        ui_frame.texts.push(TextItem {
            spans: Vec::new(),
            text,
            left,
            top,
            width,
            height,
            font_size: fs,
            color,
            bold,
            align: TextAlign::Left,
            clip_y: clip,
        });
    };

    push(
        ui_frame,
        lang.pick("그래픽과 셰이더", "Graphics and shaders")
            .to_string(),
        x,
        y,
        w,
        22.0 * s * ui,
        title_fs,
        theme.text_primary,
        true,
    );
    y += 28.0 * s * ui;

    // Keep long backend names readable in the narrow sidebar layout.
    let rows = [
        (
            lang.pick("컴포지터", "Compositor"),
            ["neuzot-comp".to_string(), "Smithay GLES2".to_string()],
        ),
        (
            lang.pick("UI 도구", "UI toolkit"),
            [
                "neuzot-ui".to_string(),
                "wgpu / Vulkan + glyphon".to_string(),
            ],
        ),
        (
            lang.pick("후처리", "Post-processing"),
            [
                "Dual Kawase Blur".to_string(),
                lang.pick("전역 셰이더 지원 예정", "Global shaders coming soon")
                    .to_string(),
            ],
        ),
    ];

    for (label, values) in rows {
        for (index, line) in [label.to_string(), values[0].clone(), values[1].clone()]
            .into_iter()
            .enumerate()
        {
            push(
                ui_frame,
                line,
                x,
                y,
                w,
                20.0 * s * ui,
                row_fs,
                if index == 0 {
                    theme.text_primary
                } else {
                    theme.text_secondary
                },
                index == 0,
            );
            y += 20.0 * s * ui;
        }
        y += pad;
    }

    // Wallpaper section
    y += 4.0 * s;
    ui_frame.surface(
        x,
        y,
        w,
        1.0 * s,
        0.0,
        0.0,
        if theme.is_light > 0.5 {
            [0.0, 0.0, 0.0, 0.08]
        } else {
            [1.0, 1.0, 1.0, 0.08]
        },
        [0.0; 4],
        0.0,
        0.0,
    );
    y += 10.0 * s;
    push(
        ui_frame,
        lang.pick("배경화면", "Wallpaper").to_string(),
        x,
        y,
        w,
        20.0 * s * ui,
        title_fs,
        theme.text_primary,
        true,
    );
    y += 24.0 * s * ui;

    let current = if kbd.wallpaper_current.is_empty() {
        lang.pick("(기본 배경)", "(default)").to_string()
    } else {
        kbd.wallpaper_current.clone()
    };
    push(
        ui_frame,
        lang.pick("현재", "Current").to_string(),
        x,
        y,
        w,
        18.0 * s * ui,
        row_fs,
        theme.text_secondary,
        false,
    );
    y += 18.0 * s * ui;
    push(
        ui_frame,
        current,
        x,
        y,
        w,
        20.0 * s * ui,
        row_fs,
        theme.text_primary,
        false,
    );
    y += 26.0 * s * ui;

    let apply_w = (32.0 * s * ui).min(w * 0.32).max(56.0 * s);
    let folder_w = apply_w;
    let refresh_w = apply_w;
    let input_w = (w - apply_w - folder_w - refresh_w - 12.0 * s).max(80.0 * s);
    let focused = kbd.wallpaper_focused;
    let inp_fill = if theme.is_light > 0.5 {
        theme.bg_base
    } else {
        theme::srgb_hex_to_linear(0x28, 0x28, 0x2C, 0.85)
    };
    ui_frame.surface(
        x,
        y,
        input_w,
        btn_h,
        ui_frame.radius_sm,
        if focused { 1.5 * s } else { 1.0 * s },
        inp_fill,
        if focused {
            theme.accent
        } else {
            theme.hairline_border
        },
        if focused { 0.35 } else { 0.0 },
        0.0,
    );
    let (disp, col) = if kbd.wallpaper_path_input.is_empty() {
        (
            lang.pick(
                "경로 입력 (~/Pictures/wallpapers/...)",
                "Path (~/Pictures/wallpapers/...)",
            )
            .to_string(),
            theme.text_secondary,
        )
    } else if focused {
        (format!("{}|", kbd.wallpaper_path_input), theme.text_primary)
    } else {
        (kbd.wallpaper_path_input.clone(), theme.text_primary)
    };
    push(
        ui_frame,
        disp,
        x + 8.0 * s,
        y + (btn_h - row_fs * 1.25) * 0.5,
        (input_w - 16.0 * s).max(20.0 * s),
        btn_h,
        row_fs,
        col,
        false,
    );
    ui_frame.hitbox_px(
        x,
        y,
        input_w,
        btn_h,
        ClickAction::SettingsWallpaperFocusInput,
    );
    ui_frame.pill_button(
        x + input_w + 4.0 * s,
        y,
        apply_w,
        btn_h,
        lang.pick("적용", "Apply"),
        row_fs,
        theme.text_accent,
        false,
        false,
        true,
        ClickAction::SettingsWallpaperApply,
    );
    ui_frame.pill_button(
        x + input_w + 8.0 * s + apply_w,
        y,
        folder_w,
        btn_h,
        lang.pick("폴더 지정", "Folder"),
        row_fs,
        theme.text_accent,
        false,
        false,
        true,
        ClickAction::SettingsWallpaperPickFolder,
    );
    ui_frame.pill_button(
        x + input_w + 12.0 * s + apply_w + folder_w,
        y,
        refresh_w,
        btn_h,
        lang.pick("새로고침", "Refresh"),
        row_fs,
        theme.text_primary,
        false,
        false,
        true,
        ClickAction::SettingsWallpaperRefresh,
    );
    y += btn_h + 10.0 * s;

    push(
        ui_frame,
        lang.pick(
            "목록 (~/Pictures/wallpapers)",
            "List (~/Pictures/wallpapers)",
        )
        .to_string(),
        x,
        y,
        w,
        18.0 * s * ui,
        row_fs,
        theme.text_secondary,
        false,
    );
    y += 22.0 * s * ui;

    if kbd.wallpapers.is_empty() {
        push(
            ui_frame,
            lang.pick(
                "이미지 없음 (.jpg/.png/.webp/.gif)",
                "No images (.jpg/.png/.webp/.gif)",
            )
            .to_string(),
            x,
            y,
            w,
            20.0 * s * ui,
            row_fs,
            theme.text_secondary,
            false,
        );
        y += 24.0 * s * ui;
    } else {
        let row_h = (24.0 * s * ui).max(22.0 * s);
        for (i, path) in kbd.wallpapers.iter().enumerate() {
            let name = std::path::Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(path.as_str());
            let selected = !kbd.wallpaper_current.is_empty() && kbd.wallpaper_current == *path;
            let row_y = y;
            ui_frame.menu_highlight(
                [x, row_y, w, row_h],
                ClickAction::SettingsWallpaperPick(i),
                selected,
                false,
                1.0,
            );
            if selected {
                ui_frame.lucide_icon(
                    "check",
                    theme.text_accent,
                    x + 4.0 * s,
                    row_y + (row_h - 14.0 * s) * 0.5,
                    14.0 * s,
                );
            }
            push(
                ui_frame,
                name.to_string(),
                x + 22.0 * s,
                row_y + (row_h - row_fs * 1.25) * 0.5,
                (w - 26.0 * s).max(20.0 * s),
                row_h,
                row_fs,
                if selected {
                    theme.text_accent
                } else {
                    theme.text_primary
                },
                selected,
            );
            ui_frame.hitbox_px(x, row_y, w, row_h, ClickAction::SettingsWallpaperPick(i));
            y += row_h + 2.0 * s;
        }
    }

    let content_h = (y - (body_y + pad - kbd.term_scroll)) + pad;
    kbd.term_max_scroll = (content_h - body_h).max(0.0);
    if kbd.term_scroll > kbd.term_max_scroll {
        kbd.term_scroll = kbd.term_max_scroll;
    }

    if kbd.term_max_scroll > 1.0 {
        let total = content_h.max(1.0) as usize;
        let visible = body_h.max(1.0) as usize;
        let offset = kbd.term_scroll as usize;
        ui_frame.scroll_indicator(
            body_x + avail_w + (6.0 * s),
            body_y,
            body_h,
            ScrollBar::new(
                ScrollTarget::System(kbd.system_tab),
                total.saturating_sub(visible),
                visible,
                offset,
            ),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_setting_label(
    ui_frame: &mut UiFrame<'_>,
    theme: &theme::Theme,
    x: f32,
    y: f32,
    h: f32,
    fs: f32,
    text: &str,
    clip_y: Option<[f32; 2]>,
) {
    ui_frame.texts.push(TextItem {
        spans: Vec::new(),
        text: text.to_string(),
        left: x,
        top: y + (h - fs * 1.25) * 0.5,
        width: 160.0 * ui_frame.scale,
        height: h,
        font_size: fs,
        color: theme.text_primary,
        bold: false,
        align: TextAlign::Left,
        clip_y,
    });
}
