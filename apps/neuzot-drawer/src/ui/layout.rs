use crate::renderer::{CapsuleInstance, IconItem, TextAlign, TextItem};
use crate::state::{DomainState, TabId};
use crate::theme;
use crate::ui::tabs::{TabDrawCtx, draw_tab_body};
use crate::ui::{ButtonStyle, ClickAction, HitBox, TextMeasurer, UiFrame, modals};

pub(crate) struct DrawerScene {
    pub capsules: Vec<CapsuleInstance>,
    pub icons: Vec<IconItem>,
    pub texts: Vec<TextItem>,
    pub overlay_capsules: Vec<CapsuleInstance>,
    pub overlay_icons: Vec<IconItem>,
    pub overlay_texts: Vec<TextItem>,
    pub hitboxes: Vec<HitBox>,
    pub desired_ime_rect: Option<[f32; 4]>,
}

/// Builds the full drawer frame (background + header + 4-tab bar + active tab + modals)
/// without depending on Wayland or wgpu handles.
pub(crate) fn build_drawer_scene(
    domain: &mut DomainState,
    ime_preedit: &str,
    measurer: &mut dyn TextMeasurer,
) -> DrawerScene {
    let s = domain.drawer.scale.max(1) as f32;
    let width_ui_cap = if domain.drawer.width < 560 {
        1.15
    } else if domain.drawer.width < 760 {
        1.45
    } else {
        1.8
    };
    let ui = (domain.drawer.font_size / 13.0).clamp(0.8, width_ui_cap);
    let w = (domain.drawer.width as f32) * s;
    let h = (domain.drawer.height as f32) * s;
    let inner_pad = domain.theme.ui_config.inner_pad.clamp(4.0, 48.0) * s;

    let panel_x = 0.0;
    let panel_y = 0.0;
    let panel_w = w.max(200.0 * s);
    let panel_h = h.max(200.0 * s);

    let mut capsules = Vec::new();
    let mut icons: Vec<IconItem> = Vec::new();
    let mut texts = Vec::new();
    let mut overlay_capsules = Vec::new();
    let mut overlay_icons: Vec<IconItem> = Vec::new();
    let mut overlay_texts = Vec::new();
    let mut hitboxes = Vec::new();

    // 1. 메인 Liquid Glass 드로어 배경 패널
    let mut base_bg = domain.theme.theme.bg_base;
    if domain.theme.theme.is_light < 0.5 || domain.theme.ui_config.colors.use_custom_colors {
        let unfocused_a = domain.theme.ui_config.drawer_bg_alpha.clamp(0.0, 1.0);
        let focused_a = (unfocused_a + 0.36).clamp(0.88, 0.96);
        let f = domain.drawer.anim_focus_t.clamp(0.0, 1.0);
        base_bg[3] = unfocused_a + (focused_a - unfocused_a) * f;
        if domain.theme.theme.is_light < 0.5 {
            base_bg[0] *= 1.0 - 0.55 * f;
            base_bg[1] *= 1.0 - 0.55 * f;
            base_bg[2] *= 1.0 - 0.55 * f;
        }
    }
    capsules.push(CapsuleInstance {
        rect: [panel_x, panel_y, panel_w, panel_h],
        params: [0.0, 0.0, -1.0, 0.0],
        bg_color: base_bg,
        border_color: domain.theme.theme.hairline_border,
        accent_color: domain.theme.theme.accent,
    });
    // 드로어 안쪽 유리 림 하이라이트 (인접 창과의 미세한 깊이 분리)
    let rim_col = if domain.theme.theme.is_light > 0.5 {
        [0.0, 0.0, 0.0, 0.10]
    } else {
        [1.0, 1.0, 1.0, 0.14]
    };
    let rim_x = match domain.drawer.side {
        crate::state::drawer::DrawerSide::Right => panel_x,
        crate::state::drawer::DrawerSide::Left => panel_x + panel_w - 1.0 * s,
    };
    capsules.push(CapsuleInstance {
        rect: [rim_x, panel_y, 1.0 * s, panel_h],
        params: [0.0, 0.0, 0.0, 0.0],
        bg_color: rim_col,
        border_color: [0.0, 0.0, 0.0, 0.0],
        accent_color: domain.theme.theme.accent,
    });

    let pill_fs = domain.theme.ui_config.pill_font_size.clamp(9.0, 24.0) * s * ui;

    // 2. 상단 헤더
    let header_y = panel_y + inner_pad;
    let header_h = domain.theme.ui_config.header_h.clamp(26.0, 48.0) * s * ui;

    let mut desired_ime_rect: Option<[f32; 4]> = None;
    domain.drawer.output_text_boxes.clear();
    if matches!(domain.drawer.active_tab, TabId::Term | TabId::System) {
        domain.drawer.active_input_box = None;
    }

    let mut ui_frame = UiFrame::new(s, &domain.theme.theme, domain.drawer.hovered_action)
        .with_hover_t(domain.drawer.anim_hover_t);

    // 좌측 상단 햄버거 메뉴 버튼 (Lucide menu.svg)
    let menu_btn_w = header_h;
    let menu_btn_x = panel_x + inner_pad;
    let menu_icon_sz = (header_h * 0.52).clamp(14.0 * s, 22.0 * s);
    let menu_hover_f = ui_frame.hover_factor(ClickAction::ToggleMenu, domain.drawer.menu_open);
    let menu_bg = if domain.drawer.menu_open {
        domain.theme.theme.bg_surface_high
    } else {
        [0.0, 0.0, 0.0, 0.0]
    };
    ui_frame.surface(
        menu_btn_x,
        header_y,
        menu_btn_w,
        header_h,
        ui_frame.radius_sm,
        0.0,
        menu_bg,
        domain.theme.theme.hairline_border,
        if domain.drawer.menu_open { 0.35 } else { 0.0 },
        menu_hover_f,
    );
    ui_frame.lucide_icon(
        "menu",
        domain.theme.theme.text_primary,
        menu_btn_x + (menu_btn_w - menu_icon_sz) * 0.5,
        header_y + (header_h - menu_icon_sz) * 0.5,
        menu_icon_sz,
    );
    ui_frame.hitbox_px(
        menu_btn_x,
        header_y,
        menu_btn_w,
        header_h,
        ClickAction::ToggleMenu,
    );

    // 우측 상단 드로어 좌/우 위치 전환 아이콘 버튼 (Lucide panel-left / panel-right)
    let side_btn_w = header_h;
    let focus_x = panel_x + panel_w - inner_pad - side_btn_w;
    let side_icon = match domain.drawer.side {
        crate::state::drawer::DrawerSide::Right => "panel-left",
        crate::state::drawer::DrawerSide::Left => "panel-right",
    };
    let side_hov = ui_frame.hover_factor(ClickAction::ToggleDrawerSide, false);
    let side_fg = if domain.drawer.hovered_action == Some(ClickAction::ToggleDrawerSide) {
        domain.theme.theme.text_primary
    } else {
        domain.theme.theme.text_secondary
    };
    ui_frame.surface(
        focus_x,
        header_y,
        side_btn_w,
        header_h,
        ui_frame.radius_sm,
        0.0,
        [0.0, 0.0, 0.0, 0.0],
        domain.theme.theme.hairline_border,
        0.0,
        side_hov,
    );
    let side_icon_sz = (header_h * 0.50).clamp(14.0 * s, 21.0 * s);
    ui_frame.lucide_icon(
        side_icon,
        side_fg,
        focus_x + (side_btn_w - side_icon_sz) * 0.5,
        header_y + (header_h - side_icon_sz) * 0.5,
        side_icon_sz,
    );
    ui_frame.hitbox_px(
        focus_x,
        header_y,
        side_btn_w,
        header_h,
        ClickAction::ToggleDrawerSide,
    );

    // 상태 칩과 시스템 액션 사이 세로 구분선
    let sep_h = (header_h * 0.44).max(10.0 * s);
    let sep_x = focus_x - (6.0 * s);
    ui_frame.surface(
        sep_x,
        header_y + (header_h - sep_h) * 0.5,
        1.0 * s,
        sep_h,
        0.0,
        0.0,
        domain.theme.theme.hairline_border,
        domain.theme.theme.hairline_border,
        0.0,
        0.0,
    );

    // 워크스페이스 태그 & 레이아웃 상태 칩
    let chip_h = (header_h * 0.78).max(20.0 * s);
    let chip_y = header_y + (header_h - chip_h) * 0.5;
    let chip_r = (6.0 * s).min(chip_h * 0.5);
    let badge_fs = (pill_fs * 0.92).max(10.0 * s);
    let layout_label = domain.mango.layout.as_str();
    let layout_w = (30.0 * ui).clamp(26.0, 48.0) * s;
    let layout_x = sep_x - (8.0 * s) - layout_w;
    ui_frame.button_styled(
        ButtonStyle::Subtle,
        layout_x,
        chip_y,
        layout_w,
        chip_h,
        chip_r,
        layout_label,
        badge_fs,
        domain.theme.theme.text_secondary,
        false,
        false,
        true,
        ClickAction::CycleLayout,
    );

    let tag_label = format!("T{}", domain.mango.active_tag);
    let tag_w = (34.0 * ui).clamp(28.0, 52.0) * s;
    let tag_x = layout_x - (6.0 * s) - tag_w;
    ui_frame.button_styled(
        ButtonStyle::Subtle,
        tag_x,
        chip_y,
        tag_w,
        chip_h,
        chip_r,
        &tag_label,
        badge_fs,
        domain.theme.theme.text_primary,
        false,
        false,
        true,
        ClickAction::CycleTag,
    );

    capsules.extend(ui_frame.capsules.drain(..));
    icons.extend(ui_frame.icons.drain(..));
    texts.extend(ui_frame.texts.drain(..));
    hitboxes.extend(ui_frame.hitboxes.drain(..));

    // 3. 상단 탭 바
    let tabs_y = header_y + header_h + (domain.theme.ui_config.tabs_gap.clamp(4.0, 32.0) * s);
    let tabs_h = domain.theme.ui_config.tabs_h.clamp(28.0, 44.0) * s * ui;
    let avail_w = panel_w - inner_pad * 2.0;
    let tab_w = panel_w / (TabId::ALL.len() as f32);
    let tab_bar_bg = if domain.theme.theme.is_light > 0.5 {
        domain.theme.theme.bg_elevated
    } else {
        theme::srgb_hex_to_linear(0x1E, 0x1E, 0x1E, 0.78)
    };
    let tab_active_bg = if domain.theme.theme.is_light > 0.5 {
        domain.theme.theme.bg_surface_high
    } else {
        theme::srgb_hex_to_linear(0x26, 0x26, 0x26, 0.92)
    };

    ui_frame.surface(
        panel_x,
        tabs_y,
        panel_w,
        tabs_h,
        0.0,
        0.0,
        tab_bar_bg,
        domain.theme.theme.hairline_border,
        0.0,
        0.0,
    );

    let active_x = panel_x + domain.drawer.anim_tab_pos * tab_w;
    ui_frame.surface(
        active_x,
        tabs_y,
        tab_w,
        tabs_h,
        0.0,
        0.0,
        tab_active_bg,
        domain.theme.theme.hairline_border,
        0.0,
        0.0,
    );

    ui_frame.surface(
        panel_x,
        tabs_y + tabs_h - 1.0 * s,
        panel_w,
        1.0 * s,
        0.0,
        0.0,
        domain.theme.theme.hairline_border,
        domain.theme.theme.hairline_border,
        0.0,
        0.0,
    );

    // 활성 탭 슬라이딩 액센트 인디케이터 바
    let ind_inset = (12.0 * s).min(tab_w * 0.22);
    let ind_h = (2.0 * s).max(2.0);
    let ind_col = [
        domain.theme.theme.accent[0],
        domain.theme.theme.accent[1],
        domain.theme.theme.accent[2],
        0.95,
    ];
    ui_frame.surface(
        active_x + ind_inset,
        tabs_y + tabs_h - ind_h,
        (tab_w - ind_inset * 2.0).max(16.0 * s),
        ind_h,
        ind_h * 0.5,
        0.0,
        ind_col,
        ind_col,
        0.0,
        0.0,
    );

    let tab_fs = domain.theme.ui_config.tab_font_size.clamp(11.0, 20.0) * s * ui;
    for tab in TabId::ALL {
        let i = tab.index();
        let tx = panel_x + (i as f32) * tab_w;
        let is_active = domain.drawer.active_tab == tab;
        let action = ClickAction::SelectTab(i);
        let hover_f = ui_frame.hover_factor(action, false);

        if !is_active && hover_f > 0.01 {
            ui_frame.surface(
                tx,
                tabs_y,
                tab_w,
                tabs_h,
                0.0,
                0.0,
                tab_bar_bg,
                domain.theme.theme.hairline_border,
                0.0,
                hover_f,
            );
        }
        texts.push(TextItem {
            spans: Vec::new(),
            text: tab.label().to_string(),
            left: tx,
            top: tabs_y + (tabs_h - tab_fs * 1.25) * 0.5,
            width: tab_w,
            height: tabs_h,
            font_size: tab_fs,
            color: if is_active {
                domain.theme.theme.text_accent
            } else {
                domain.theme.theme.text_secondary
            },
            bold: is_active,
            align: TextAlign::Center,
            clip_y: None,
        });
        ui_frame.hitbox_px(tx, tabs_y, tab_w, tabs_h, action);
    }
    capsules.extend(ui_frame.capsules.drain(..));
    icons.extend(ui_frame.icons.drain(..));
    texts.extend(ui_frame.texts.drain(..));
    hitboxes.extend(ui_frame.hitboxes.drain(..));

    // 4. 탭 본문 (Fade Slide Tabs: 탭 전환 시 스프링 방향에 맞춰 부드럽게 슬라이드)
    let body_y = tabs_y + tabs_h + (domain.theme.ui_config.body_gap.clamp(0.0, 48.0) * s);
    let tab_slide_px = ((domain.drawer.active_tab.index() as f32) - domain.drawer.anim_tab_pos)
        .clamp(-1.0, 1.0)
        * 18.0
        * s;
    let body_x = panel_x + inner_pad + tab_slide_px;
    let body_h = (panel_y + panel_h - inner_pad - body_y).max(120.0 * s);
    let mut glass_card_bg = domain.theme.theme.bg_chat_olive;
    if domain.theme.theme.is_light < 0.5 || domain.theme.ui_config.colors.use_custom_colors {
        glass_card_bg[3] = domain.theme.ui_config.input_bg_alpha.clamp(0.0, 1.0);
    }
    let focused = domain.drawer.drawer_focused;
    let cursor_vis = domain.drawer.cursor_visible;
    let cursor_bar_col = if domain.theme.theme.is_light > 0.5 {
        theme::srgb_hex_to_linear(0x1C, 0x1C, 0x1E, 0.92)
    } else {
        theme::srgb_hex_to_linear(0xEB, 0xDB, 0xB2, 0.92)
    };
    let sel_bg_col = if domain.theme.theme.is_light > 0.5 {
        theme::srgb_hex_to_linear(0x5B, 0x7A, 0x67, 0.22)
    } else {
        theme::srgb_hex_to_linear(0xEB, 0xDB, 0xB2, 0.16)
    };

    drop(ui_frame);
    draw_tab_body(
        domain,
        TabDrawCtx {
            s,
            ui,
            panel_w,
            panel_h,
            avail_w,
            body_x,
            body_y,
            body_h,
            glass_card_bg,
            focused,
            cursor_vis,
            cursor_bar_col,
            sel_bg_col,
            ime_preedit,
            capsules: &mut capsules,
            icons: &mut icons,
            texts: &mut texts,
            overlay_capsules: &mut overlay_capsules,
            overlay_icons: &mut overlay_icons,
            overlay_texts: &mut overlay_texts,
            hitboxes: &mut hitboxes,
            measurer,
            desired_ime_rect: &mut desired_ime_rect,
        },
    );

    if domain.drawer.info_modal_open || domain.drawer.settings_modal_open {
        hitboxes.clear();
        overlay_capsules.push(CapsuleInstance {
            rect: [panel_x, panel_y, panel_w, panel_h],
            params: [0.0, 0.0, 0.0, 0.0],
            bg_color: [0.0, 0.0, 0.0, 0.42],
            border_color: [0.0, 0.0, 0.0, 0.0],
            accent_color: domain.theme.theme.accent,
        });
    }

    modals::draw_modals_and_menu(
        domain,
        s,
        ui,
        panel_x,
        panel_w,
        panel_h,
        inner_pad,
        header_y,
        header_h,
        body_y,
        &mut overlay_capsules,
        &mut overlay_icons,
        &mut overlay_texts,
        &mut hitboxes,
    );

    DrawerScene {
        capsules,
        icons,
        texts,
        overlay_capsules,
        overlay_icons,
        overlay_texts,
        hitboxes,
        desired_ime_rect,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mango_ipc::MangoState;
    use crate::renderer::TextSpan;
    use crate::services::qmk_service::KbdKeymapData;
    use crate::state::{
        ai_state::AiState, apps_state::AppsState, drawer::DrawerWindowState, kbd_state::KbdState,
        theme_state::ThemeState, translate_state::TranslateState,
    };
    use crate::theme::{Theme, ThemeMode};
    use crate::tr_popup::PopupTranslateConfig;
    use crate::config::UiConfig;
    use crate::ui::cheatsheet;

    struct StubTextMeasurer;

    impl TextMeasurer for StubTextMeasurer {
        fn measure_cursor_offset(
            &mut self,
            text: &str,
            byte_pos: usize,
            _max_w: f32,
            _max_h: f32,
            font_size: f32,
        ) -> (f32, f32) {
            let clamped = byte_pos.min(text.len());
            ((clamped as f32) * font_size * 0.5, 0.0)
        }

        fn measure_selection_range_rects(
            &mut self,
            _text: &str,
            _max_w: f32,
            _max_h: f32,
            font_size: f32,
            _start: usize,
            _end: usize,
        ) -> Vec<[f32; 4]> {
            vec![[0.0, 0.0, font_size * 2.0, font_size * 1.2]]
        }

        fn measure_wrapped_line_count(&mut self, text: &str, _max_w: f32, _font_size: f32) -> usize {
            text.lines().count().max(1)
        }

        fn measure_rich_text_height(
            &mut self,
            spans: &[TextSpan],
            _max_w: f32,
            font_size: f32,
            line_mult: f32,
        ) -> f32 {
            let lines: usize = spans
                .iter()
                .map(|sp| sp.text.lines().count().max(1))
                .sum::<usize>()
                .max(1);
            (lines as f32) * font_size * line_mult
        }

        fn clear_icon_cache(&mut self) {}
    }

    fn test_domain() -> DomainState {
        DomainState {
            drawer: DrawerWindowState::new(20.0, 440, 0),
            theme: ThemeState {
                theme: Theme::from_mode(ThemeMode::Dark),
                accent_override: None,
                system_color_scheme_dark: true,
                ui_config: UiConfig::default(),
                comp_settings: neuzot_proto::CompSettings::default(),
                ui_config_mtime: None,
                colors_css_mtime: None,
                last_hot_reload: std::time::Instant::now(),
            },
            mango: MangoState::default(),
            ai: AiState::new("gemini".into()),
            translate: TranslateState::new(vec![], vec![], PopupTranslateConfig::default()),
            apps: AppsState::new(vec![]),
            locus: crate::state::locus_state::LocusState::new(),
            control: crate::state::control_state::ControlState::new(),
            kbd: KbdState::new(KbdKeymapData::default(), "keyboard-us".into()),
        }
    }

    #[test]
    fn ai_output_selection_emits_highlight_capsules() {
        use crate::services::ai_backend::ChatMessage;
        use crate::state::drawer::OutputSelection;

        let mut domain = test_domain();
        domain.drawer.active_tab = TabId::Ai;
        domain.ai.messages.push(ChatMessage {
            is_user: true,
            content: "hello".into(),
        });
        domain.ai.messages.push(ChatMessage {
            is_user: false,
            content: "line one\n\nline two".into(),
        });
        let mut measurer = StubTextMeasurer;

        // First pass registers the rendered output text boxes.
        let _ = build_drawer_scene(&mut domain, "", &mut measurer);
        let Some(first) = domain.drawer.output_text_boxes.first().cloned() else {
            panic!("AI output produced no text boxes");
        };

        // Select the first box end-to-end, then redraw.
        domain.drawer.output_sel = Some(OutputSelection {
            anchor_box: first.card_idx,
            anchor_byte: 0,
            focus_box: first.card_idx,
            focus_byte: first.text.len().max(1),
        });
        let scene = build_drawer_scene(&mut domain, "", &mut measurer);

        let accent = domain.theme.theme.accent;
        let is_accent_highlight = |c: &crate::renderer::CapsuleInstance| {
            c.bg_color[3] > 0.0
                && (c.bg_color[0] - accent[0]).abs() < 1e-3
                && (c.bg_color[1] - accent[1]).abs() < 1e-3
                && (c.bg_color[2] - accent[2]).abs() < 1e-3
        };
        assert!(
            scene.capsules.iter().any(is_accent_highlight),
            "selection over box {} produced no highlight capsule",
            first.card_idx
        );
    }

    #[test]
    fn drawer_scene_builds_all_tabs_and_modals_headlessly() {
        let mut domain = test_domain();
        let mut measurer = StubTextMeasurer;

        for tab in TabId::ALL {
            domain.drawer.active_tab = tab;
            let scene = build_drawer_scene(&mut domain, "", &mut measurer);
            assert!(scene.hitboxes.iter().any(|h| h.action == ClickAction::ToggleMenu));
            assert!(scene.hitboxes.iter().any(|h| h.action == ClickAction::SelectTab(0)));
            assert!(scene.hitboxes.iter().any(|h| h.action == ClickAction::SelectTab(3)));
            assert!(!scene.capsules.is_empty());
        }

        // Settings modal masks background hitboxes and renders into overlay pass
        domain.drawer.settings_modal_open = true;
        let modal_scene = build_drawer_scene(&mut domain, "", &mut measurer);
        assert!(modal_scene
            .hitboxes
            .iter()
            .any(|h| h.action == ClickAction::CloseSettingsModal));
        assert!(!modal_scene
            .hitboxes
            .iter()
            .any(|h| h.action == ClickAction::SelectTab(0)));
        assert!(!modal_scene.overlay_capsules.is_empty());
        assert!(!modal_scene.overlay_texts.is_empty());

        // AI model popover renders into overlay pass with Lucide check icon
        domain.drawer.settings_modal_open = false;
        domain.drawer.active_tab = TabId::Ai;
        domain.ai.model_menu_open = true;
        let pop_scene = build_drawer_scene(&mut domain, "", &mut measurer);
        assert!(!pop_scene.overlay_capsules.is_empty());
        assert!(!pop_scene.overlay_texts.is_empty());
        assert!(!pop_scene.overlay_icons.is_empty());
        assert!(pop_scene
            .hitboxes
            .iter()
            .any(|h| h.action == ClickAction::AiSelectModel(0)));

        // Cheatsheet overlay builds without GPU
        let cs_frame = cheatsheet::build_cheatsheet_frame(&domain);
        assert!(cs_frame
            .hitboxes
            .iter()
            .any(|h| h.action == ClickAction::CloseDrawer));
    }
}
