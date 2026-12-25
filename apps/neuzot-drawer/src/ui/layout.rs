use crate::renderer::{CapsuleInstance, IconItem, TextAlign, TextItem};
use crate::state::{DomainState, TabId};
use crate::theme;
use crate::ui::tabs::{TabDrawCtx, draw_tab_body};
use crate::ui::{ButtonStyle, ClickAction, HitBox, TextMeasurer, UiFrame, modals};

pub(crate) enum Area {
    Clock,
    WorkspaceMinimap,
    WindowDetail,
    GitSummary,
    GitStatusRow,
    Terminal,
    TerminalSearch,
    TranslationResult,
}

pub(crate) type Areas = Vec<(Area, [f32; 4])>;

pub(crate) struct DrawerScene {
    pub capsules: Vec<CapsuleInstance>,
    pub icons: Vec<IconItem>,
    pub texts: Vec<TextItem>,
    pub overlay_capsules: Vec<CapsuleInstance>,
    pub overlay_icons: Vec<IconItem>,
    pub overlay_texts: Vec<TextItem>,
    pub hitboxes: Vec<HitBox>,
    pub areas_px: Areas,
    pub desired_ime_rect: Option<[f32; 4]>,
}

/// Builds the full drawer frame (background + header + tab bar + active tab + modals)
/// without depending on Wayland or wgpu handles.
pub(crate) fn build_drawer_scene(
    domain: &mut DomainState,
    ime_preedit: &str,
    measurer: &mut dyn TextMeasurer,
) -> DrawerScene {
    let lang = domain.theme.ui_config.language;
    if domain.apps.cached_icon_theme != domain.theme.theme.icon_theme {
        domain.apps.icon_path_cache.clear();
        measurer.clear_icon_cache();
        domain.apps.cached_icon_theme = domain.theme.theme.icon_theme.clone();
    }
    let shell = neuzot_ui::shell::ShellLayout::new(
        [if domain.drawer.compact { domain.drawer.expanded_width() } else { domain.drawer.width }, domain.drawer.height],
        domain.drawer.scale,
        domain.drawer.sidebar_open,
        domain.drawer.font_size,
        domain.theme.ui_config.inner_pad,
        domain.theme.theme.is_light > 0.5,
    );
    let s = shell.scale;
    let ui = shell.ui;
    let metrics = shell.metrics;
    let sidebar_w = shell.sidebar_width;
    let inner_pad = shell.content.y;
    let panel_h = shell.height;
    let shell_w = if domain.drawer.compact { sidebar_w } else { shell.width };

    let mut capsules = Vec::new();
    let mut icons: Vec<IconItem> = Vec::new();
    let mut texts = Vec::new();
    let mut overlay_capsules = Vec::new();
    let mut overlay_icons: Vec<IconItem> = Vec::new();
    let mut overlay_texts = Vec::new();
    let mut hitboxes = Vec::new();
    let mut areas_px = Areas::new();

    // One glass surface shares the theme and focus animation across both columns.
    let base_bg = shell.background(
        domain.theme.theme.bg_base,
        domain.theme.ui_config.drawer_bg_alpha,
        domain.theme.ui_config.colors.use_custom_colors,
        domain.drawer.anim_focus_t,
    );
    capsules.push(CapsuleInstance {
        rect: [0., 0., shell_w, panel_h],
        params: [0.0, 0.0, -1.0, 0.0],
        bg_color: base_bg,
        border_color: domain.theme.theme.hairline_border,
        accent_color: domain.theme.theme.accent,
    });
    // 드로어 안쪽 유리 림 하이라이트 (인접 창과의 미세한 깊이 분리)
    let rim_col = shell.rim_color();
    let rim_x = match domain.drawer.side {
        crate::state::drawer::DrawerSide::Right => 0.0,
        crate::state::drawer::DrawerSide::Left => shell_w - s,
    };
    capsules.push(CapsuleInstance {
        rect: [rim_x, 0.0, s, panel_h],
        params: [0.0, 0.0, 0.0, 0.0],
        bg_color: rim_col,
        border_color: [0.0, 0.0, 0.0, 0.0],
        accent_color: domain.theme.theme.accent,
    });

    let pill_fs = domain.theme.ui_config.pill_font_size.clamp(9.0, 24.0) * s * ui;
    let avail_w = shell.content.width;

    // 2. 상단 헤더
    let header_y = shell.content.y;
    let header_h = (domain.theme.ui_config.header_h.clamp(26.0, 48.0) * s * ui).max(24.0 * s);

    let mut desired_ime_rect: Option<[f32; 4]> = None;
    domain.drawer.output_text_boxes.clear();
    domain.drawer.active_input_box = None;

    let mut ui_frame = UiFrame::new(s, &domain.theme.theme, domain.drawer.hovered_action)
        .with_hover_t(domain.drawer.anim_hover_t);

    if domain.drawer.compact {
        let unit = super::workspace::unit(sidebar_w, s);
        let pad = (8. * unit).min(sidebar_w * 0.05);
        super::workspace::draw(&mut ui_frame, &mut areas_px, &domain.comp, &domain.control, &mut domain.apps,
            &domain.drawer, metrics, lang,
            [pad, header_y, sidebar_w - 2.0 * pad, panel_h - header_y - pad]);
        capsules.append(&mut ui_frame.capsules);
        return DrawerScene {
            capsules, icons: ui_frame.icons, texts: ui_frame.texts, overlay_capsules,
            overlay_icons, overlay_texts, hitboxes: ui_frame.hitboxes, areas_px, desired_ime_rect: None,
        };
    }

    // 좌측 상단 햄버거 메뉴 버튼 (Lucide menu.svg)
    let menu_btn_w = header_h.min(avail_w * 0.16);
    let menu_btn_x = shell.content.x;
    let expanded = sidebar_w > 0.;
    if !expanded {
        ui_frame.ghost_icon_button(
            &metrics,
            [menu_btn_x, header_y, menu_btn_w, header_h],
            "menu",
            domain.theme.theme.text_primary,
            ClickAction::ToggleSidebar,
        );
    }

    // 우측 상단 드로어 좌/우 위치 전환 아이콘 버튼 (Lucide panel-left / panel-right)
    let side_btn_w = menu_btn_w;
    let focus_x = shell_w - inner_pad - side_btn_w;
    let side_icon = match domain.drawer.side {
        crate::state::drawer::DrawerSide::Right => "panel-left",
        crate::state::drawer::DrawerSide::Left => "panel-right",
    };
    ui_frame.ghost_icon_button(
        &metrics,
        [focus_x, header_y, side_btn_w, header_h],
        side_icon,
        domain.theme.theme.text_secondary,
        ClickAction::ToggleDrawerSide,
    );

    // Keep workspace and layout controls anchored to the right.
    let th = &domain.theme.theme;
    let group_start = if expanded { menu_btn_x } else { menu_btn_x + menu_btn_w + metrics.tight };
    let fold_x = focus_x - side_btn_w - metrics.tight;
    ui_frame.menu_button(
        [fold_x, header_y, side_btn_w, header_h],
        ClickAction::ToggleCompact,
        match domain.drawer.side {
            crate::state::drawer::DrawerSide::Right => "»",
            crate::state::drawer::DrawerSide::Left => "«",
        },
        metrics.heading, false,
    );
    let group_end = fold_x - metrics.gap;
    let room = group_end - group_start - metrics.gap;
    let compact = room < 18.0 * metrics.label;
    let badge_fs = (pill_fs * 0.92).clamp(metrics.caption, metrics.body)
        .min(header_h * 0.54)
        .min(room / 12.0);
    let workspace_w = if expanded { 0. } else if compact { 3.2 } else { 5.0 } * badge_fs;
    let layout_w = (if compact { 4.0 } else { 5.0 }) * badge_fs;
    let layout_x = group_end - layout_w;
    let workspace_x = layout_x - workspace_w;
    let workspace = if compact {
        format!("#{}", domain.comp.active_workspace)
    } else {
        format!("{} {}", lang.pick("공간", "Space"), domain.comp.active_workspace)
    };
    let layout = match domain.comp.layout.as_str() {
        "tile" => lang.pick("타일", "Tile"),
        "center_tile" => lang.pick("중앙", "Center"),
        "scroller" => lang.pick("스크롤", "Scroll"),
        "floating" => lang.pick("자유", "Float"),
        other => other,
    };
    let layout: String = layout.chars().take(if compact { 5 } else { 7 }).collect();
    ui_frame.surface(
        workspace_x, header_y, workspace_w + layout_w, header_h, ui_frame.radius_sm, 0.0,
        th.bg_elevated, th.hairline_border, 0.0, 0.0,
    );
    if !expanded {
        ui_frame.surface(
            layout_x, header_y + header_h * 0.25, s, header_h * 0.5, 0.0, 0.0,
            rim_col, [0.0; 4], 0.0, 0.0,
        );
    }
    for (action, x, width, label) in [
        (ClickAction::CycleWorkspace, workspace_x, workspace_w, workspace),
        (ClickAction::CycleLayout, layout_x, layout_w, layout),
    ] {
        if width <= 0. { continue; }
        let hover = ui_frame.hover_factor(action, false);
        if hover > 0.0 {
            ui_frame.surface(
                x, header_y, width, header_h, ui_frame.radius_sm, 0.0,
                th.bg_surface_high, th.hairline_border, 0.0, hover,
            );
        }
        ui_frame.button_styled(
            ButtonStyle::Ghost,
            [x, header_y, width, header_h, 0.0],
            &label,
            (badge_fs, th.text_secondary),
            crate::ui::ButtonFlags { active: false, force_hover: false, bold: false },
            action,
        );
    }
    if domain.drawer.drawer_focused && !expanded {
        let mark = metrics.focus_line * 2.5;
        ui_frame.surface(
            menu_btn_x + menu_btn_w - mark, header_y + 2.0 * s, mark, mark,
            mark * 0.5, 0.0, th.accent, [0.0; 4], 0.0, 0.0,
        );
    }

    capsules.append(&mut ui_frame.capsules);
    icons.append(&mut ui_frame.icons);
    texts.append(&mut ui_frame.texts);
    hitboxes.append(&mut ui_frame.hitboxes);

    // 3. 상단 탭 바
    let tabs_y = header_y + header_h + (domain.theme.ui_config.tabs_gap.clamp(4.0, 32.0) * s);
    let tabs_h = (domain.theme.ui_config.tabs_h.clamp(28.0, 44.0) * s * ui).max(30. * s);
    let tab_x = shell.content.x;
    let tab_w = avail_w / TabId::ALL.len() as f32;
    ui_frame.surface(
        tab_x, tabs_y + tabs_h - s, avail_w, s, 0.0, 0.0,
        rim_col, [0.0; 4], 0.0, 0.0,
    );
    let active_x = tab_x + domain.drawer.anim_tab_pos.clamp(0.0, (TabId::ALL.len()-1) as f32) * tab_w;

    // 활성 탭 슬라이딩 액센트 인디케이터 바
    let ind_inset = (tab_w - 4.0 * metrics.body).max(0.0) * 0.5 + metrics.tight;
    let ind_h = metrics.focus_line;
    let ind_col = [
        domain.theme.theme.accent[0],
        domain.theme.theme.accent[1],
        domain.theme.theme.accent[2],
        if domain.drawer.drawer_focused { 0.95 } else { 0.45 },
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

    let tab_fs = (domain.theme.ui_config.tab_font_size.clamp(11.0, 20.0) * s * ui)
        .min(tab_w / if lang == crate::config::UiLanguage::En { 4.95 } else { 3.35 })
        .max(11.0 * s);
    for tab in TabId::ALL {
        let i = tab.index();
        let tx = tab_x + (i as f32) * tab_w;
        let is_active = domain.drawer.active_tab == tab;
        let action = ClickAction::SelectTab(i);
        let hover_f = ui_frame.hover_factor(action, false);

        if !is_active && hover_f > 0.01 {
            ui_frame.surface(
                tx,
                tabs_y,
                tab_w,
                tabs_h - metrics.tight,
                ui_frame.radius_sm,
                0.0,
                th.bg_elevated,
                domain.theme.theme.hairline_border,
                0.0,
                hover_f,
            );
        }
        let split_files = tab == TabId::Files && lang == crate::config::UiLanguage::En
            && tab_w < tab_fs * 5.4;
        let label_fs = if split_files { (tabs_h / 2.65).min(tab_fs) } else { tab_fs };
        let lines = if split_files { 2. } else { 1. };
        texts.push(TextItem {
            spans: Vec::new(),
            text: if split_files {
                "Apps\nFiles"
            } else if lang == crate::config::UiLanguage::En && tab_w < tab_fs * 4.95 {
                match tab {
                    TabId::Translate => "Trans.",
                    TabId::Term => "Term",
                    TabId::System => "Sys.",
                    _ => tab.label(lang),
                }
            } else {
                tab.label(lang)
            }.to_string(),
            left: tx,
            top: tabs_y + (tabs_h - label_fs * 1.25 * lines) * 0.5,
            width: tab_w,
            height: tabs_h,
            font_size: label_fs,
            color: if is_active {
                th.text_accent
            } else if hover_f > 0.1 {
                th.text_primary
            } else {
                th.text_secondary
            },
            bold: is_active,
            align: TextAlign::Center,
            clip_y: None,
        });
        ui_frame.hitbox_px(tx, tabs_y, tab_w, tabs_h, action);
    }
    capsules.append(&mut ui_frame.capsules);
    icons.append(&mut ui_frame.icons);
    texts.append(&mut ui_frame.texts);
    hitboxes.append(&mut ui_frame.hitboxes);

    // 4. 탭 본문 (Fade Slide Tabs: 탭 전환 시 스프링 방향에 맞춰 부드럽게 슬라이드)
    let body_y = tabs_y + tabs_h + (domain.theme.ui_config.body_gap.clamp(0.0, 48.0) * s);
    let tab_slide_px = ((domain.drawer.active_tab.index() as f32) - domain.drawer.anim_tab_pos)
        .clamp(-1.0, 1.0)
        * 18.0
        * s;
    // Keep the source and layout controls reachable throughout the tab transition.
    let slide = if sidebar_w > 0.0 || domain.drawer.active_tab == TabId::Files {
        tab_slide_px.clamp(-inner_pad, inner_pad)
    } else {
        tab_slide_px
    };
    let body_x = shell.content.x + slide;
    let body_h = (shell.content.y + shell.content.height - body_y).max(120.0 * s);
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
            metrics,
            s,
            ui,
            panel_w: shell_w,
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
            areas_px: &mut areas_px,
            measurer,
            desired_ime_rect: &mut desired_ime_rect,
        },
    );

    if sidebar_w > 0.0 {
        let th = &domain.theme.theme;
        let mut ui_frame = UiFrame::new(s, th, domain.drawer.hovered_action)
            .with_hover_t(domain.drawer.anim_hover_t);
        let unit = super::workspace::unit(sidebar_w, s);
        let pad = (8. * unit).min(sidebar_w * 0.05);
        let mut divider = th.hairline_border;
        divider[3] *= 0.5;
        ui_frame.surface(
            sidebar_w - s, header_y, s, shell.content.height,
            0.0, 0.0, divider, [0.0; 4], 0.0, 0.0,
        );
        super::workspace::draw(&mut ui_frame, &mut areas_px, &domain.comp, &domain.control, &mut domain.apps,
            &domain.drawer, metrics, lang,
            [pad, header_y, sidebar_w - 2.0 * pad, panel_h - header_y - pad]);
        capsules.append(&mut ui_frame.capsules);
        icons.append(&mut ui_frame.icons);
        texts.append(&mut ui_frame.texts);
        hitboxes.append(&mut ui_frame.hitboxes);
    }

    if domain.drawer.info_modal_open {
        hitboxes.clear();
        overlay_capsules.push(CapsuleInstance {
            rect: shell.bounds(),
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
        0.0,
        shell_w,
        panel_h,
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
        areas_px,
        desired_ime_rect,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::config::UiConfig;
    use crate::comp_ipc::CompState;
    use crate::renderer::TextSpan;
    use crate::services::qmk_service::KbdKeymapData;
    use crate::state::{
        ai_state::AiState, apps_state::AppsState, drawer::DrawerWindowState, kbd_state::KbdState,
        theme_state::ThemeState, translate_state::TranslateState,
    };
    use crate::theme::{Theme, ThemeMode};
    use crate::tr_popup::PopupTranslateConfig;

    pub(crate) struct StubTextMeasurer;
    include!("scene_review.rs");
    include!("inspector_tests.rs");

    impl TextMeasurer for StubTextMeasurer {
        fn text_clusters(&mut self, item: &TextItem) -> Vec<crate::renderer::TextCluster> {
            thread_local! {
                static FONTS: std::cell::RefCell<glyphon::FontSystem> =
                    std::cell::RefCell::new(glyphon::FontSystem::new());
            }
            FONTS.with_borrow_mut(|fonts| item.clusters(fonts))
        }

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

        fn measure_wrapped_line_count(
            &mut self,
            text: &str,
            _max_w: f32,
            _font_size: f32,
        ) -> usize {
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
                last_dark_mode: ThemeMode::Dark,
                accent_override: None,
                ui_config: UiConfig::default(),
                comp_settings: neuzot_proto::CompSettings::default(),
                ui_config_mtime: None,
                last_hot_reload: std::time::Instant::now(),
            },
            comp: CompState::default(),
            ai: AiState::new("gemini".into()),
            translate: TranslateState::new(vec![], vec![], PopupTranslateConfig::default()),
            apps: AppsState::new(vec![]),
            files: crate::state::files::FilesState::new("/home/fixture".into()),
            memo: Default::default(),
            locus: crate::state::locus_state::LocusState::new(),
            control: crate::state::control_state::ControlState::new(),
            hub: Default::default(),
            kbd: KbdState::new(KbdKeymapData::default()),
        }
    }

    #[test]
    fn component_name_uses_topmost_target_at_double_scale() {
        let mut domain = test_domain();
        domain.drawer.scale = 2;
        domain.drawer.height = 600;
        let mut measure = StubTextMeasurer;
        let mut scene = build_drawer_scene(&mut domain, "", &mut measure);
        let right = domain.drawer.width as f32;
        for action in [ClickAction::OpenSidebarMenu, ClickAction::SelectTab(2)] {
            scene.hitboxes.push(HitBox {
                x: right - 20.0,
                y: 580.0,
                w: 20.0,
                h: 20.0,
                action,
            });
        }
        let count = scene.hitboxes.len();
        let before = scene.overlay_texts.len();
        let mut inspector = crate::services::component_inspector::ComponentInspector::default();
        domain.drawer.drawer_focused = true;
        inspector.set_pointer(Some([right - 1.0, 599.0]));
        inspector.draw(&mut scene, &domain, false, &mut measure);
        assert_eq!(scene.overlay_texts.len(), before);
        inspector.draw(&mut scene, &domain, true, &mut measure);
        assert!(scene.overlay_texts[before].text.contains(TabId::Files.label(domain.theme.ui_config.language)));
        assert!(scene.overlay_texts[before + 1].text.contains("SelectTab"));
        assert_eq!(scene.hitboxes.len(), count);
        domain.drawer.drawer_focused = false;
        inspector.draw(&mut scene, &domain, true, &mut measure);
        domain.drawer.drawer_focused = true;
        inspector.set_pointer(None);
        inspector.draw(&mut scene, &domain, true, &mut measure);
        assert_eq!(scene.overlay_texts.len(), before + 2);
        let [x, y, w, h] = scene.overlay_capsules.last().unwrap().rect;
        assert!(x >= 0.0 && x + w <= right * 2.0 && y >= 0.0 && y + h <= 1200.0);
    }

    #[test]
    fn git_inspection_hides_repository_names_and_preserves_dashboard_clicks() {
        use crate::config::UiLanguage::{En, Ko};
        use crate::services::component_inspector::{ComponentInspector, Press};
        use crate::services::sidebar_status::{Repository, Tracking};
        use crate::state::control_state::DashboardPage;
        let mut d = test_domain();
        d.drawer.active_tab = TabId::Ai;
        d.drawer.drawer_focused = true;
        d.drawer.sidebar_open = true;
        d.drawer.height = 980;
        d.ai.dashboard_return = Some((TabId::Ai, true, false));
        d.control.dashboard_page = DashboardPage::Status;
        d.control.status.git.push(Repository {
            name: Some("private".into()),
            changes: Some(2),
            tracking: Tracking::Tracked { ahead: 1, behind: 0 },
            ..Repository::default()
        });
        let mut inspector = ComponentInspector::default();
        for lang in [Ko, En] {
            d.theme.ui_config.language = lang;
            for (width, scale) in [(320, 1), (900, 2)] {
                d.drawer.width = width;
                d.drawer.scale = scale;
                let mut scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                let frame = inspector.draw(&mut scene, &d, false, &mut StubTextMeasurer);
                inspector.present(frame);
                d.drawer.hitboxes = scene.hitboxes;
                let button = d.drawer.hitboxes.iter()
                    .find(|hit| hit.action == ClickAction::OpenDashboard).unwrap();
                let detail = [button.x + button.w * 0.5, button.y + button.h * 0.85];
                let Press::Copy(label) = inspector.press(&mut d, true, detail) else {
                    panic!("missing dashboard action");
                };
                assert!(label.ends_with("[OpenDashboard]"));
                assert!(inspector.release());
                let rail = d.drawer.sidebar_width() as f32 * scale as f32;
                for (needle, sidebar, label) in [
                    ("Δ2", true, lang.pick(
                        "Neuzot Drawer › 사이드바 › Git 요약 [GitSummary]",
                        "Neuzot Drawer › Sidebar › Git summary [GitSummary]",
                    )),
                    ("private", false, lang.pick(
                        "Neuzot Drawer › 에이전트 대시보드 › Git 저장소 상태 [GitStatusRow]",
                        "Neuzot Drawer › Agent dashboard › Git repository status [GitStatusRow]",
                    )),
                ] {
                    let text = scene.texts.iter()
                        .find(|t| (t.left < rail) == sidebar && t.text.contains(needle))
                        .unwrap();
                    let point = [text.left + text.width * 0.5, text.top + text.height * 0.5]
                        .map(|v| v / scale as f32);
                    assert_eq!(inspector.press(&mut d, false, point), Press::Pass);
                    assert_eq!(inspector.press(&mut d, true, point), Press::Copy(label.into()));
                    assert!(inspector.release());
                }
            }
        }
    }

    #[test]
    fn git_file_hits_have_static_names_at_both_scales() {
        use crate::config::UiLanguage::{En, Ko};
        use crate::services::component_inspector::{ComponentInspector, Press};
        use crate::services::sidebar_status::{Repository, git::LocalFile};
        use crate::state::git_files::{Action, GitView};
        let mut d = test_domain();
        d.drawer.active_tab = TabId::Ai;
        d.drawer.drawer_focused = true;
        d.drawer.sidebar_open = false;
        d.drawer.height = 800;
        d.ai.dashboard_return = Some((TabId::Ai, false, true));
        d.control.status.git.push(Repository {
            root: "/private/secret".into(), name: Some("secret".into()), changes: Some(1),
            files: [LocalFile { path: "query.txt".into(), old_path: None, xy: *b".M", conflict: false }].into(),
            ..Repository::default()
        });
        let mut view = GitView::new(&d.control.status.git, None, false);
        view.apply(&d.control.status.git, Action::Search);
        view.input.insert_text("query");
        view.sync_search(&d.control.status.git, "");
        let rev = view.revision;
        d.control.git = Some(view);
        let mut inspector = ComponentInspector::default();
        for (width, scale) in [(360, 1), (440, 2), (900, 2)] {
            for lang in [Ko, En] {
                d.theme.ui_config.language = lang;
                d.drawer.width = width;
                d.drawer.scale = scale;
                let mut scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                let frame = inspector.draw(&mut scene, &d, false, &mut StubTextMeasurer);
                inspector.present(frame);
                d.drawer.hitboxes = scene.hitboxes;
                for action in [Action::File(rev, 0), Action::Copy(rev, 0), Action::CopyAll, Action::Search] {
                    let target = ClickAction::Git(action);
                    let hit = d.drawer.hitboxes.iter().find(|h| h.action == target).unwrap();
                    let point = [hit.x + hit.w * 0.5, hit.y + hit.h * 0.5];
                    assert_eq!(d.drawer.hitboxes.iter().rev().find(|h| h.contains(point[0], point[1])).unwrap().action, target);
                    let Press::Copy(label) = inspector.press(&mut d, true, point) else { panic!("missing Git control"); };
                    assert!(label.contains(action.name(lang).1));
                    assert!(!label.contains("secret") && !label.contains("query"));
                    assert!(inspector.release());
                }
            }
        }
    }

    #[test]
    fn ai_output_selection_emits_highlight_capsules() {
        use crate::services::ai_backend::ChatMessage;
        use crate::state::drawer::OutputSelection;

        let mut domain = test_domain();
        domain.drawer.active_tab = TabId::Ai;
        domain.ai.messages.push(ChatMessage {
            meta: None,
            model: None,
            is_user: true,
            content: "hello".into(),
        });
        domain.ai.messages.push(ChatMessage {
            meta: None,
            model: None,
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
    fn all_attachments_have_remove_buttons() {
        use crate::config::UiLanguage::{En, Ko};
        use crate::state::ai_state::{AiAttachment, AttachmentKind::*};
        use neuzot_ui::accessibility::{Frame, Rect};

        let mut domain = test_domain();
        domain.drawer.active_tab = TabId::Ai;
        domain.drawer.sidebar_open = false;
        domain.drawer.width = 320;
        domain.drawer.height = 560;
        domain.theme.ui_config.inner_pad = 48.;
        let kinds = [FullText, Excerpt, PathOnly, FolderPath];
        for (i, kind) in kinds.into_iter().enumerate() {
            domain.ai.push_attachment(AiAttachment {
                kind,
                label: format!("report-revision-{i:02}.txt"),
                content: "synthetic text".into(),
            });
        }
        for lang in [Ko, En] {
            domain.theme.ui_config.language = lang;
            let scene = build_drawer_scene(&mut domain, "", &mut StubTextMeasurer);
            let mut frame = Frame::window("AI", Rect::ZERO);
            crate::accessibility::build(&domain, &scene, &mut frame);
            for (i, kind) in kinds.into_iter().enumerate() {
                let action = ClickAction::AiRemoveAttachment(i);
                let hit = scene.hitboxes.iter().find(|h| h.action == action).unwrap();
                assert!(hit.w >= 24. && hit.h >= 24.);
                let suffix = format!("{i:02}.txt");
                let name = scene.texts.iter().find(|t| t.text.ends_with(&suffix)).unwrap();
                let scope = scene.texts.iter().find(|t| t.text == kind.label(lang) && t.top == name.top).unwrap();
                assert!(name.left + name.width <= scope.left && scope.left + scope.width <= hit.x);
                let node = frame.node(frame.id(&format!("{action:?}")).unwrap());
                assert!(node.label().unwrap().contains(&domain.ai.attachments[i].label));
                if kind == FolderPath {
                    let scope = lang.pick("폴더 전체 경로", "Full folder path");
                    assert!(node.label().unwrap().contains(scope));
                }
            }
        }
    }

    #[test]
    fn window_picker_close_target_is_separate_from_scope() {
        let mut domain = test_domain();
        domain.locus.input.text = "=".into();
        domain.locus.input.cursor = 1;
        for scale in [1, 2] {
            let scene = crate::ui::locus::build_locus_scene(
                &mut domain, (780, 520), scale, None, true, "", &mut StubTextMeasurer,
            );
            let target = |action| scene.hitboxes.iter().find(|h| h.action == action).unwrap();
            let close = target(ClickAction::LocusClose);
            let scope = target(ClickAction::LocusToggleScope);
            assert!(scope.x + scope.w < close.x);
            assert!(close.x + close.w <= (780 * scale) as f32);
        }
    }

    #[test]
    fn translation_controls_stay_in_their_rows() {
        use ClickAction::*;
        let mut domain = test_domain();
        domain.drawer.active_tab = TabId::Translate;
        domain.drawer.height = 720;
        domain.translate.input.text = "hello".into();
        domain.translate.result = "안녕".into();
        domain.translate.history.push(("hello".into(), "안녕".into(), "ko".into()));
        for width in [320, 480] {
            domain.drawer.width = width;
            for settings in [false, true] {
                domain.translate.settings_open = settings;
                let scene = build_drawer_scene(&mut domain, "", &mut StubTextMeasurer);
                let get = |action| scene.hitboxes.iter().find(|h| h.action == action).unwrap();
                for row in [
                    &[TranslateClear, TranslatePaste][..],
                    &[TranslateCycleTarget, TranslateSwap, TranslateCopy],
                    &[TranslateToggleSettings, TranslateToggleHistory, TranslateRetryDeep, TranslateRun],
                ] {
                    for pair in row.windows(2) {
                        let (a, b) = (get(pair[0]), get(pair[1]));
                        assert!((a.y - b.y).abs() < 1.0 && a.x + a.w <= b.x + 0.1);
                    }
                }
                assert!(get(TranslatePaste).y < get(TranslateCopy).y);
                assert!(get(TranslateCopy).y < get(TranslateRun).y);
            }
        }
    }

    #[test]
    fn translation_actions_follow_content_and_settings() {
        use ClickAction::*;
        let mut domain = test_domain();
        domain.drawer.active_tab = TabId::Translate;
        domain.drawer.height = 800;
        let actions = |d: &mut DomainState| {
            build_drawer_scene(d, "", &mut StubTextMeasurer)
                .hitboxes.into_iter().map(|h| h.action).collect::<Vec<_>>()
        };
        let empty = actions(&mut domain);
        for action in [TranslatePaste, TranslateRun, TranslateCycleTarget, TranslateToggleSettings] {
            assert!(empty.contains(&action));
        }
        for action in [TranslateCopy, TranslateClear, TranslateSwap, TranslateRetryDeep, TranslateToggleMode] {
            assert!(!empty.contains(&action));
        }
        domain.translate.input.text = "hello".into();
        domain.translate.result = "안녕".into();
        let ready = actions(&mut domain);
        for action in [TranslateCopy, TranslateClear, TranslateSwap, TranslateRetryDeep] {
            assert!(ready.contains(&action));
        }
        domain.translate.settings_open = true;
        let settings = actions(&mut domain);
        for action in [TranslateToggleMode, TranslateCycleTone, TranslateToggleAlt, TranslateToggleGlossary, PopupCycleMode] {
            assert!(settings.contains(&action));
        }
        domain.translate.glossary_open = true;
        assert!(actions(&mut domain).contains(&TranslateToggleGlossary));
    }

    #[test]
    fn translation_panels_are_optional_and_mutually_exclusive() {
        use crate::app::{AppCommand, reducer::reduce};
        use ClickAction::*;
        let mut domain = test_domain();
        domain.drawer.active_tab = TabId::Translate;
        domain.drawer.height = 800;
        domain.translate.history.push(("a".into(), "b".into(), "ko".into()));
        let panels = |d: &mut DomainState| {
            let scene = build_drawer_scene(d, "", &mut StubTextMeasurer);
            let has = |action| scene.hitboxes.iter().any(|h| h.action == action);
            assert!(has(TranslateToggleHistory) && has(TranslateToggleSettings));
            (has(TranslateHistoryPick(0)), has(PopupCycleMode))
        };
        assert_eq!(panels(&mut domain), (false, false));
        for (action, expected) in [
            (TranslateToggleHistory, (true, false)),
            (TranslateToggleSettings, (false, true)),
            (TranslateToggleSettings, (false, false)),
        ] {
            reduce(&mut domain, AppCommand::Click(action));
            assert_eq!(panels(&mut domain), expected);
        }
    }

    #[test]
    fn narrow_terminal_keeps_last_active_session_visible() {
        let mut domain = test_domain();
        domain.drawer.active_tab = TabId::Term;
        domain.drawer.width = 320;
        domain.drawer.height = 800;
        domain.kbd.term_snapshot.sessions = vec![("Shell".into(), true); 5];
        domain.kbd.term_snapshot.active_session = 4;
        let scene = build_drawer_scene(&mut domain, "", &mut StubTextMeasurer);
        for index in 0..5 {
            assert!(scene.hitboxes.iter().any(|h| {
                h.action == ClickAction::TermSelectSession(index) && h.w > 0.0 && h.x + h.w <= 320.0
            }));
        }
    }

    #[test]
    fn compact_only_exposes_workspace_controls() {
        let mut domain = test_domain();
        domain.drawer.compact = true;
        domain.drawer.sidebar_open = true;
        domain.drawer.width_preset = 2;
        domain.drawer.width = 360;
        for scale in [1, 2] {
            domain.drawer.scale = scale;
            let scene = build_drawer_scene(&mut domain, "", &mut StubTextMeasurer);
            assert_eq!(scene.capsules[0].rect[2], 360. * scale as f32);
            assert!(scene.desired_ime_rect.is_none() && domain.drawer.active_input_box.is_none());
            use neuzot_ui::accessibility::{Frame, Rect};
            let mut f = Frame::window("probe", Rect::ZERO);
            crate::accessibility::build(&domain, &scene, &mut f);
            assert!(f.id("sidebar").is_some() && f.id("ToggleCompact").is_some());
            assert!(f.id("tabs").is_none() && f.id("ai.input").is_none());
            assert!(scene.hitboxes.iter().any(|h| h.action == ClickAction::ToggleCompact));
            assert!(scene.hitboxes.iter().all(|h| !matches!(h.action,
                ClickAction::SelectTab(_) | ClickAction::ToggleDrawerSide | ClickAction::CycleLayout)));
        }
    }

    #[test]
    fn header_controls_fit_next_to_the_sidebar() {
        use ClickAction::*;
        let mut domain = test_domain();
        domain.drawer.height = 720;
        domain.drawer.anim_focus_t = 1.0;
        domain.comp.layout = "center_tile".into();
        for width in [320, 360, 440, 900] {
            for sidebar in [true, false] {
                domain.drawer.width = width;
                domain.drawer.sidebar_open = sidebar;
                for font in [13.0, 18.0] {
                    domain.drawer.font_size = font;
                    let scene = build_drawer_scene(&mut domain, "", &mut StubTextMeasurer);
                    assert_eq!(scene.capsules[0].bg_color[3], 1.0);
                    let mut right = domain.drawer.sidebar_width() as f32;
                    assert!(!scene.hitboxes.iter().any(|h| h.action == OpenWindows));
                    let controls: &[ClickAction] = if sidebar {
                        assert!(!scene.hitboxes.iter().any(|h| h.action == CycleWorkspace));
                        assert!(!scene.hitboxes.iter().any(|h| h.action == ToggleSidebar));
                        &[CycleLayout, ToggleDrawerSide]
                    } else {
                        &[ToggleSidebar, CycleWorkspace, CycleLayout, ToggleDrawerSide]
                    };
                    for &action in controls {
                        let hit = scene.hitboxes.iter().find(|h| h.action == action).unwrap();
                        assert!(hit.x + 0.01 >= right && hit.h >= 24.0 && hit.w >= 24.0);
                        right = hit.x + hit.w;
                    }
                    assert!(right <= width as f32);
                }
            }
        }
    }

    #[test]
    fn search_clear_target_fits_before_input_even_with_no_results() {
        let mut d = test_domain();
        d.drawer.active_tab = TabId::Files;
        d.drawer.height = 800;
        d.drawer.font_size = 32.0;
        for width in [320, 360, 400, 440, 480, 600, 900, 1400] {
            d.drawer.width = width;
            for scale in [1, 2] {
                d.drawer.scale = scale;
                for sidebar in [true, false] {
                    d.drawer.sidebar_open = sidebar;
                    d.apps.input.text.clear();
                    d.apps.input.cursor = 0;
                    let empty = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                    let clear = ClickAction::AppsClearSearch;
                    assert!(!empty.hitboxes.iter().any(|hit| hit.action == clear));
                    let before = d.drawer.active_input_box.unwrap();
                    d.apps.input.text = "검색 결과 없는 이름".into();
                    d.apps.input.cursor = d.apps.input.text.len();
                    let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                    let hit = scene.hitboxes.iter().find(|hit| hit.action == clear).unwrap();
                    assert!(hit.w >= 24.0 && hit.h >= 24.0);
                    assert!((hit.x + hit.w) * scale as f32 <= before.0 + 0.01);
                    assert_eq!(d.drawer.active_input_box.unwrap(), before);
                }
            }
        }
    }

    #[test]
    fn keyboard_picker_needs_a_configured_device_but_refresh_stays_available() {
        let mut d = test_domain();
        d.drawer.active_tab = TabId::System;
        d.kbd.system_tab = crate::state::kbd_state::SystemSubTab::Keyboard;
        d.drawer.height = 800;
        d.drawer.width = 900;
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        assert!(!scene.hitboxes.iter().any(|hit| hit.action == ClickAction::ToggleKbdMenu));
        assert!(scene.hitboxes.iter().any(|hit| hit.action == ClickAction::RefreshKbdKeymap));
        d.kbd.keymap.keyboards.push(crate::services::qmk_service::KbdOption {
            id: "test".into(), name: "Test board".into(), active: true, connected: false,
        });
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        assert!(scene.hitboxes.iter().any(|hit| hit.action == ClickAction::ToggleKbdMenu));
    }

    #[test]
    fn keyboard_diagram_has_clipped_key_targets_and_three_localized_route_rows() {
        use crate::config::UiLanguage::{En, Ko};
        use crate::services::qmk_service::{self, PhysicalKey};
        let mut d = test_domain();
        d.drawer.active_tab = TabId::System;
        d.kbd.system_tab = crate::state::kbd_state::SystemSubTab::Keyboard;
        d.drawer.height = 920;
        d.kbd.keymap.layers = qmk_service::parse_qmk_keymap("[0] = LAYOUT(KC_T, KC_J)");
        d.kbd.keymap.geometry = vec![
            PhysicalKey { x: 0., y: 0., w: 1., h: 1. },
            PhysicalKey { x: 13., y: 0., w: 1., h: 1. },
        ];
        d.kbd.keymap.keymap_path = "/example/test.c".into();
        d.kbd.inspector.selected = Some(0);
        for (lang, labels) in [(Ko, ["펌웨어", "Linux 입력", "데스크톱"]), (En, ["Firmware", "Linux input", "Desktop"])] {
            d.theme.ui_config.language = lang;
            d.kbd.inspect_key(lang);
            for width in [320,440,900] {
                for scale in [1,2] {
                    d.drawer.width = width;
                    d.drawer.scale = scale;
                    let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                    for label in labels {
                        assert!(scene.texts.iter().any(|t| t.text == label), "{width} {scale} {label}");
                    }
                    assert!(scene.texts.iter().any(|t| t.text.contains("KC_T")));
                    assert!(scene.hitboxes.iter().any(|h| h.action == ClickAction::CopyKbdSource(0)));
                    for i in 0..2 {
                        let hit = scene.hitboxes.iter().find(|h| h.action == ClickAction::InspectKbdKey(i)).unwrap();
                        assert!(hit.w > 0. && hit.h > 0. && hit.x >= 0. && hit.x + hit.w <= width as f32);
                    }
                }
            }
        }
    }

    #[test]
    fn missing_keymap_notice_keeps_filename_and_clears_shortcut_search() {
        use crate::config::UiLanguage::{En, Ko};
        let mut d = test_domain();
        d.drawer.active_tab = TabId::System;
        d.kbd.system_tab = crate::state::kbd_state::SystemSubTab::Keyboard;
        d.drawer.height = 800;
        d.drawer.sidebar_open = true;
        d.kbd.keymap.layers.clear();
        d.kbd.keymap.keymap_path = format!("/{}/Corne/keymap.c", "긴 경로/".repeat(45)).into();
        d.theme.ui_config.keymap.margin_x = 200.0;
        for (lang, message, title) in [
            (Ko, "키맵을 불러오지 못했습니다", "단축키"),
            (En, "Could not load keymap", "Shortcuts"),
        ] {
            d.theme.ui_config.language = lang;
            for width in [320, 440, 900, 1400] {
                d.drawer.width = width;
                for scale in [1, 2] {
                    d.drawer.scale = scale;
                    let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                    let note = scene.texts.iter().find(|t| t.text == message).unwrap();
                    let path = scene.texts.iter().find(|t| t.text.ends_with("keymap.c")).unwrap();
                    let search = scene.texts.iter().find(|t| t.text == title).unwrap();
                    assert!(path.text.starts_with('…'));
                    assert!(note.top + note.height <= path.top + 0.01);
                    assert!(path.top + path.height <= search.top);
                    assert!(path.top + path.height <= d.drawer.active_input_box.unwrap().1);
                    assert!(path.left + path.width <= (width * scale as u32) as f32);
                }
            }
        }
    }

    #[test]
    fn shortcut_search_ignores_key_spacing_and_keeps_localized_labels() {
        use crate::config::UiLanguage::{En, Ko};
        let mut d = test_domain();
        d.drawer.active_tab = TabId::System;
        d.kbd.system_tab = crate::state::kbd_state::SystemSubTab::Keyboard;
        d.drawer.width = 440;
        d.drawer.height = 800;
        d.drawer.sidebar_open = true;
        for (lang, title, next) in [(Ko, "단축키", "다음 탭"), (En, "Shortcuts", "Next tab")] {
            d.theme.ui_config.language = lang;
            d.kbd.cheatsheet_sections = vec![crate::cheatsheet::drawer_shortcuts(lang)];
            for query in ["ctrl+tab", "Ctrl + TAB"] {
                d.kbd.input.text = query.into();
                d.kbd.input.cursor = query.len();
                let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                for expected in [title, next, "Ctrl + Tab"] {
                    assert!(scene.texts.iter().any(|t| t.text == expected), "{expected}");
                }
                assert!(!scene.texts.iter().any(|t| t.text == "Ctrl + Shift + Tab"));
            }
        }
    }

    #[test]
    fn sidebar_reflows_every_tab_inside_fixed_drawer() {
        use crate::state::drawer::DrawerSide;
        let mut domain = test_domain();
        domain.drawer.height = 800;
        for side in [DrawerSide::Left, DrawerSide::Right] {
            domain.drawer.side = side;
            for width in [320, 360, 400, 440, 480, 600, 900, 1400] {
                domain.drawer.width = width;
                for scale in [1, 2] {
                    domain.drawer.scale = scale;
                    domain.drawer.sidebar_open = true;
                    let sw = domain.drawer.sidebar_width();
                    let body = sw;
                    assert!(domain.drawer.in_sidebar(0.0));
                    assert!(!domain.drawer.in_sidebar(sw as f32));
                    let s = scale as f32;
                    for tab in TabId::ALL {
                        domain.drawer.active_tab = tab;
                        domain.drawer.anim_tab_pos = tab.index() as f32;
                        let scene = build_drawer_scene(&mut domain, "", &mut StubTextMeasurer);
                        assert_eq!(scene.capsules[0].rect, [0.0, 0.0, width as f32*s, 800.0*s]);
                        let edge = if side == DrawerSide::Right { 0.0 } else { (width - 1) as f32*s };
                        assert_eq!(scene.capsules[1].rect[0], edge);
                        assert!(!scene.capsules.iter().any(|c|
                            c.rect == [0.0, 0.0, sw as f32*s, 800.0*s]));
                        let mut tabs = 0;
                        for hit in &scene.hitboxes {
                            if matches!(hit.action, ClickAction::SelectTab(_)) {
                                tabs += 1;
                                assert!(hit.x >= body as f32 && hit.x + hit.w <= (body + width - sw) as f32);
                            }
                        }
                        assert_eq!(tabs, TabId::ALL.len());
                        if let Some((bx, _, bw, _, _)) = domain.drawer.active_input_box {
                            assert!(bx >= body as f32*s && bx + bw <= (body+width-sw) as f32*s);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn sidebar_tracks_window_geometry_and_move_targets() {
        use ClickAction::*;
        let mut domain = test_domain();
        domain.drawer.height = 800;
        domain.drawer.width = 600;
        domain.drawer.sidebar_open = true;
        domain.comp.windows = [(7, -800, true), (8, 0, false)].into_iter()
            .map(|(id, x, is_focused)| crate::comp_ipc::OpenWindow {
                id, x, width: 800, height: 600, is_focused, is_visible: true, workspace: 1,
                title: format!("창{id}"), app_id: "editor".into(), ..Default::default()
            }).collect();
        domain.comp.windows.push(crate::comp_ipc::OpenWindow {
            id: 9, workspace: 3, is_visible: false, ..Default::default()
        });
        for scale in [1, 2] {
            domain.drawer.scale = scale;
            domain.comp.moving = None;
            domain.drawer.hovered_action = None;
            let idle = build_drawer_scene(&mut domain, "", &mut StubTextMeasurer);
            assert!(!idle.texts.iter().any(|t| t.text == "창7"));
            assert!(!idle.hitboxes.iter().any(|h| matches!(h.action, BeginMove(_))));
            domain.drawer.hovered_action = Some(MapFocus(7));
            let scene = build_drawer_scene(&mut domain, "", &mut StubTextMeasurer);
            let get = |action| scene.hitboxes.iter().find(|h| h.action == action).unwrap();
            assert!(scene.texts.iter().any(|text| text.text == "창7"));
            assert!(get(MapFocus(7)).x + get(MapFocus(7)).w <= get(MapFocus(8)).x + 0.01);
            assert!(get(MapFocus(8)).x < get(BeginMove(7)).x);
            assert!(!scene.hitboxes.iter().any(|h| h.action == Workspace(9)));
            assert!(get(Workspace(2)).y > get(MapFocus(7)).y);
            assert!(get(MapFocus(9)).y < 240.);
            for frame in [&idle, &scene] {
                assert!(!frame.hitboxes.iter().any(|h| h.action == MenuLocus));
                assert!(!frame.texts.iter().any(|t| {
                    t.left < domain.drawer.sidebar_width() as f32 * scale as f32
                        && matches!(t.text.as_str(), "1" | "2" | "3" | "+")
                }));
            }
            assert!(get(MapFocus(9)).y > get(MapFocus(8)).y);
            assert!(domain.drawer.in_sidebar(get(MapFocus(7)).x));
            assert!(!scene.hitboxes.iter().any(|h| h.action == OpenSidebarMenu));
            domain.comp.drag = Some((7, 0., 0.));
            domain.drawer.hovered_action = Some(MapFocus(9));
            let drag = build_drawer_scene(&mut domain, "", &mut StubTextMeasurer);
            assert!(drag.texts.iter().any(|t| t.text == "창7"));
            domain.comp.drag = None;
            domain.drawer.hovered_action = None;
            domain.comp.moving = Some(7);
            let scene = build_drawer_scene(&mut domain, "", &mut StubTextMeasurer);
            assert!(scene.hitboxes.iter().any(|h| h.action == MoveHere(7, 9)));
            for frame in [&drag, &scene] {
                assert!(!frame.texts.iter().any(|t| {
                    t.left < domain.drawer.sidebar_width() as f32 * scale as f32
                        && (t.text.parse::<u8>().is_ok() || t.text.contains(" · "))
                }));
            }
        }
    }

    #[test]
    fn sidebar_menu_tracks_the_pointer_and_owns_all_clicks() {
        use crate::app::{AppCommand, reducer::reduce};
        use neuzot_ui::accessibility::{Action, Frame, Rect};
        use crate::config::UiLanguage::{En, Ko};
        use ClickAction::*;
        let mut d = test_domain();
        d.drawer.sidebar_open = true;
        d.drawer.height = 800;
        d.drawer.font_size = 32.;
        for lang in [Ko, En] {
            d.theme.ui_config.language = lang;
            for (width, scale, y) in [(360, 1, 30.), (440, 2, 799.), (1400, 2, 350.)] {
                d.drawer.width = width;
                d.drawer.scale = scale;
                let idle = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                let mut frame = Frame::window("probe", Rect::ZERO);
                crate::accessibility::build(&d, &idle, &mut frame);
                assert!(frame.node(frame.id("sidebar").unwrap()).supports_action(Action::ShowContextMenu));
                assert!(frame.id("OpenSidebarMenu").is_none());
                let x = d.drawer.sidebar_width() as f32 - 5.;
                reduce(&mut d, AppCommand::SidebarMenuAt([x, y]));
                let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                let (card, rows) = scene.hitboxes.split_first().unwrap();
                assert_eq!(card.action, ModalCard);
                assert!((card.x - x).abs() < 0.01 && card.x + card.w <= width as f32);
                assert!(card.y >= 0. && card.y + card.h <= 800.);
                if y > 700. {
                    assert!(card.y + card.h < y);
                } else {
                    assert!(card.y > y && card.y - y < 10.);
                }
                assert!(scene.overlay_texts.iter().any(|t| t.text == lang.pick("종료", "Quit")));
                assert_eq!(
                    rows.iter().map(|h| h.action).collect::<Vec<_>>(),
                    [ToggleTheme, MenuLocus, OpenWindows, ToggleSidebar, MenuInspect, MenuInfo, MenuQuit]
                );
                for pair in rows.windows(2) {
                    assert!((pair[0].y + pair[0].h - pair[1].y).abs() < 0.01);
                }
                d.drawer.hitboxes = scene.hitboxes;
                assert_eq!(d.drawer.menu_key(28), None);
                d.drawer.menu_key(108);
                assert_eq!(d.drawer.menu_key(28), Some(ToggleTheme));
                d.drawer.menu_key(103);
                assert_eq!(d.drawer.hovered_action, Some(MenuQuit));
                reduce(&mut d, AppCommand::DismissOverlays);
                assert!(!d.drawer.menu_open && d.drawer.hitboxes.is_empty());
            }
        }
    }

    #[test]
    fn drawer_scene_builds_all_tabs_and_modals_headlessly() {
        let mut domain = test_domain();
        let mut measurer = StubTextMeasurer;

        for tab in TabId::ALL {
            domain.drawer.active_tab = tab;
            let scene = build_drawer_scene(&mut domain, "", &mut measurer);
            assert!(!scene.hitboxes.iter().any(|h| h.action == ClickAction::OpenWindows));
            assert_eq!(
                scene.hitboxes.iter().any(|h| h.action == ClickAction::ToggleSidebar),
                !domain.drawer.sidebar_open
            );
            for target in TabId::ALL {
                assert!(scene.hitboxes.iter().any(|h|
                    h.action == ClickAction::SelectTab(target.index())));
            }
            assert!(!scene.capsules.is_empty());
        }

        // Info modal masks background hitboxes and renders into overlay pass
        domain.drawer.info_modal_open = true;
        let modal_scene = build_drawer_scene(&mut domain, "", &mut measurer);
        assert!(
            modal_scene
                .hitboxes
                .iter()
                .any(|h| h.action == ClickAction::CloseInfoModal)
        );
        assert!(
            !modal_scene
                .hitboxes
                .iter()
                .any(|h| matches!(h.action, ClickAction::SelectTab(_)))
        );
        assert!(!modal_scene.overlay_capsules.is_empty());
        assert!(!modal_scene.overlay_texts.is_empty());

        // AI model popover renders into overlay pass with Lucide check icon
        domain.drawer.info_modal_open = false;
        domain.drawer.active_tab = TabId::Ai;
        domain.ai.cli_backend = "agy".into();
        domain.ai.agy_models = crate::services::ai_backend::parse_agy_models("test\tTest");
        domain.ai.select_agy_model(0);
        domain.ai.selector = Some(crate::state::ai_state::AiSelector::Model);
        let pop_scene = build_drawer_scene(&mut domain, "", &mut measurer);
        assert!(!pop_scene.overlay_capsules.is_empty());
        assert!(!pop_scene.overlay_texts.is_empty());
        assert!(!pop_scene.overlay_icons.is_empty());
        assert!(
            pop_scene
                .hitboxes
                .iter()
                .any(|h| h.action == ClickAction::AiSelectModel(0))
        );
    }
}
