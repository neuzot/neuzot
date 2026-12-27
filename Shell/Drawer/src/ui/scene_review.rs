// Included only in layout tests. Export layout primitives, never user content.
#[test]
fn narrow_terminal_keeps_scrollback_and_jump_next_to_fixed_commands() {
    use crate::config::UiLanguage;
    use ClickAction::{TermJumpToLatest, TermRestart, TermToggleSearch};
    let mut d = test_domain();
    d.drawer.active_tab = TabId::Term;
    d.drawer.anim_tab_pos = TabId::Term.index() as f32;
    d.drawer.scale = 1;
    d.drawer.sidebar_open = false;
    d.drawer.width = 320;
    d.drawer.height = 560;
    d.drawer.font_size = 21.0;
    d.kbd.term_snapshot.sessions = vec![("long terminal title ".repeat(5), true)];
    for (lang, pad) in [(UiLanguage::Ko, 14.), (UiLanguage::En, 14.), (UiLanguage::En, 48.)] {
        d.theme.ui_config.inner_pad = pad;
        d.theme.ui_config.language = lang;
        d.kbd.term_snapshot.scrollback = 0;
        let live = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        assert!(!live.hitboxes.iter().any(|h| h.action == TermJumpToLatest));
        d.kbd.term_snapshot.scrollback = 2000;
        let past = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        let jump = past.hitboxes.iter().find(|h| h.action == TermJumpToLatest).unwrap();
        let label = if pad == 48. { "↓" } else { lang.pick("↓ 최신", "↓ Latest") };
        assert!(past.texts.iter().any(|t| t.text == label));
        assert!(past.texts.iter().any(|t| t.text.contains("↑2000")
            && t.width >= 4.0 * t.font_size && t.left + t.width <= jump.x));
        for action in [TermToggleSearch, TermRestart] {
            let before = live.hitboxes.iter().find(|h| h.action == action).unwrap();
            let after = past.hitboxes.iter().find(|h| h.action == action).unwrap();
            assert_eq!((before.x, before.y), (after.x, after.y));
            assert!(jump.x + jump.w <= after.x && jump.y == after.y);
        }
    }
}

#[test]
fn drawer_scene_review() {
    let export = std::env::var_os("NEUZOT_SCENE_DIR").map(std::path::PathBuf::from);
    for (width, height) in [(320, 560), (360, 720), (480, 900)] {
        for light in [false, true] {
            for font in [13, 17] {
                for case in [
                    "empty", "short", "long", "settings", "history", "ai", "apps", "files", "term", "system",
                ] {
                    let mut d = test_domain();
                    d.drawer.width = width;
                    d.drawer.height = height;
                    d.drawer.font_size = font as f32;
                    d.drawer.drawer_focused = true;
                    d.drawer.anim_focus_t = 1.0;
                    d.theme.theme = Theme::from_mode(if light {
                        ThemeMode::Light
                    } else {
                        ThemeMode::Dark
                    });
                    d.drawer.active_tab = match case {
                        "ai" => TabId::Ai,
                        "apps" | "files" => TabId::Files,
                        "term" => TabId::Term,
                        "system" => TabId::System,
                        _ => TabId::Translate,
                    };
                    d.drawer.anim_tab_pos = d.drawer.active_tab.index() as f32;
                    if case == "files" {
                        d.apps.set_view_mode(crate::state::apps_state::AppsViewMode::Files);
                    }
                    if case != "empty" {
                        d.translate.input.text = "The meeting has moved to Friday.".into();
                        if case == "long" {
                            d.translate.input.text =
                                "The meeting has moved to Friday.\nPlease review the agenda.\n"
                                    .repeat(12);
                        }
                        d.translate.result =
                            "회의가 금요일로 변경되었습니다.\n변경된 일정을 확인해 주세요.\n"
                                .repeat(10);
                        d.translate.target_lang = "ko".into();
                        d.translate.active_mode = "fast".into();
                        d.translate.history =
                            vec![("Meeting".into(), "회의".into(), "ko".into()); 8];
                    }
                    d.translate.settings_open = case == "settings";
                    d.translate.history_open = case == "history";
                    let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                    assert!(scene.hitboxes.iter().all(|h| h.x.is_finite()
                        && h.y.is_finite()
                        && h.w >= 0.
                        && h.h >= 0.
                        && h.x >= -0.1
                        && h.y >= -0.1
                        && h.x + h.w <= width as f32 + 0.1
                        && h.y + h.h <= height as f32 + 0.1));
                    if d.drawer.active_tab == TabId::Translate {
                        let run = scene
                            .hitboxes
                            .iter()
                            .find(|h| h.action == ClickAction::TranslateRun)
                            .unwrap();
                        let settings = scene
                            .hitboxes
                            .iter()
                            .find(|h| h.action == ClickAction::TranslateToggleSettings)
                            .unwrap();
                        assert_eq!(run.y, settings.y);
                        assert!(run.y + run.h >= height as f32 - 20.);
                        assert_eq!(
                            d.active_input().is_none(),
                            matches!(case, "settings" | "history")
                        );
                    }
                    let Some(dir) = &export else { continue };
                    let rects: Vec<_> = scene
                        .capsules
                        .iter()
                        .chain(&scene.overlay_capsules)
                        .map(|c| serde_json::json!([c.rect, c.params[0], c.bg_color]))
                        .collect();
                    let labels: Vec<_> = scene
                        .texts
                        .iter()
                        .chain(&scene.overlay_texts)
                        .map(|t| {
                            serde_json::json!([
                                t.text,
                                t.left,
                                t.top,
                                t.width,
                                t.height,
                                t.font_size,
                                t.bold,
                                matches!(t.align, TextAlign::Center),
                                t.color.r(),
                                t.color.g(),
                                t.color.b(),
                                t.clip_y
                            ])
                        })
                        .collect();
                    let actions: Vec<_> = scene
                        .hitboxes
                        .iter()
                        .map(|h| serde_json::json!([format!("{:?}", h.action), h.x, h.y, h.w, h.h]))
                        .collect();
                    let path = dir.join(format!("{width}-{font}-{light}-{case}.json"));
                    std::fs::write(path,serde_json::to_vec(&serde_json::json!({"width":width,"height":height,"rects":rects,"labels":labels,"actions":actions})).unwrap()).unwrap();
                }
            }
        }
    }
}

#[test]
fn shell_copy_targets_fit_the_narrow_ai_header() {
    use crate::config::UiLanguage;
    let mut d = test_domain();
    d.drawer.active_tab = TabId::Ai;
    d.drawer.sidebar_open = false;
    d.drawer.width = 320;
    d.drawer.height = 800;
    d.ai.messages
        .push(crate::services::ai_backend::ChatMessage {
            meta: None,
            model: None,
            is_user: false,
            content: "```bash\npwd\n```".into(),
        });
    for lang in [UiLanguage::Ko, UiLanguage::En] {
        d.theme.ui_config.language = lang;
        for (pad, label) in [
            (14., lang.pick("복사 → 터미널", "Copy → Terminal")),
            (48., lang.pick("복사→터미널", "Copy→Term")),
        ] {
            d.theme.ui_config.inner_pad = pad;
            d.theme.ui_config.output_padding = pad;
            for scale in [1, 2] {
                d.drawer.scale = scale;
                let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                let hit = |action| scene.hitboxes.iter().find(|h| h.action == action).unwrap();
                let copy = hit(ClickAction::CopyCodeBlock(0, 0));
                let jump = hit(ClickAction::CopyToTerminal(0, 0));
                assert!(jump.x >= 0. && jump.x + jump.w < copy.x && copy.x + copy.w <= 320.);
                assert_eq!(jump.y, copy.y);
                assert!(scene.texts.iter().any(|t| t.text == label));
                assert!(scene.texts.iter().any(|t| t.text == "pwd"));
            }
        }
    }
}

#[test]
fn ai_send_anchor_survives_first_message_and_attachment() {
    let mut d = test_domain();
    d.drawer.active_tab = TabId::Ai;
    d.drawer.width = 360;
    d.drawer.height = 720;
    let anchor = |d: &mut DomainState| {
        let scene = build_drawer_scene(d, "", &mut StubTextMeasurer);
        let send = scene
            .hitboxes
            .iter()
            .find(|h| h.action == ClickAction::AiSendOrStop)
            .unwrap();
        (send.x, send.y)
    };
    let before = anchor(&mut d);
    d.ai.messages
        .push(crate::services::ai_backend::ChatMessage {
            meta: None,
            model: None,
            is_user: true,
            content: "hello".into(),
        });
    assert_eq!(anchor(&mut d), before);
    d.ai.push_attachment(crate::state::ai_state::AiAttachment {
        kind: crate::state::ai_state::AttachmentKind::FullText,
        label: "note.txt".into(),
        content: "hi".into(),
    });
    assert_eq!(anchor(&mut d), before);
}

#[test]
fn translation_panels_protect_drafts_and_result_scroll() {
    use crate::app::{AppCommand, reducer::reduce};
    use crate::state::drawer::SurfaceMode;
    let mut d = test_domain();
    d.drawer.active_tab = TabId::Translate;
    d.drawer.surface_mode = SurfaceMode::Drawer;
    d.translate.input.text = "draft".into();
    d.translate.history = vec![("a".into(), "b".into(), "ko".into()); 8];
    d.translate.scroll = 3;
    for panel in [
        ClickAction::TranslateToggleHistory,
        ClickAction::TranslateToggleSettings,
    ] {
        reduce(&mut d, AppCommand::Click(panel));
        assert!(d.active_input_mut().is_none());
        reduce(&mut d, AppCommand::ScrollWheel { delta: 1 });
        assert_eq!(d.translate.scroll, 3);
        let close = d.translation_panel().unwrap();
        reduce(&mut d, AppCommand::Click(close));
        assert_eq!(d.active_input().unwrap().text, "draft");
    }
}

#[test]
fn wheel_routing_obeys_scale_and_overlay_bounds() {
    let mut d = test_domain();
    d.drawer.scale = 2;
    d.drawer.active_input_box = Some((20., 80., 300., 80., 28.));
    d.drawer.active_tab = TabId::Translate;
    d.translate.input_scroll_max = 60.;
    assert!(d.route_editor_wheel(24., 52., 1, 0));
    assert_eq!(d.translate.input_scroll, 60.);
    assert!(!d.route_editor_wheel(24., 80., -1, 0));
    d.translate.settings_open = true;
    d.translate.panel_rect = Some([10., 220., 300., 120.]);
    assert!(d.route_editor_wheel(24., 52., -1, 0));
    assert_eq!(d.translate.input_scroll, 60.);
    assert!(!d.route_editor_wheel(24., 230., -1, 0));
    d.drawer.active_tab = TabId::Ai;
    d.ai.input_scroll_max = 150.;
    assert!(d.route_editor_wheel(24., 52., 1, 0));
    assert_eq!(d.ai.input_scroll, 70.);
    d.ai.selector = Some(crate::state::ai_state::AiSelector::Model);
    assert!(d.route_editor_wheel(24., 52., 1, 0));
    assert_eq!(d.ai.input_scroll, 70.);
}

#[test]
fn empty_chat_keeps_commands_in_the_palette() {
    let mut d = test_domain();
    d.drawer.active_tab = TabId::Ai;
    d.drawer.sidebar_open = true;
    for (width, height) in [(440, 800), (1400, 2160)] {
        d.drawer.width = width;
        d.drawer.height = height;
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        assert!(scene.hitboxes.iter().any(|h| h.action == ClickAction::AiToggleCmdPalette));
        assert!(!scene.hitboxes.iter().any(|h| matches!(h.action, ClickAction::AiQuickPrompt(_))));
    }
}

#[test]
fn ai_selectors_have_distinct_targets_and_menus() {
    use crate::state::ai_state::AiSelector::{Model, Permission, Provider};
    let mut d = test_domain();
    d.drawer.active_tab = TabId::Ai;
    d.drawer.height = 720;
    d.ai.cli_backend = "codex".into();
    d.ai.profile.codex_model = Some("a-long-model-name".repeat(5));
    for (width, sidebar) in [(320, false), (360, true), (480, false), (1400, true)] {
        d.drawer.width = width;
        d.drawer.sidebar_open = sidebar;
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        let targets = [
            ClickAction::AiToggleSelector(Provider),
            ClickAction::AiToggleSelector(Model),
            ClickAction::AiSelectSandbox(d.ai.sandbox.toggled()),
            ClickAction::AiToggleSelector(crate::state::ai_state::AiSelector::Plugins),
        ]
        .map(|action| scene.hitboxes.iter().find(|h| h.action == action).unwrap());
        assert!(targets.iter().all(|h| h.w > 0.0 && h.y == targets[0].y));
        assert!(
            targets
                .windows(2)
                .all(|pair| pair[0].x + pair[0].w < pair[1].x)
        );
    }
    for kind in [Provider, Model, Permission] {
        let items = crate::ui::ai_tab::selector_items(&d.ai, kind, d.theme.ui_config.language);
        assert!(!items.is_empty());
        assert!(items.iter().all(|item| matches!(
            (kind, item.action),
            (Provider, ClickAction::AiSelectBackend(_))
                | (Model, ClickAction::AiSelectModel(_))
                | (Permission, ClickAction::AiSelectSandbox(_))
        )));
    }
}

#[test]
fn model_button_fits_label_without_shifting_selectors() {
    use crate::state::ai_state::AiSelector::{Model, Permission, Provider};
    let mut d = test_domain();
    d.drawer.active_tab = TabId::Ai;
    d.drawer.width = 440;
    d.drawer.height = 800;
    d.ai.cli_backend = "codex".into();
    let mut targets = |label: &str| {
        d.ai.profile.codex_model = Some(label.into());
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        [Provider, Model, Permission].map(|kind| {
            let action = if kind == Permission {
                ClickAction::AiSelectSandbox(d.ai.sandbox.toggled())
            } else {
                ClickAction::AiToggleSelector(kind)
            };
            let h = scene.hitboxes.iter().find(|h| h.action == action).unwrap();
            (h.x + h.w * 0.5, h.y, h.w, h.h)
        })
    };
    let [provider, short, permission] = targets("gpt-5");
    let [left, long, right] = targets(&"long-model".repeat(8));
    assert_eq!((provider, permission), (left, right));
    assert!(short.2 < long.2);
    assert!((short.0 - long.0).abs() < 0.01);
    assert_eq!((short.1, short.3), (long.1, long.3));
}

#[test]
fn activity_footer_targets_pages_and_accessible_rows() {
    use crate::config::UiLanguage;
    use crate::services::agent_metrics::activity::sample_feed;
    use crate::state::control_state::DashboardPage;
    use crate::ui::ClickAction::{ActivityTask, DashboardOffset, OpenActivity, OpenDashboard};
    use neuzot_ui::accessibility::{Frame, Rect};
    for lang in [UiLanguage::Ko, UiLanguage::En] {
        for width in [360, 440, 600, 1400] {
            for scale in [1, 2] {
                let mut d = test_domain();
                d.drawer.drawer_focused = true;
                d.drawer.active_tab = TabId::Ai;
                d.drawer.drawer_width = width;
                d.drawer.sidebar_open = true;
                d.drawer.height = 800;
                d.drawer.scale = scale;
                d.theme.ui_config.language = lang;
                d.control.status.activity = vec![("Codex", 0)];
                for compact in [true, false] {
                    d.drawer.compact = compact;
                    d.drawer.width = d.drawer.dock_width();
                    let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                    let hit = |a| scene.hitboxes.iter().find(|h| h.action == a)
                        .unwrap_or_else(|| panic!("{a:?} at {width}, {scale}, {compact}"));
                    let recent = hit(OpenActivity);
                    let stats = hit(OpenDashboard);
                    let git = hit(ClickAction::Git(crate::state::git_files::Action::Open(None, false)));
                    assert!(recent.h >= 23.99 && stats.h >= 23.99 && git.h >= 23.99);
                    assert!(recent.y + recent.h <= git.y + 0.01);
                    assert!(git.x + git.w <= stats.x + 0.01 || git.y + git.h <= stats.y + 0.01);
                    let mut frame = Frame::window("footer", Rect::ZERO);
                    crate::accessibility::build(&d, &scene, &mut frame);
                    let button = frame.node(frame.id("OpenActivity").unwrap());
                    assert_eq!(button.label(), Some(lang.pick("최근 에이전트 활동 열기", "Open recent agent activity")));
                }
                d.ai.dashboard_return = Some((TabId::Ai, false, true));
                d.control.dashboard_page = DashboardPage::Activity;
                d.control.activity.feed = Some(sample_feed(1..=60));
                let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                assert!(d.active_input().is_none());
                let rows = scene.hitboxes.iter().filter(|h| matches!(h.action, ActivityTask(_))).count();
                assert!(rows > 1 && scene.hitboxes.iter().any(|h| h.action == DashboardOffset(rows)));
                let mut frame = Frame::window("activity", Rect::ZERO);
                crate::accessibility::build(&d, &scene, &mut frame);
                let task = frame.node(frame.id("ActivityTask(1)").unwrap());
                assert!(task.label().unwrap().contains("작업 1"));
                d.control.activity.detail = d.control.activity.find(1).cloned();
                let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                assert!(scene.texts.iter().any(|t| t.text.contains("1,234,567")));
                assert!(scene.texts.iter().any(|t| t.text == lang.pick("요청", "Request")));
                assert!(scene.hitboxes.iter().any(|h| matches!(h.action, DashboardOffset(_))));
                assert!(!scene.hitboxes.iter().any(|h| matches!(h.action, ActivityTask(_))));
            }
        }
    }
}

#[test]
fn dashboard_exposes_localized_graphs_once_and_preserves_the_draft() {
    use crate::config::UiLanguage;
    use crate::services::agent_metrics::sample_report;
    use crate::state::control_state::DashboardPage;
    use neuzot_ui::accessibility::{Frame, Rect, Role};
    let mut d = test_domain();
    d.drawer.active_tab = TabId::Ai;
    d.drawer.anim_tab_pos = TabId::Ai.index() as f32;
    d.drawer.drawer_focused = true;
    d.ai.input.text = "남아 있는 초안".into();
    d.ai.dashboard_return = Some((TabId::Ai, false, true));
    d.control.report = Some(Box::new(sample_report()));
    for (width, height, lang) in [(370, 800, UiLanguage::En), (1400, 2160, UiLanguage::Ko)] {
        d.drawer.width = width;
        d.drawer.height = height;
        d.drawer.sidebar_open = width == 1400;
        d.theme.ui_config.language = lang;
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        assert!(d.active_input().is_none());
        assert_eq!(d.ai.input.text, "남아 있는 초안");
        let mut frame = Frame::window("dashboard", Rect::ZERO);
        crate::accessibility::build(&d, &scene, &mut frame);
        let panel = frame.node(frame.id("panel.Ai").unwrap());
        for page in DashboardPage::MAIN {
            let id = frame.id(&format!("DashboardPage({page:?})")).unwrap();
            assert_eq!(panel.children().iter().filter(|child| **child == id).count(), 1);
            assert_eq!(frame.node(id).role(), Role::Tab);
            assert_eq!(frame.node(id).label(), Some(crate::ui::dashboard::page_title(page, lang)));
        }
    }
}

#[test]
fn accessible_tabs_and_private_auth_input() {
    use neuzot_ui::accessibility::{Frame, Rect, Role};
    let mut d = test_domain();
    d.drawer.height = 800;
    d.drawer.drawer_focused = true;
    for tab in TabId::ALL {
        d.drawer.active_tab = tab;
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        let mut f = Frame::window("probe", Rect::ZERO);
        crate::accessibility::build(&d, &scene, &mut f);
        let tabs = f.node(f.id("tabs").unwrap()).children();
        assert_eq!(tabs.len(), TabId::ALL.len());
        for (i, id) in tabs.iter().enumerate() {
            assert_eq!(f.node(*id).role(), Role::Tab);
            assert_eq!(f.node(*id).is_selected(), Some(i == tab.index()));
        }
    }
    d.drawer.active_tab = TabId::Ai;
    d.ai = AiState::new("agy".into());
    d.ai.input.text = "한글".into();
    d.ai.input.cursor = 6;
    for auth in [false, true] {
        if auth {
            d.ai.gen_id = 5;
            d.ai.generating = true;
            assert!(d.ai.push_stderr(
                5,
                "Open this URL: https://accounts.google.com/o/oauth2/auth?code=1\nEnter code: "
            ));
            assert!(d.ai.is_waiting_auth_code());
        }
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        let mut f = Frame::window("probe", Rect::ZERO);
        crate::accessibility::build(&d, &scene, &mut f);
        assert_eq!(f.id("ai.input").is_none(), auth);
        assert_eq!(f.id("ai.input.text").is_none(), auth);
        if let Some(id) = f.id("ai.input") {
            assert_eq!(
                f.node(id).text_selection().unwrap().focus.character_index,
                2
            );
        }
    }
}

#[test]
fn sidebar_context_keeps_targets_stable_and_limits_notification_details() {
    use crate::services::control_backend::NotificationItem;
    use neuzot_device_controls::media::MediaSnapshot;
    use ClickAction::*;
    use crate::state::control_state::SidebarPage as Page;
    let mut d = test_domain();
    d.drawer.sidebar_open = true;
    d.drawer.font_size = 32.;
    d.control.sidebar_time = "16:40".into();
    d.control.sidebar_date = "12.13 일".into();
    d.control.snapshot.notifications.push(NotificationItem {
        timestamp_unix: 0,
        id: 1,
        app_name: "Mail".into(),
        desktop_entry: String::new(),
        summary: "Hello".into(),
        body: "private".into(),
    });
    d.control.snapshot.media = Some(MediaSnapshot {
        status: "Playing".into(),
        player: "Music".into(),
        title: "Track".into(),
        artist: "Artist".into(),
    });
    for (width, sidebar) in [
        (360, 80),
        (440, 120),
        (600, 200),
        (900, 275),
        (1000, 300),
        (1400, 360),
    ] {
        for scale in [1, 2] {
            d.drawer.width = width;
            d.drawer.height = if width == 1400 { 2160 } else { 720 };
            d.drawer.scale = scale;
            assert_eq!(d.drawer.sidebar_width(), sidebar);
            let mut previous = None;
            let preview = SidebarNotification(d.control.notification_key(0));
            for hover in [None, Some(preview)] {
                d.drawer.hovered_action = hover;
                let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                let get = |a| scene.hitboxes.iter().find(|h| h.action == a).unwrap();
                let play = get(ControlMediaPlayPause);
                let bounds = (play.x, play.y, play.w, play.h);
                if let Some(old) = previous {
                    assert_eq!(old, bounds);
                }
                previous = Some(bounds);
                let alerts = get(SidebarPage(Page::Alerts));
                let calendar = get(SidebarPage(Page::Calendar));
                assert!(alerts.y >= play.y + play.h - 0.01);
                assert!(alerts.x + alerts.w <= calendar.x + 0.01);
                let item = get(preview);
                assert!(item.y >= alerts.y + alerts.h - 0.01);
                assert!(item.y + item.h <= get(SidebarAlerts).y + 0.01);
                let count = scene.texts.iter().find(|t| {
                    t.text == "1" && t.top >= alerts.y * scale as f32
                }).unwrap();
                assert!(count.bold);
                assert!(count.left + count.width <= (alerts.x + alerts.w) * scale as f32);
                assert!(!scene.hitboxes.iter().any(|h| h.action == ToggleSidebar));
                assert!(!scene.hitboxes.iter().any(|h| h.action == OpenSidebarMenu));
                assert!(!scene.texts.iter().any(|t| t.text == "⋯" && t.left < sidebar as f32 * scale as f32));
                assert_eq!(
                    scene.texts.iter().any(|t| t.text == "12.13 일"),
                    width >= 600
                );
                assert!(!scene.texts.iter().any(|t| t.text.contains("private")));
                assert!(scene.texts.iter().any(|t| t.text == "Hello"));
                if width == 1400 {
                    assert!(play.h >= 60.);
                    assert!(
                        scene
                            .texts
                            .iter()
                            .any(|t| t.text == "16:40" && t.font_size >= 36. * scale as f32)
                    );
                }
            }
        }
    }
}

#[test]
fn compact_alerts_keep_the_header_and_show_only_three_summaries() {
    use crate::config::UiLanguage;
    use crate::services::control_backend::NotificationItem;
    use neuzot_device_controls::media::MediaSnapshot;
    let tab = ClickAction::SidebarPage(crate::state::control_state::SidebarPage::Alerts);
    let mut d = test_domain();
    d.drawer.enter_compact();
    d.drawer.width_preset = 2;
    d.drawer.width = 360;
    d.drawer.height = 2160;
    d.drawer.font_size = 32.;
    for lang in [UiLanguage::Ko, UiLanguage::En] {
        d.theme.ui_config.language = lang;
        d.control.snapshot.media = None;
        d.control.snapshot.notifications.clear();
        let empty = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        let header = empty.hitboxes.iter().find(|h| h.action == tab).unwrap();
        assert!(empty.texts.iter().any(|t| t.text == lang.pick("알림", "Alerts")));
        d.control.snapshot.media = Some(MediaSnapshot {
            status: "Playing".into(), player: "Music".into(), title: "Track".into(), artist: "Artist".into(),
        });
        d.control.snapshot.notifications = (0..20).map(|id| NotificationItem {
            id, timestamp_unix: u64::MAX, app_name: "Mail".into(), desktop_entry: String::new(),
            summary: format!("Message {id}"), body: "private".into(),
        }).collect();
        let full = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        let alerts = full.hitboxes.iter().find(|h| h.action == tab).unwrap();
        assert_eq!(header.y, alerts.y);
        let view_all = full.hitboxes.iter().find(|h| h.action == ClickAction::SidebarAlerts).unwrap();
        let rows: Vec<_> = full.hitboxes.iter()
            .filter(|h| matches!(h.action, ClickAction::SidebarNotification(_))).collect();
        assert_eq!(rows.len(), 3);
        for (i, row) in rows.iter().enumerate() {
            assert_eq!(row.action, ClickAction::SidebarNotification(d.control.notification_key(i)));
            assert!(row.y + row.h <= rows.get(i + 1).copied().unwrap_or(view_all).y + 0.01);
        }
        let has = |text: &str| full.texts.iter().any(|t| t.text == text);
        assert!(has("20+") && has(lang.pick("방금", "Now")));
        assert!(has("Message 0") && has("Message 1") && has("Message 2"));
        assert!(!has("Message 3") && !has("private"));
        let footer = full.texts.iter().find(|t| t.text == lang.pick("모두 보기  ›", "View all  ›")).unwrap();
        assert!(footer.top + footer.height <= (view_all.y + view_all.h) * d.drawer.scale as f32);
    }
}

#[test]
fn sidebar_calendar_fits_six_weeks_and_does_not_cover_other_controls() {
    use crate::config::UiLanguage;
    use crate::state::{calendar::Navigation, control_state::SidebarPage as Page};
    use neuzot_ui::accessibility::{Frame, Rect, Role};
    use neuzot_ui::glass::IconSource;
    use ClickAction::*;

    let mut d = test_domain();
    d.drawer.sidebar_open = true;
    d.drawer.font_size = 32.;
    d.control.sidebar_time = "23:58".into();
    d.control.sidebar_date = "05.15 Fri".into();
    d.control.calendar.set_today(2026, 5, 15);
    d.control.sidebar_page = Page::Calendar;
    d.control.snapshot.notifications = (0..20).map(|_| serde_json::from_str(
        r#"{"app_name":"Mail","summary":"Hidden preview"}"#,
    ).unwrap()).collect();
    d.comp.windows = (1..=9).map(|workspace| crate::comp_ipc::OpenWindow {
        id: workspace as u64, workspace, ..Default::default()
    }).collect();
    for lang in [UiLanguage::Ko, UiLanguage::En] {
        d.theme.ui_config.language = lang;
        for (mode, icon, theme_label) in [
            (ThemeMode::Dark, "sun", lang.pick("밝게 전환", "Switch to light mode")),
            (ThemeMode::Light, "moon", lang.pick("어둡게 전환", "Switch to dark mode")),
        ] {
            d.theme.theme = Theme::from_mode(mode);
            for compact in [false, true] {
                d.drawer.compact = compact;
                for width in [360, 440, 600, 900, 1400] {
                    d.drawer.drawer_width = width;
                    d.drawer.width = d.drawer.dock_width();
                    for scale in [1, 2] {
                        d.drawer.scale = scale;
                        d.drawer.height = 560;
                        let s = scale as f32;
                        let sw = d.drawer.sidebar_width() as f32;
                        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                        let hit = |action| scene.hitboxes.iter().find(|h| h.action == action)
                            .unwrap_or_else(|| panic!("{action:?} {lang:?} {width} {scale} {compact}"));
                        let mut frame = Frame::window("sidebar", Rect::ZERO);
                        crate::accessibility::build(&d, &scene, &mut frame);
                        let tab = frame.node(frame.id("SidebarPage(Calendar)").unwrap());
                        assert_eq!(tab.label(), Some(lang.pick("달력", "Calendar")));
                        assert_eq!(tab.role(), Role::Tab);
                        assert_eq!(tab.is_selected(), Some(true));
                        assert_eq!(frame.node(frame.id("ToggleLightDark").unwrap()).label(), Some(theme_label));
                        assert!(scene.icons.iter().any(|i| matches!(i.source,
                            IconSource::Lucide { name, .. } if name == icon)));
                        assert!(!scene.hitboxes.iter().any(|h| matches!(
                            h.action, SidebarAlerts | SidebarNotification(_)
                        )));
                        assert!(!scene.texts.iter().any(|t| t.text == "Hidden preview"));
                        let theme = hit(ToggleLightDark);
                        if compact {
                            assert!(theme.x + theme.w <= hit(ToggleCompact).x + 0.01);
                            assert!(scene.texts.iter().any(|t| t.text.contains(lang.pick("열기", "Open"))));
                        }
                        assert!(scene.texts.iter().any(|t| t.text == "23:58"));
                        let controls = [ToggleLightDark, SidebarPage(Page::Alerts), SidebarPage(Page::Calendar),
                            Calendar(Navigation::Previous), Calendar(Navigation::Today), Calendar(Navigation::Next)];
                        for (i, action) in controls.iter().enumerate() {
                            let a = hit(*action);
                            assert!(a.x >= 0. && a.x + a.w <= sw + 0.01 && a.w >= 23.99 && a.h >= 23.99, "{a:?}");
                            for other in &controls[..i] {
                                let b = hit(*other);
                                assert!(a.x + a.w <= b.x + 0.01 || b.x + b.w <= a.x + 0.01
                                    || a.y + a.h <= b.y + 0.01 || b.y + b.h <= a.y + 0.01,
                                    "{a:?} overlaps {b:?}");
                            }
                        }
                        let nav = hit(Calendar(Navigation::Today));
                        let bottom = scene.hitboxes.iter().find(|h| h.action == OpenDashboard)
                            .map_or(d.drawer.height as f32, |h| h.y);
                        let days: Vec<_> = scene.texts.iter().filter(|t| t.left < sw * s
                            && t.top >= (nav.y + nav.h) * s - 0.01 && t.top < bottom * s
                            && t.text.parse::<u32>().is_ok()).collect();
                        assert_eq!(days.len(), 31, "{lang:?} {width} {scale} {compact}");
                        for (i, t) in days.iter().enumerate() {
                            assert_eq!(t.text, (i + 1).to_string());
                            assert_eq!(t.bold, i == 14);
                            assert!(t.font_size >= 10. * s && t.width >= 1.18 * t.font_size);
                            assert!(t.left >= 0.);
                            assert!(t.left + t.width <= sw * s && t.top + t.height <= bottom * s);
                        }
                        assert!(days[30].left < days[0].left && days[30].top > days[29].top);
                    }
                }
            }
        }
    }
}

#[test]
fn notification_history_exposes_distinct_actions_for_every_page() {
    use crate::config::UiLanguage;
    use crate::state::{control_state::ControlSection, kbd_state::SystemSubTab};
    use neuzot_ui::accessibility::{Frame, Rect};

    let mut d = test_domain();
    d.drawer.active_tab = TabId::System;
    d.drawer.anim_tab_pos = TabId::System.index() as f32;
    d.drawer.sidebar_open = true;
    d.drawer.font_size = 32.;
    d.kbd.system_tab = SystemSubTab::Control;
    d.control.visible = true;
    d.control.set_section(ControlSection::Notifications);
    d.control.update_notifications((0..20).map(|index| serde_json::from_value(serde_json::json!({
        "id": 1, "app_name": format!("Mail{index}"), "summary": "Summary", "body": "Private"
    })).unwrap()).collect());
    for lang in [UiLanguage::Ko, UiLanguage::En] {
        d.theme.ui_config.language = lang;
        for index in 0..20 {
            d.drawer.width = [320, 360, 440, 600, 900, 1400][index % 6];
            d.drawer.height = if index < 12 { 560 } else { 800 };
            d.control.snapshot.media = (index < 6).then(|| neuzot_device_controls::media::MediaSnapshot {
                title: "Track".into(), artist: "Artist".into(), player: "Music".into(), status: "Playing".into(),
            });
            d.control.selected = index;
            let key = d.control.notification_key(index);
            let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
            let mut f = Frame::window("alerts", Rect::ZERO);
            crate::accessibility::build(&d, &scene, &mut f);
            let action = ClickAction::ControlNotification(key);
            let id = f.id(&format!("{action:?}")).unwrap_or_else(|| panic!(
                "No visible row for {lang:?} {}x{} index {index}", d.drawer.width, d.drawer.height,
            ));
            let node = f.node(id);
            let label = node.label().unwrap();
            assert!(label.contains(&format!("Mail{index}")) && !label.contains("Private"));
            assert!(label.starts_with(lang.pick("알림", "Notification")));
            assert!(scene.hitboxes.iter().any(|h| h.action == ClickAction::ControlToggleDnd));
            for hit in scene.hitboxes.iter().filter(|h| matches!(h.action, ClickAction::ControlNotification(_))) {
                let center = (hit.x + hit.w * 0.5, hit.y + hit.h * 0.5);
                assert_eq!(scene.hitboxes.iter().filter(|h| h.contains(center.0, center.1)).count(), 1);
            }
            assert!(scene.hitboxes.iter().any(|h| h.action == ClickAction::SidebarNotification(
                d.control.notification_key(0)
            )));
        }
    }
}

#[test]
fn header_icons_stay_centered_in_their_click_targets_during_hover() {
    use neuzot_ui::glass::IconSource;
    use crate::state::drawer::DrawerSide;
    use ClickAction::{ToggleDrawerSide, ToggleSidebar};
    let mut d = test_domain();
    d.drawer.height = 800;
    d.drawer.side = DrawerSide::Left;
    for (width, open) in [(360, false), (440, true), (1400, true)] {
        d.drawer.width = width;
        d.drawer.sidebar_open = open;
        for scale in [1, 2] {
            d.drawer.scale = scale;
            let s = scale as f32;
            for (action, glyph) in [(ToggleSidebar, "menu"), (ToggleDrawerSide, "panel-right")] {
                if open && action == ToggleSidebar {
                    continue;
                }
                let mut previous = None;
                for hover in [None, Some(action)] {
                    d.drawer.hovered_action = hover;
                    let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                    let hit = scene.hitboxes.iter().find(|h| h.action == action).unwrap();
                    let icon = scene.icons.iter().find(|icon| {
                        matches!(icon.source, IconSource::Lucide { name, .. } if name == glyph)
                    }).unwrap();
                    let bounds = [hit.x, hit.y, hit.w, hit.h];
                    if let Some(idle) = previous {
                        assert_eq!(bounds, idle);
                    }
                    previous = Some(bounds);
                    assert!(icon.size <= hit.w.min(hit.h) * s);
                    assert!((icon.left + icon.size * 0.5 - (hit.x + hit.w * 0.5) * s).abs() < 0.01);
                    assert!((icon.top + icon.size * 0.5 - (hit.y + hit.h * 0.5) * s).abs() < 0.01);
                }
            }
        }
    }
}

#[test]
fn minimap_uses_the_window_icon_without_choosing_between_duplicate_launchers() {
    use crate::apps::AppEntry;
    use crate::comp_ipc::OpenWindow;
    use crate::state::apps_state::window_app;
    use neuzot_ui::glass::IconSource;

    let mut d = test_domain();
    d.drawer.sidebar_open = true;
    let id = "org.example.Editor";
    d.comp.windows = vec![OpenWindow {
        id: 7, workspace: 1, app_id: id.into(), ..Default::default()
    }];
    d.apps.cached_icon_theme = d.theme.theme.icon_theme.clone();
    d.apps.icon_path_cache.insert(id.into(), Some("window.png".into()));
    for name in ["native", "flatpak"] {
        d.apps.all_apps.push(AppEntry {
            id: name.into(),
            startup_wm_class: id.into(),
            icon: name.into(),
            ..Default::default()
        });
        d.apps.icon_path_cache.insert(name.into(), Some(format!("{name}.png").into()));
    }

    assert!(window_app(&d.apps.all_apps, id).is_none());
    let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
    assert!(scene.hitboxes.iter().any(|h| h.action == ClickAction::MapFocus(7)));
    assert!(scene.icons.iter().any(|i| matches!(&i.source,
        IconSource::File(path) if path.ends_with("window.png")
    )));
}

#[test]
fn minimap_icon_keeps_its_target_and_has_no_idle_disc() {
    use crate::comp_ipc::OpenWindow;
    use neuzot_ui::glass::IconSource;
    let mut d = test_domain();
    d.drawer.sidebar_open = true;
    d.drawer.anim_hover_t = 1.;
    d.apps.all_apps = vec![crate::apps::AppEntry {
        id: "probe".into(),
        icon: "probe".into(),
        ..Default::default()
    }];
    d.comp.windows = vec![OpenWindow {
        id: 7, workspace: 1, app_id: "probe".into(), ..Default::default()
    }];
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        d.theme.theme = Theme::from_mode(mode);
        d.apps.cached_icon_theme = d.theme.theme.icon_theme.clone();
        d.apps.icon_path_cache.insert("probe".into(), Some("probe.png".into()));
        for (width, height) in [(440, 800), (1400, 2160)] {
            d.drawer.width = width;
            d.drawer.height = height;
            for scale in [1, 2] {
                d.drawer.scale = scale;
                let mut idle = None;
                for (focus, hover) in [(false, false), (false, true), (true, false), (true, true)] {
                    d.comp.windows[0].is_focused = focus;
                    d.drawer.hovered_action = hover.then_some(ClickAction::MapFocus(7));
                    let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                    let hit = scene.hitboxes.iter().find(|h| h.action == ClickAction::MapFocus(7)).unwrap();
                    let icon = scene.icons.iter().find(|i| matches!(i.source, IconSource::File(_))).unwrap();
                    let geometry = [hit.x, hit.y, hit.w, hit.h, icon.left, icon.top, icon.size];
                    assert_eq!(*idle.get_or_insert(geometry), geometry);
                    let cx = (hit.x + hit.w * 0.5) * scale as f32;
                    let cy = (hit.y + hit.h * 0.5) * scale as f32;
                    let disc = scene.capsules.iter().any(|c| {
                        let [x, y, w, h] = c.rect;
                        (w - h).abs() < 0.01 && (x + w * 0.5 - cx).abs() < 0.01
                            && (y + h * 0.5 - cy).abs() < 0.01
                    });
                    assert_eq!(disc, focus || hover);
                }
            }
        }
    }
}

#[test]
fn keyhub_actions_fit_both_sidebar_widths() {
    use crate::state::{kbd_state::SystemSubTab, keyhub::{Action, Browser, Section}};
    use neuzot_shell_common::keyhub::{Provider, credentials::Status};
    let mut d = test_domain();
    d.drawer.active_tab = TabId::System;
    d.drawer.sidebar_open = true;
    d.kbd.system_tab = SystemSubTab::KeyHub;
    d.hub.section = Section::Providers;
    d.hub.snapshot.providers = ["Codex", "Antigravity", "Gemini", "Claude"]
        .into_iter()
        .map(|name| Provider {
            id: name.to_lowercase(), name: name.into(), installed: name != "Claude",
        }).collect();
    use crate::config::UiLanguage;
    for lang in [UiLanguage::Ko, UiLanguage::En] {
        d.theme.ui_config.language = lang;
        for (width, height) in [(440, 800), (1400, 2160)] {
            d.drawer.width = width;
            d.drawer.height = height;
            for scale in [1, 2] {
                d.drawer.scale = scale;
                for (status, count) in [
                    (Status::Inactive, 16), (Status::Locked, 17), (Status::Unavailable, 16),
                    (Status::Ready(vec!["codex".into(), "claude".into()]), 22)
                ] {
                    d.hub.stores.personal = status;
                    let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                    let buttons: Vec<_> = scene.hitboxes.iter()
                        .filter(|h| matches!(h.action, ClickAction::KeyHub(_))).collect();
                    assert_eq!(buttons.len(), count, "{width} {scale} {lang:?} {:?}", d.hub.stores.personal);
                    d.hub.section = Section::Browsers;
                    d.hub.browsers = vec![Browser::FirefoxDev, Browser::Brave, Browser::Chromium];
                    let browsers = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                    for browser in &d.hub.browsers {
                        for action in [Action::Accounts(*browser), Action::SiteData(*browser)] {
                            assert!(browsers.hitboxes.iter().any(|h| h.action == ClickAction::KeyHub(action)));
                            assert!(browsers.texts.iter().any(|t| t.text == action.label(lang)));
                        }
                    }
                    d.hub.section = Section::Providers;
                    if count == 22 {
                        d.hub.section = Section::Personal;
                        use neuzot_shell_common::keyhub::credentials::{Entry, PasswordVersion, PersonalSummary};
                        d.hub.stores.details = crate::state::keyhub::Details::Personal(vec![
                            PersonalSummary {
                                entry: Entry {id: 42, revision: 2, kind: "password".into(), name: "Long name ".repeat(12), account: "me@example.invalid".into(), site: "mail.example.invalid".into()},
                                previous: vec![PasswordVersion {revision: 1, replaced: crate::state::keyhub::now(), expires: crate::state::keyhub::now() + 86400}],
                            },
                            PersonalSummary {
                                entry: Entry {id: 67, revision: 1, kind: "token".into(), name: "Test".into(), account: String::new(), site: String::new()},
                                previous: vec![],
                            },
                        ]);
                        let personal = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                        for action in [Action::Section(Section::Providers), Action::Section(Section::Personal), Action::AddPassword, Action::AddToken, Action::EditItem(42), Action::ViewItem(42), Action::ViewPrevious(42, 1), Action::DeleteItem(67), Action::LockVault] {
                            assert!(personal.hitboxes.iter().any(|h| h.action == ClickAction::KeyHub(action)));
                            assert!(personal.texts.iter().any(|t| t.text == action.label(lang)));
                        }
                        d.hub.section = Section::Providers;
                    }
                    if count == 22 {
                        for a in [Action::ReplaceKey(0), Action::AddKey(1), Action::RemoveKey(3)] {
                            assert!(buttons.iter().any(|h| h.action == ClickAction::KeyHub(a)));
                            assert!(scene.texts.iter().any(|t| t.text == a.label(lang)));
                        }
                    }
                    if lang == UiLanguage::En {
                        for text in &scene.texts {
                            assert!(text.text == "한국어" || !text.text.chars().any(|c| ('가'..='힣').contains(&c)), "{}", text.text);
                        }
                    }
                    assert_eq!(scene.texts.iter().filter(|t| t.text == lang.pick("설치됨", "Installed")).count(), 3);
                    assert!(scene.texts.iter().any(|t| t.text == lang.pick("미설치", "Not installed")));
                    assert!(buttons.iter().any(|h| h.action == ClickAction::KeyHub(Action::Login(3))));
                    for (i, a) in buttons.iter().enumerate() {
                        assert!(a.x >= 0. && a.x + a.w <= width as f32 && a.y + a.h <= height as f32);
                        for b in &buttons[i+1..] {
                            assert!(a.x+a.w <= b.x || b.x+b.w <= a.x || a.y+a.h <= b.y || b.y+b.h <= a.y);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn english_app_search_uses_a_short_placeholder_in_the_compact_drawer() {
    let mut d = test_domain();
    d.theme.ui_config.language = crate::config::UiLanguage::En;
    d.drawer.active_tab = TabId::Files;
    d.drawer.sidebar_open = true;
    d.drawer.width = 440;
    d.drawer.height = 800;
    for scale in [1, 2] {
        d.drawer.scale = scale;
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        assert!(scene.texts.iter().any(|t| t.text == "Search"));
    }
}


#[test]
fn control_sections_follow_shell_language() {
    use crate::config::UiLanguage::{Ko, En};
    use crate::state::control_state::ControlSection;
    let mut d = test_domain();
    d.drawer.width = 760;
    d.drawer.height = 510;
    d.drawer.font_size = 13.;
    for lang in [Ko, En] {
        d.theme.ui_config.language = lang;
        for section in ControlSection::ALL {
            d.control.section = section;
            d.drawer.active_tab = TabId::System;
            d.kbd.system_tab = crate::state::kbd_state::SystemSubTab::Control;
            let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
            assert!(scene.hitboxes.iter().any(|h| h.action == ClickAction::ControlRefresh));
            assert!(scene.texts.iter().any(|t| t.text == section.label(lang)));
        }
    }
}

#[test]
fn control_panel_keeps_all_section_targets_inside_drawer() {
    use crate::config::UiLanguage;
    use crate::state::{control_state::ControlSection, kbd_state::SystemSubTab};
    let mut d = test_domain();
    d.drawer.active_tab = TabId::System;
    d.drawer.anim_tab_pos = TabId::System.index() as f32;
    d.kbd.system_tab = SystemSubTab::Control;
    d.drawer.font_size = 20.;
    for lang in [UiLanguage::Ko, UiLanguage::En] {
        d.theme.ui_config.language = lang;
        for (w, h) in [(320, 560), (440, 800), (1400, 2160)] {
            d.drawer.width = w;
            d.drawer.height = h;
            for scale in [1, 2] {
                d.drawer.scale = scale;
                for sidebar in [false, true] {
                    d.drawer.sidebar_open = sidebar;
                    for section in ControlSection::ALL {
                        // Exercise both the entering frame and settled layout.
                        d.drawer.anim_tab_pos = if section == ControlSection::Audio {
                            0.
                        } else {
                            TabId::System.index() as f32
                        };
                        d.control.set_section(section);
                        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                        let mut sections = 0;
                        for hit in &scene.hitboxes {
                            if matches!(hit.action, ClickAction::ControlSelectSection(_)) {
                                sections += 1;
                                assert!(hit.x >= 0. && hit.x + hit.w <= w as f32 + 0.01
                                    && hit.y >= 0. && hit.y + hit.h <= h as f32, "{hit:?}");
                            }
                        }
                        assert_eq!(sections, 5, "{lang:?} {w} {scale} {sidebar}");
                        if section == ControlSection::Notifications {
                            assert!(scene.hitboxes.iter().any(|hit| hit.action == ClickAction::ControlClearNotifications),
                                "{lang:?} {w} {scale} {sidebar}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn memo_list_and_editor_share_the_drawer_language_and_keep_distinct_accessible_inputs() {
    use crate::config::UiLanguage::{Ko, En};
    use neuzot_ui::accessibility::{Frame, Rect, Role};

    let mut d = test_domain();
    d.drawer.active_tab = TabId::Memo;
    d.drawer.width = 320;
    d.drawer.height = 560;
    d.drawer.sidebar_open = true;
    for lang in [Ko, En] {
        d.memo.prefs = Default::default();
        d.theme.ui_config.language = lang;
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        let new = scene.hitboxes.iter().find(|h| h.action == ClickAction::MemoNew).unwrap();
        let (x, _, w, _, _) = d.drawer.active_input_box.unwrap();
        assert!(x + w <= new.x * d.drawer.scale as f32);
        let mut f = Frame::window("memo", Rect::ZERO);
        crate::accessibility::build(&d, &scene, &mut f);
        let search = f.node(f.id("memo.search").unwrap());
        assert_eq!(search.role(), Role::SearchInput);
        assert_eq!(search.label(), Some(lang.pick("메모 검색", "Search memos")));

        assert!(d.memo.new_note());
        let scene = build_drawer_scene(&mut d, "조합", &mut StubTextMeasurer);
        assert!(scene.texts.iter().any(|t| t.text == "조합"));
        assert!(scene.desired_ime_rect.is_some());
        assert!(scene.hitboxes.iter().any(|h| h.action == ClickAction::MemoList));
        let mut f = Frame::window("memo", Rect::ZERO);
        crate::accessibility::build(&d, &scene, &mut f);
        assert!(f.id("memo.search").is_none());
        let editor = f.node(f.id(&format!("memo.editor.{:?}", d.memo.active_id())).unwrap());
        assert_eq!(editor.role(), Role::MultilineTextInput);
        assert_eq!(editor.label(), Some(lang.pick("메모 내용", "Memo text")));

        d.memo.editor.insert_text("# **제목**\n- [ ] 확인\n[링크](https://example.org)");
        d.memo.prefs.mode = crate::state::memo::Mode::Preview;
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        assert!(scene.desired_ime_rect.is_none());
        let mut f = Frame::window("memo", Rect::ZERO);
        crate::accessibility::build(&d, &scene, &mut f);
        assert!(f.id(&format!("memo.editor.{:?}", d.memo.active_id())).is_none());
        let document = f.node(f.id("memo.preview").unwrap());
        assert_eq!(document.role(), Role::Document);
        let text = document.value().unwrap();
        assert!(text.contains("제목") && text.contains("확인") && text.contains("링크"));
        assert!(!text.contains("**") && !text.contains("https://"));
        use crate::state::memo::Action;
        for (item, role) in [
            (Action::Task(d.memo.editor.text.find("[ ]").unwrap()), Role::CheckBox),
            (Action::Link(d.memo.editor.text.find("[링크]").unwrap()), Role::Link),
        ] {
            let action = ClickAction::Memo(item);
            assert_eq!(f.node(f.id(&format!("{action:?}")).unwrap()).role(), role);
        }
        d.memo = Default::default();
    }
}

#[test]
fn files_switch_is_compact_and_stable_across_sources_and_settings() {
    use crate::config::UiLanguage::{En, Ko};
    use crate::state::{apps_state::AppsViewMode, drawer::DrawerSide, files::{Action, Preference}, kbd_state::SystemSubTab};
    use neuzot_ui::{accessibility::{Frame, Rect, Role}, glass::IconSource};

    let check = |d: &mut DomainState| {
        let lang = d.theme.ui_config.language;
        let show = d.files.show_search;
        let width = d.drawer.width;
        let scale = d.drawer.scale;
        let s = scale as f32;
        let mut previous = None;
        for mode in AppsViewMode::ALL.into_iter().map(Some).chain([None]) {
            d.drawer.active_tab = if let Some(mode) = mode {
                d.apps.set_view_mode(mode);
                TabId::Files
            } else {
                TabId::System
            };
            d.drawer.anim_tab_pos = d.drawer.active_tab.index() as f32;
            d.drawer.anim_apps_view_t = d.apps.last_app_view.position();
            let scene = build_drawer_scene(d, "", &mut StubTextMeasurer);
            let mut frame = Frame::window("Files", Rect::ZERO);
            crate::accessibility::build(d, &scene, &mut frame);
            let controls: Vec<_> = scene.hitboxes.iter()
                .filter(|h| matches!(h.action, ClickAction::ShowApps | ClickAction::AppsSetViewMode(_))).collect();
            let files = d.apps.view_mode == AppsViewMode::Files;
            assert_eq!(controls.len(), if files { 2 } else { 4 });
            assert_eq!(controls[0].action, ClickAction::ShowApps);
            assert_eq!(controls[1].action, ClickAction::AppsSetViewMode(AppsViewMode::Files));
            for (i, title) in [lang.pick("앱", "Apps"), lang.pick("파일", "Files")].into_iter().enumerate() {
                let hit = controls[i];
                let node = frame.node(frame.id(&format!("{:?}", hit.action)).unwrap());
                assert_eq!(node.role(), Role::Tab);
                assert_eq!(node.is_selected(), Some((i == 1) == files));
                assert!(scene.texts.iter().any(|t| t.text == title && (t.left - hit.x * s).abs() < 0.01));
            }
            let mut right = d.drawer.sidebar_width() as f32;
            for hit in &controls {
                assert!(hit.w >= 24. && hit.h >= 24.);
                assert!(hit.x + 0.01 >= right && hit.y + hit.h <= 560.1, "{width} {hit:?}");
                right = hit.x + hit.w;
                assert!(right <= width as f32 + 0.01);
            }
            for (hit, target) in controls[2..].iter().zip([AppsViewMode::Grid, AppsViewMode::List]) {
                assert_eq!(hit.action, ClickAction::AppsSetViewMode(target));
                assert!(hit.x > controls[1].x + controls[1].w);
                assert!(scene.icons.iter().any(|i| {
                    matches!(i.source, IconSource::Lucide { name, .. } if name == target.icon())
                        && (i.left + i.size / 2. - (hit.x + hit.w / 2.) * s).abs() < 0.01
                        && (i.top + i.size / 2. - (hit.y + hit.h / 2.) * s).abs() < 0.01
                        && i.size <= 22. * s
                }));
                let node = frame.node(frame.id(&format!("{:?}", hit.action)).unwrap());
                assert_eq!(node.role(), Role::RadioButton);
                assert_eq!(node.label(), Some(target.label(lang)));
                assert_eq!(node.toggled(), Some((target == d.apps.view_mode).into()));
            }
            if let Some(mode) = mode {
                let position = (controls[0].x, controls[0].y);
                if let Some(last) = previous {
                    assert_eq!(last, position);
                }
                previous = Some(position);
                assert_eq!(d.drawer.active_input_box.is_some(), show);
                assert_eq!(scene.desired_ime_rect.is_some(), show);
                if let Some((x, y, w, _, _)) = d.drawer.active_input_box {
                    assert!(w > 0. && x + w <= width as f32 * s);
                    assert!(x >= right * s || y >= (controls[0].y + controls[0].h) * s);
                }
                if mode == AppsViewMode::Files {
                    for action in [Action::Home, Action::ToggleHidden, Action::Refresh, Action::TogglePreview] {
                        let control = scene.hitboxes.iter().find(|h| h.action == ClickAction::Files(action)).unwrap();
                        assert!(control.w >= 24. && control.h >= 24. && control.y >= controls[0].y + controls[0].h);
                    }
                }
                let file_input = format!("files.input.{}", d.files.input_epoch);
                assert_eq!(frame.id("apps.input").is_some(), show && mode != AppsViewMode::Files);
                assert_eq!(frame.id(&file_input).is_some(), show && mode == AppsViewMode::Files);
            } else {
                let menu = scene.hitboxes.iter().find(|h| h.action == ClickAction::SetSystemSubTab(SystemSubTab::Files)).unwrap();
                assert!(menu.w >= 24. && menu.h >= 24. && menu.x + menu.w <= width as f32 + 0.1);
                let mut bottom = controls[0].y + controls[0].h;
                for pref in Preference::ALL {
                    let action = ClickAction::SettingsFiles(pref);
                    let hit = scene.hitboxes.iter().find(|h| h.action == action).unwrap();
                    assert!(hit.y >= bottom - 0.01 && hit.w >= 24. && hit.h >= 24.);
                    bottom = hit.y + hit.h;
                    assert!(bottom <= 560.1 && hit.x + hit.w <= width as f32 + 0.1);
                    let node = frame.node(frame.id(&format!("{action:?}")).unwrap());
                    let label = scene.texts.iter().find(|t| t.text == pref.label(lang)).unwrap();
                    assert!(label.font_size >= 11. * s && label.left + label.width <= hit.x * s + 0.01,
                        "{width} {scale} {lang:?} {pref:?} label {}px", label.font_size / s);
                    assert_eq!(node.role(), Role::Switch);
                    assert_eq!(node.label(), Some(pref.label(lang)));
                    assert_eq!(node.toggled(), Some(pref.enabled(&d.files).into()));
                }
            }
        }
    };

    let mut d = test_domain();
    d.drawer.height = 560;
    d.drawer.drawer_focused = true;
    d.kbd.system_tab = SystemSubTab::Files;
    for (width, font) in [
        (320, 13.), (360, 32.), (400, 16.), (440, 20.), (480, 17.), (600, 32.), (900, 17.), (1400, 32.),
    ] {
        d.drawer.width = width;
        d.drawer.font_size = font;
        for (side, theme) in [(DrawerSide::Left, ThemeMode::Dark), (DrawerSide::Right, ThemeMode::Light)] {
            d.drawer.side = side;
            d.theme.theme = Theme::from_mode(theme);
            for scale in [1, 2] {
                d.drawer.scale = scale;
                for lang in [Ko, En] {
                    d.theme.ui_config.language = lang;
                    for (sidebar, show) in [(true, true), (true, false), (false, true), (false, false)] {
                        d.drawer.sidebar_open = sidebar;
                        d.files.show_search = show;
                        check(&mut d);
                    }
                }
            }
        }
    }
}

#[test]
fn files_switch_stays_in_bounds_while_sliding_in_from_either_side() {
    use crate::state::apps_state::AppsViewMode;
    let mut d = test_domain();
    d.drawer.active_tab = TabId::Files;
    d.drawer.width = 320;
    d.drawer.height = 560;
    d.theme.ui_config.inner_pad = 4.;
    for sidebar in [false, true] {
        d.drawer.sidebar_open = sidebar;
        for tab in [TabId::Ai, TabId::Memo] {
            d.drawer.anim_tab_pos = tab.index() as f32;
            for mode in AppsViewMode::ALL {
                d.apps.set_view_mode(mode);
                let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                let hit = scene.hitboxes.iter().find(|h|
                    h.action == ClickAction::AppsSetViewMode(AppsViewMode::Files)).unwrap();
                assert!(hit.x + hit.w <= d.drawer.width as f32 + 0.01);
                let (left, top, width, _, _) = d.drawer.active_input_box.unwrap();
                assert!(top >= hit.y + hit.h);
                assert!(left >= d.drawer.sidebar_width() as f32 && left + width <= d.drawer.width as f32);
            }
        }
    }
}

#[test]
fn hiding_search_never_hides_the_file_name_editor() {
    use crate::state::{apps_state::AppsViewMode, files::Action};
    let mut d = test_domain();
    d.drawer.active_tab = TabId::Files;
    d.apps.set_view_mode(AppsViewMode::Files);
    d.files.show_search = false;
    d.files.page.input.insert_text("private query");
    d.drawer.height = 800;
    for action in [Action::NewFile, Action::NewFolder, Action::Rename] {
        d.files.editing = Some(action);
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        assert!(d.drawer.active_input_box.is_some() && scene.desired_ime_rect.is_some());
        assert!(!scene.texts.iter().any(|t| t.text.contains("private query")));
        assert!(!scene.hitboxes.iter().any(|h| matches!(h.action, ClickAction::ShowApps | ClickAction::AppsSetViewMode(_))));
        assert!(d.active_input_mut().is_some());
    }
}

#[test]
fn file_controls_fit_both_languages_and_keep_their_accessible_names() {
    use crate::config::UiLanguage::{Ko, En};
    use crate::state::files::Action;
    use neuzot_file_system::Directory;
    use neuzot_ui::accessibility::{Frame, Rect, Role};

    // Use this crate's fixed source files rather than the user's home directory.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let (directory, entries) = Directory::read(root).unwrap();
    let mut d = test_domain();
    d.drawer.active_tab = TabId::Files;
    d.apps.set_view_mode(crate::state::apps_state::AppsViewMode::Files);
    d.drawer.anim_tab_pos = TabId::Files.index() as f32;
    d.drawer.sidebar_open = true;
    d.drawer.height = 560;
    d.drawer.drawer_focused = true;
    d.files.page.install(Some(directory), entries, None);
    d.files.page.input.insert_text("Cargo.toml");

    for lang in [Ko, En] {
        d.theme.ui_config.language = lang;
        for width in [320, 360, 440, 600, 900, 1400] {
            d.drawer.width = width;
            for scale in [1, 2] {
                d.drawer.scale = scale;
                for edit in [None, Some(Action::NewFolder), Some(Action::Rename), Some(Action::Trash)] {
                    d.files.editing = edit;
                    d.files.switch_input();
                    let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                    let mut frame = Frame::window("Files", Rect::ZERO);
                    crate::accessibility::build(&d, &scene, &mut frame);
                    let input = frame.id(&format!("files.input.{}", d.files.input_epoch));
                    assert_eq!(frame.id("files.context").is_some(), edit.is_some());
                    if edit == Some(Action::Trash) {
                        assert!(input.is_none() && d.drawer.active_input_box.is_none());
                    } else {
                        let node = frame.node(input.unwrap());
                        assert_eq!(node.label(), Some(d.files.input_label(lang)));
                        assert_eq!(node.role(), if edit.is_some() { Role::TextInput } else { Role::SearchInput });
                        assert!(scene.desired_ime_rect.is_some());
                    }
                    let hits: Vec<_> = scene.hitboxes.iter()
                        .filter(|h| matches!(h.action, ClickAction::Files(_))).collect();
                    let wanted = if edit.is_some() {
                        &[Action::Confirm, Action::Cancel][..]
                    } else {
                        &[Action::NewFile, Action::NewFolder, Action::Open, Action::Terminal,
                          Action::CopyPath, Action::Attach, Action::Rename, Action::Trash][..]
                    };
                    for action in wanted {
                        assert!(hits.iter().any(|h| h.action == ClickAction::Files(*action)), "{action:?}");
                    }
                    if edit.is_none() {
                        let mut right = 0.;
                        for action in [
                            Action::Open, Action::CopyPath, Action::Terminal,
                            Action::Attach, Action::Rename, Action::Trash,
                        ] {
                            let hit = hits.iter().find(|h| h.action == ClickAction::Files(action)).unwrap();
                            assert!(hit.x + 0.01 >= right && hit.w >= 23.99 && hit.h >= 24., "{hit:?}");
                            right = hit.x + hit.w;
                            if matches!(action, Action::Open | Action::Attach) {
                                let s = scale as f32;
                                assert!(scene.texts.iter().any(|t| t.text == action.label(lang)
                                    && t.font_size >= 11. * s
                                    && (t.left - hit.x * s).abs() < 0.01
                                    && (t.width - hit.w * s).abs() < 0.01));
                            }
                        }
                        let key = crate::accessibility::file_control_key(&d, Action::Attach);
                        let attach = frame.node(frame.id(&key).unwrap());
                        assert_eq!(attach.label(), Some(Action::Attach.label(lang)));
                        assert_eq!(attach.keyboard_shortcut(), Some("Ctrl+Shift+A"));
                    }
                    for (i, hit) in hits.iter().enumerate() {
                        assert!(hit.w > 0. && hit.h > 0. && hit.x >= d.drawer.sidebar_width() as f32
                            && hit.x + hit.w <= width as f32 + 0.1 && hit.y >= 0. && hit.y + hit.h <= 560.1,
                            "{width} {scale} {hit:?}");
                        for other in &hits[..i] {
                            assert!(hit.x + hit.w <= other.x + 0.1 || other.x + other.w <= hit.x + 0.1
                                || hit.y + hit.h <= other.y + 0.1 || other.y + other.h <= hit.y + 0.1,
                                "{width} {scale} {hit:?} overlaps {other:?}");
                        }
                    }
                }
            }
        }
    }
}

fn files_with_src_selected() -> DomainState {
    use crate::state::files::Action;
    use neuzot_file_system::Directory;

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let folder = root.join("src");
    let (directory, entries) = Directory::read(root).unwrap();
    let mut d = test_domain();
    d.drawer.surface_mode = crate::state::drawer::SurfaceMode::Drawer;
    d.drawer.active_tab = TabId::Files;
    d.apps
        .set_view_mode(crate::state::apps_state::AppsViewMode::Files);
    d.drawer.anim_tab_pos = TabId::Files.index() as f32;
    d.drawer.drawer_focused = true;
    d.drawer.height = 800;
    d.files.page.location = root.to_owned();
    d.files.page.install(
        Some(directory),
        entries,
        Some(&folder),
    );
    assert!(d.files.allowed(Action::Attach));
    d
}

#[test]
fn columns_keep_parent_context_and_route_actions_to_the_highlighted_row() {
    use crate::accessibility::file_control_key;
    use crate::app::SideEffect;
    use crate::config::UiLanguage::{En, Ko};
    use crate::services::{
        file_preview::{Event, Reply, Request},
        files::Work,
    };
    use crate::state::files::Action;
    use neuzot_file_system::{Directory, Kind};
    use neuzot_ui::accessibility::{Frame, Rect, Role};

    fn work(d: &mut DomainState, action: Action) -> Option<Work> {
        let mut effects = Vec::new();
        d.files_action(action, &mut effects);
        effects.into_iter().find_map(|effect| match effect {
            SideEffect::FileRequest(r) => Some(r.work),
            _ => None,
        })
    }

    let mut d = files_with_src_selected();
    d.files.preview.enabled = true;
    let Some(Request::Load { serial, path, .. }) = d.files.sync_preview(true, "") else {
        panic!()
    };
    let (directory, items) = Directory::read(&path).unwrap();
    let entries = items
        .into_iter()
        .filter(|e| matches!(e.name().as_ref(), "app" | "main.rs" | "wayland.rs"))
        .collect();
    assert!(d.files.receive_preview(Reply {
        serial,
        event: Event::Folder {
            directory,
            entries,
            truncated: false
        }
    }));
    let parent = Action::Select(d.files.page.selected_index().unwrap());
    let child = Action::SelectPreview(serial, 1);
    let file = path.join("main.rs");
    for (width, scale, lang) in [(360, 2, Ko), (1215, 1, En), (1215, 2, Ko)] {
        d.drawer.width = width;
        d.drawer.scale = scale;
        d.theme.ui_config.language = lang;
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        let hit = |a| {
            scene
                .hitboxes
                .iter()
                .find(|h| h.action == ClickAction::Files(a))
                .unwrap()
        };
        let (left, right) = (hit(parent), hit(child));
        if width == 360 {
            assert!(left.y + left.h <= right.y);
        } else {
            assert!(left.x + left.w <= right.x);
        }
        assert!(
            !scene
                .hitboxes
                .iter()
                .any(|h| matches!(h.action, ClickAction::Files(Action::Activate(_))))
        );
        d.drawer.hitboxes = scene.hitboxes;
        let old = file_control_key(&d, Action::Attach);
        assert_eq!(work(&mut d, child), None);
        assert_eq!(d.files.page.current().unwrap().path(), path.as_path());
        assert_eq!(d.files.target().unwrap().path(), file.as_path());
        assert!(d.files.sync_preview(true, "").is_none());
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        let mut frame = Frame::window("Files", Rect::ZERO);
        crate::accessibility::build(&d, &scene, &mut frame);
        assert!(frame.id(&old).is_none());
        assert!(frame.id(&file_control_key(&d, Action::Attach)).is_some());
        for action in [parent, child] {
            let node = frame.node(frame.id(&file_control_key(&d, action)).unwrap());
            assert_eq!(node.role(), Role::ListBoxOption);
            assert_eq!(node.is_selected(), Some(true));
        }
        assert!(d.files.column_key(108));
        assert_eq!(d.files.target().unwrap().name(), "wayland.rs");
        assert!(d.files.column_key(103));
        assert_eq!(d.files.target().unwrap().path(), file.as_path());
        assert!(d.files.column_key(105));
        assert_eq!(d.files.target().unwrap().path(), path.as_path());
    }
    assert!(d.files.column_key(106));
    let Some(Request::Folder {
        serial: pending,
        path: sub,
        ..
    }) = d.files.sync_preview(true, "")
    else {
        panic!()
    };
    assert_eq!(sub, path.join("app"));
    assert_eq!(work(&mut d, child), None);
    assert_eq!(d.files.sync_preview(true, ""), Some(Request::Cancel));
    let (directory, _) = Directory::read(&sub).unwrap();
    assert!(!d.files.receive_preview(Reply {
        serial: pending,
        event: Event::Folder {
            directory,
            entries: vec![],
            truncated: false
        },
    }));
    assert_eq!(work(&mut d, Action::Open), Some(Work::Open(file.clone())));
    assert_eq!(
        work(&mut d, Action::CopyPath),
        Some(Work::Copy(file.clone()))
    );
    assert_eq!(work(&mut d, parent), None);
    assert_eq!(
        work(&mut d, Action::CopyPath),
        Some(Work::Copy(path.clone()))
    );
    assert_eq!(work(&mut d, child), None);
    assert!(
        matches!(work(&mut d, Action::Attach), Some(Work::Attach { path, kind: Kind::File, .. }) if path == file)
    );
}

#[test]
fn refreshing_columns_restores_the_path_and_never_opens_an_intermediate_folder() {
    use crate::services::{file_preview, files};
    use crate::state::files::Action;
    use smithay_client_toolkit::reexports::calloop::channel;

    let mut d = files_with_src_selected();
    d.files.preview.enabled = true;
    let (sender, replies) = channel::sync_channel(1);
    let preview = file_preview::spawn(sender);
    let load = |d: &mut DomainState| {
        preview
            .send(d.files.sync_preview(true, "").unwrap())
            .unwrap();
        assert!(d.files.receive_preview(replies.recv().unwrap()));
        d.drawer.hitboxes = build_drawer_scene(d, "", &mut StubTextMeasurer).hitboxes;
    };
    load(&mut d);
    assert!(d.files.column_key(106));
    let first = d.files.child_path().unwrap();
    assert!(d.files.column_key(108));
    load(&mut d);
    assert!(d.files.column_key(106));
    let picked = d.files.child_path().unwrap();
    assert_ne!(picked.parent(), Some(first.as_path()));
    d.files_action(Action::Refresh, &mut vec![]);
    assert!(d.files.sync_preview(true, "").is_some());
    let (directory, entries) =
        neuzot_file_system::Directory::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")))
            .unwrap();
    d.finish_files(files::Reply {
        serial: d.files.serial,
        result: Ok(files::ResultData::Listing(directory, entries)),
    });
    assert!(!d.files.allowed(Action::Open));
    load(&mut d);
    assert!(!d.files.allowed(Action::Trash));
    load(&mut d);
    assert_eq!(d.files.child_path().as_ref(), Some(&picked));
    assert!(d.files.allowed(Action::CopyPath));
    assert!(d.files.column_key(105));
    assert!(d.files.column_key(105));
    assert!(d.files.column_key(106));
    assert_eq!(d.files.child_path(), Some(first));
    d.files.page.input.insert_text("Cargo.toml");
    d.files.sync_filter("");
    assert!(d.files.child_path().is_none());
    assert_eq!(d.files.target().unwrap().name(), "Cargo.toml");
}

#[test]
fn selected_folder_attaches_one_path_to_the_current_ai_draft() {
    use crate::app::{AppCommand, SideEffect, reducer::reduce};
    use crate::services::files;
    use crate::state::files::Action;
    use smithay_client_toolkit::reexports::calloop::channel;

    let mut d = files_with_src_selected();
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    d.ai.input.insert_text("검토해 줘");
    let action = ClickAction::Files(Action::Attach);
    d.drawer.hitboxes = build_drawer_scene(&mut d, "", &mut StubTextMeasurer).hitboxes;
    assert!(d.drawer.hitboxes.iter().any(|hit| hit.action == action));
    let request = reduce(&mut d, AppCommand::Click(action))
        .into_iter()
        .find_map(|effect| match effect {
            SideEffect::FileRequest(req) => Some(*req),
            _ => None,
        })
        .unwrap();
    let (tx, rx) = channel::channel();
    files::spawn(tx).send(request).unwrap();
    d.finish_files(rx.recv().unwrap());
    assert_eq!(d.drawer.active_tab, TabId::Ai);
    assert_eq!(d.ai.input.text, "검토해 줘");
    assert_eq!(d.ai.attachments.len(), 1);
    assert_eq!(
        d.ai.attachments[0].kind,
        crate::state::ai_state::AttachmentKind::FolderPath
    );
    assert_eq!(d.ai.attachments[0].label, "src");
    d.ai.cli_backend = "gemini".into();
    let effects = reduce(&mut d, AppCommand::SubmitActiveInput);
    let prompt = effects
        .iter()
        .find_map(|e| match e {
            SideEffect::SpawnAiChat { prompt, .. } => Some(prompt),
            _ => None,
        })
        .unwrap();
    assert_eq!(prompt.matches("[첨부]").count(), 1);
    assert!(prompt.contains(&format!("[Attached folder path: {}]", folder.display())));
    assert!(!prompt.contains("main.rs"));
    assert!(d.ai.attachments.is_empty());
    assert_eq!(
        d.ai.messages.last().unwrap().body(),
        format!(
            "검토해 줘\n\n[Attached: src]\n[Attached folder path: {}]",
            folder.display()
        )
    );
}

#[test]
fn file_preview_keeps_list_focus_and_exposes_only_the_current_document() {
    use crate::config::UiLanguage::{En, Ko};
    use crate::services::file_preview::{Content, Event, Reply, Request, TextKind};
    use crate::state::{drawer::DrawerSide, files::Action};
    use neuzot_file_system::Directory;
    use neuzot_ui::accessibility::{Frame, Rect, Role};

    let mut d = test_domain();
    d.drawer.active_tab = TabId::Files;
    d.apps.set_view_mode(crate::state::apps_state::AppsViewMode::Files);
    d.drawer.anim_tab_pos = TabId::Files.index() as f32;
    d.drawer.sidebar_open = true;
    d.drawer.drawer_focused = true;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let (directory, rows) = Directory::read(root).unwrap();
    d.files.page.install(Some(directory), rows, None);
    d.files.page.input.insert_text("Cargo.toml");
    d.files_action(Action::TogglePreview, &mut vec![]);
    let Some(Request::Load { serial, .. }) = d.files.sync_preview(true, "") else {
        panic!("Preview was not requested");
    };
    let contents = "Private content\n".repeat(100);
    d.files.preview.receive(Reply {
        serial,
        event: Event::Loaded(Ok(Content::Text {
            text: contents.clone(), kind: TextKind::Plain, truncated: false,
        })),
    });
    for (width, height, side) in [(360, 800, DrawerSide::Right), (1400, 2160, DrawerSide::Left)] {
        d.drawer.width = width;
        d.drawer.height = height;
        d.drawer.side = side;
        d.drawer.font_size = 32.;
        for scale in [1, 2] {
            d.drawer.scale = scale;
            for lang in [Ko, En, Ko] {
                d.theme.ui_config.language = lang;
                let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                let mut frame = Frame::window("Files", Rect::ZERO);
                crate::accessibility::build(&d, &scene, &mut frame);
                let status = frame.node(frame.id("files.preview").unwrap());
                assert_eq!(status.role(), Role::Status);
                assert_eq!(status.label(), Some(lang.pick("텍스트 · Cargo.toml", "Text · Cargo.toml")));
                assert!(scene.desired_ime_rect.is_some());
                let row = scene.hitboxes.iter()
                    .find(|h| matches!(h.action, ClickAction::Files(Action::Select(_)))).unwrap();
                let [x, y, w, h] = d.files.preview.bounds;
                assert!(w > 0. && h > 0. && x + w <= width as f32 && y + h <= height as f32);
                if width == 360 {
                    assert!(y >= row.y + row.h);
                } else {
                    assert!(x >= row.x + row.w);
                }
                let text = scene.texts.iter().find(|t| t.text == contents).unwrap();
                let [min, max] = text.clip_y.unwrap();
                assert!(min >= y * scale as f32 && max <= (y + h) * scale as f32 + 0.1);
                assert!(d.files.preview.max_scroll > 0);
            }
        }
    }
    let Some(ClickAction::Files(action)) = d.tab_escape_action() else { panic!() };
    d.files_action(action, &mut vec![]);
    assert_eq!(d.files.sync_preview(true, ""), Some(Request::Cancel));
    let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
    assert!(scene.texts.iter().all(|t| t.text != contents));
    assert_eq!(d.files.page.current().unwrap().name(), "Cargo.toml");
    assert_eq!(d.files.page.input.text, "Cargo.toml");
}

#[test]
fn popup_editor_is_localized_and_separate_from_quick_edits() {
    use crate::app::{AppCommand, SideEffect, reducer::reduce};
    use crate::config::UiLanguage::{En, Ko};
    use crate::state::SettingsEditor;
    use neuzot_ui::accessibility::{Frame, Rect, Role};

    let mut d = test_domain();
    d.drawer.active_tab = TabId::Translate;
    d.drawer.anim_tab_pos = TabId::Translate.index() as f32;
    d.drawer.width = 320;
    d.drawer.height = 560;
    let action = ClickAction::OpenSettingsEditor(SettingsEditor::Popup);
    assert!(reduce(&mut d, AppCommand::Click(action)).is_empty());
    d.translate.settings_open = true;
    for lang in [Ko, En] {
        d.theme.ui_config.language = lang;
        for scale in [1, 2] {
            d.drawer.scale = scale;
            let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
            let hit = |action| scene.hitboxes.iter().find(|h| h.action == action).unwrap();
            let open = hit(action);
            let quick = hit(ClickAction::PopupCycleTarget);
            assert!(open.w > 0.0 && open.x + open.w <= 320.1);
            assert!(open.y + open.h <= quick.y + 0.1);
            assert!(scene.texts.iter().any(|t| t.text == lang.pick("전체 설정 열기", "All settings")));
            let mut frame = Frame::window("Translate", Rect::ZERO);
            crate::accessibility::build(&d, &scene, &mut frame);
            let node = frame.node(frame.id(&format!("{action:?}")).unwrap());
            assert_eq!(node.role(), Role::Button);
            assert_eq!(node.label(), Some(SettingsEditor::Popup.label(lang)));
        }
    }
    assert_eq!(
        reduce(&mut d, AppCommand::Click(action)),
        [SideEffect::OpenSettingsEditor(SettingsEditor::Popup)]
    );
    let mouse = ClickAction::OpenSettingsEditor(SettingsEditor::MouseButtons);
    assert!(reduce(&mut d, AppCommand::Click(mouse)).is_empty());
    d.translate.glossary_open = true;
    assert!(reduce(&mut d, AppCommand::Click(action)).is_empty());
}

#[test]
fn pointer_controls_fit_and_only_expose_supported_actions() {
    use crate::app::{AppCommand, SideEffect, reducer::reduce};
    use crate::config::UiLanguage;
    use crate::state::{SettingsEditor, kbd_state::SystemSubTab, pointer::Action};
    use neuzot_ui::accessibility::{Frame, Rect, Role};
    let mut domain = test_domain();
    domain.drawer.width = 360;
    domain.drawer.height = 720;
    domain.drawer.active_tab = TabId::System;
    domain.drawer.anim_tab_pos = TabId::System.index() as f32;
    domain.kbd.system_tab = SystemSubTab::Pointer;

    let scene = build_drawer_scene(&mut domain, "", &mut StubTextMeasurer);
    let actions = |scene: &DrawerScene| scene.hitboxes.iter().filter_map(|hit| {
        if let ClickAction::SettingsPointer(action) = hit.action { Some(action) } else { None }
    }).collect::<Vec<_>>();
    assert_eq!(actions(&scene), [Action::Refresh]);
    for lang in [UiLanguage::Ko, UiLanguage::En] {
        domain.theme.ui_config.language = lang;
        domain.kbd.pointer_caps = Default::default();
        for refreshing in [true, false] {
            domain.kbd.pointer_refreshing = refreshing;
            let scene = build_drawer_scene(&mut domain, "", &mut StubTextMeasurer);
            let mut frame = Frame::window("Pointer", Rect::ZERO);
            crate::accessibility::build(&domain, &scene, &mut frame);
            for editor in [SettingsEditor::MouseButtons, SettingsEditor::PingDial] {
                let action = ClickAction::OpenSettingsEditor(editor);
                let node = frame.node(frame.id(&format!("{action:?}")).unwrap());
                assert_eq!(node.role(), Role::Button);
                assert_eq!(node.label(), Some(editor.label(lang)));
                assert_eq!(
                    reduce(&mut domain, AppCommand::Click(action)),
                    [SideEffect::OpenSettingsEditor(editor)],
                );
            }
        }
        domain.kbd.pointer_caps = neuzot_proto::PointerCapabilities {
            native: true, mouse_speed: true, touchpad_tap: true, ..Default::default()
        };
        domain.theme.comp_settings.pointer.touchpad_tap = Some(true);
        let scene = build_drawer_scene(&mut domain, "", &mut StubTextMeasurer);
        let actions = actions(&scene);
        for action in [Action::Refresh, Action::MouseSpeed(false), Action::MouseSpeed(true), Action::Tap, Action::Reset] {
            assert!(actions.contains(&action));
        }
        assert!(!actions.contains(&Action::TouchpadSpeed(true)));
        assert!(!actions.contains(&Action::Natural));
        assert!(scene.texts.iter().any(|item| item.text == lang.pick("탭하여 클릭", "Tap to click")));
        let hit = |action| scene.hitboxes.iter().find(|hit| hit.action == action).unwrap();
        let mouse = hit(ClickAction::OpenSettingsEditor(SettingsEditor::MouseButtons));
        let dial = hit(ClickAction::OpenSettingsEditor(SettingsEditor::PingDial));
        let refresh = hit(ClickAction::SettingsPointer(Action::Refresh));
        assert!(mouse.x + mouse.w <= dial.x && dial.y + dial.h <= refresh.y);
        assert!(scene.hitboxes.iter().filter(|hit| {
            matches!(hit.action, ClickAction::SettingsPointer(_) | ClickAction::OpenSettingsEditor(_))
        }).all(|hit| hit.x >= 0. && hit.x + hit.w <= 360.1 && hit.y + hit.h <= 720.1));
    }
}

#[test]
fn ai_plugins_and_skills_have_separate_localized_popovers() {
    use crate::config::UiLanguage;
    use crate::state::ai_state::AiSelector::Plugins;
    use crate::ui::ai_tab::selector_items;
    use neuzot_ui::accessibility::{Frame, Rect};
    let mut d = test_domain();
    d.drawer.active_tab = TabId::Ai;
    d.ai.cli_backend = "codex".into();
    for lang in [UiLanguage::Ko, UiLanguage::En] {
        d.theme.ui_config.language = lang;
        d.ai.catalog.plugins.clear();
        let empty = selector_items(&d.ai, Plugins, lang);
        assert_eq!(empty[0].label, lang.pick("설치된 플러그인이 없습니다", "No installed plugins"));
        d.drawer.width = 440;
        d.drawer.height = 720;
        d.ai.close_popups();
        d.ai.catalog.skills.clear();
        d.ai.input.insert_text("/missing");
        d.ai.toggle_cmd_palette();
        let no_matches = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        assert!(d.ai.is_cmd_palette_visible() && d.ai.selected_palette_action().is_none());
        let mut frame = Frame::window("palette", Rect::ZERO);
        crate::accessibility::build(&d, &no_matches, &mut frame);
        let notice = frame.node(frame.id("ai.palette.status").unwrap());
        assert_eq!(notice.label(), Some(lang.pick("일치하는 명령이나 스킬이 없습니다", "No matching commands or skills")));
        d.ai.input = rice_input::InputBuffer::new();
        d.ai.catalog.plugins = (0..10).map(|i| format!("plugin-{i}")).collect();
        d.ai.catalog.skills = (0..12).map(|i| format!("skill-{i}")).collect();
        d.ai.catalog.skills[1] = format!("templates:{}-distinct-tail", "long-name-".repeat(10));
        for width in [320, 360, 400, 440, 480, 600, 900, 1400] {
            for scale in [1, 2] {
                d.drawer.width = width;
                d.drawer.height = 560;
                d.drawer.scale = scale;
                d.drawer.sidebar_open = width != 320;
                d.ai.close_popups();
                d.ai.selector = Some(Plugins);
                d.ai.plugins_page = 0;
                let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                assert!(scene.texts.iter().any(|t| t.text == lang.pick("플러그인", "Plugins")
                    && t.font_size >= 11.0 * scale as f32));
                assert!(scene.overlay_texts.iter().any(|t| t.text == "plugin-0"));
                assert!(scene.hitboxes.iter().any(|h| h.action == ClickAction::AiPluginsPage(1)));
                assert!(!scene.overlay_texts.iter().any(|t| t.text.contains("skill-")));
                d.ai.plugins_page = 1;
                let last = selector_items(&d.ai, Plugins, lang);
                assert_eq!(last[0].action, ClickAction::AiPluginsPage(-1));
                assert_eq!(last.last().unwrap().label, "plugin-9");
                d.ai.toggle_cmd_palette();
                let palette = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
                assert!(palette.hitboxes.iter().any(|h| h.action == ClickAction::AiInsertSkill(0)));
                assert!(palette.hitboxes.iter().any(|h| h.action == ClickAction::AiQuickPrompt(0)));
                assert!(palette.hitboxes.iter().any(|h| h.action == ClickAction::AiPalettePage(1)));
                assert!(palette.overlay_texts.iter().any(|t|
                    t.text.contains('…') && t.text.ends_with("distinct-tail")));
                assert!(!palette.overlay_texts.iter().any(|t| t.text.contains("plugin-")));
                let mut frame = Frame::window("palette", Rect::ZERO);
                crate::accessibility::build(&d, &palette, &mut frame);
                let full_name = format!("{} · {}", lang.pick("스킬", "Skill"), d.ai.catalog.skills[1]);
                let skill = frame.id(&format!("AiInsertSkill(1).{full_name}")).unwrap();
                assert_eq!(frame.node(skill).label(), Some(full_name.as_str()));
                for hit in scene.hitboxes.iter().chain(&palette.hitboxes) {
                    assert!(hit.x >= -0.1 && hit.y >= -0.1 && hit.x + hit.w <= width as f32 + 0.1
                        && hit.y + hit.h <= 560.1, "{width}x{scale} {:?}", hit.action);
                }
            }
        }
    }
}

#[test]
fn memo_footer_keeps_complete_coordinates_when_a_message_shares_the_row() {
    use crate::config::UiLanguage::{En, Ko};
    use crate::state::memo::{MemoState, MemoStatus};
    let mut d = test_domain();
    d.drawer.active_tab = TabId::Memo;
    d.drawer.anim_tab_pos = TabId::Memo.index() as f32;
    d.drawer.scale = 1;
    d.drawer.sidebar_open = true;
    d.drawer.width = 660;
    d.drawer.height = 800;
    d.drawer.font_size = 16.;
    for (language, valid, position) in [(Ko, "검사 통과", "1행 1열"), (En, "Valid", "Ln 1 Col 1")] {
        d.theme.ui_config.language = language;
        d.memo = MemoState::analyzed("test.json", "{\"value\": 3}");
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        assert!(scene.texts.iter().any(|t| t.text.contains(valid) && t.text.ends_with(position)));
        d.memo.status = MemoStatus::Saved;
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        assert!(scene.texts.iter().any(|t| t.text.ends_with(position)));
    }
}

#[test]
fn memo_format_grid_and_modes_fit_compact_korean_and_english_drawers() {
    use crate::config::UiLanguage::{En, Ko};
    use crate::state::memo::{Action, MemoState, Mode, Picker};
    use neuzot_formats::Format;
    use neuzot_ui::accessibility::{Frame, Rect, Role};
    let mut d = test_domain();
    d.drawer.active_tab = TabId::Memo;
    d.drawer.anim_tab_pos = TabId::Memo.index() as f32;
    d.drawer.scale = 1;
    d.drawer.height = 560;
    for (width, sidebar, size, lang) in [(320, true, 17., Ko), (320, false, 21., En), (480, true, 15., En)] {
        d.drawer.width = width;
        d.drawer.sidebar_open = sidebar;
        d.drawer.font_size = size;
        d.theme.ui_config.language = lang;
        d.memo = MemoState::analyzed("sample.json", "{\"한글\":]}");
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        let mut right = 0.;
        for action in [
            ClickAction::MemoList, ClickAction::Memo(Action::Pick(Picker::Document)),
            ClickAction::Memo(Action::SetMode(Mode::Edit)),
            ClickAction::Memo(Action::SetMode(Mode::Preview)),
            ClickAction::Memo(Action::Menu),
        ] {
            let hit = scene.hitboxes.iter().find(|h| h.action == action).unwrap();
            assert!(right <= hit.x + 0.01 && hit.w >= 20., "{action:?} {width} {} {}", hit.x, hit.w);
            right = hit.x + hit.w;
        }
        let mut f = Frame::window("memo", Rect::ZERO);
        crate::accessibility::build(&d, &scene, &mut f);
        assert_eq!(f.node(f.id("memo.diagnostic").unwrap()).role(), Role::Status);
        d.memo.act(Action::Pick(Picker::Document));
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        for &format in Format::ALL {
            let action = ClickAction::Memo(Action::Choose(format));
            let h = scene.hitboxes.iter().find(|h| h.action == action).unwrap();
            assert!(h.w >= 64. && h.h >= 22. && h.x >= 0. && h.y >= 0.
                && h.x + h.w <= width as f32 + 0.01 && h.y + h.h <= 560.01,
                "{format:?} at {width} {},{} {}×{}",h.x,h.y,h.w,h.h);
        }
    }
}

#[test]
fn chat_confirmation_names_both_actions_before_sending() {
    use crate::{
        app::{AppCommand, reducer::reduce},
        config::UiLanguage,
        services::ai_backend::{self, AiEffort},
        state::request::Action,
    };
    use neuzot_ui::accessibility::{Frame, Rect};
    for lang in [UiLanguage::Ko, UiLanguage::En] {
        let mut d = test_domain();
        d.drawer.active_tab = TabId::Ai;
        d.drawer.anim_tab_pos = TabId::Ai.index() as f32;
        d.drawer.scale = 1;
        d.drawer.sidebar_open = false;
        d.drawer.width = 320;
        d.drawer.height = 560;
        d.drawer.font_size = 17.0;
        d.theme.ui_config.language = lang;
        d.ai.cli_backend = "agy".into();
        d.ai.agy_models = ai_backend::parse_agy_models("gemini-4-hydrogen-low\tHydrogen (Low)");
        d.ai.profile.agy_id = "gemini-4-hydrogen-low".into();
        d.ai.profile.agy_effort = Some(AiEffort::High);
        d.ai.input.text = "hello".into();
        let _ = reduce(&mut d, AppCommand::SubmitActiveInput);
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        let mut frame = Frame::window("confirmation", Rect::ZERO);
        crate::accessibility::build(&d, &scene, &mut frame);
        for (action, label) in [
            (Action::Save, lang.pick("저장·전송", "Save & send")),
            (Action::Once, lang.pick("이번만 전송", "Send once")),
        ] {
            let key = ClickAction::Request(action);
            let node = frame.node(frame.id(&format!("{key:?}")).unwrap());
            assert_eq!(node.label(), Some(label));
            let text = scene.texts.iter().find(|t| t.text == label).unwrap();
            let glyphs = StubTextMeasurer.text_clusters(text);
            assert_eq!(glyphs.last().unwrap().bytes.end, label.len(), "{label}");
            assert!(glyphs.iter().all(|g| g.top == glyphs[0].top), "{label}");
            assert!(scene.hitboxes.iter().any(|b| b.action == key));
        }
    }
}

#[test]
fn translation_confirmation_keeps_recipient_and_actions_in_a_narrow_drawer() {
    use crate::{
        app::{AppCommand, reducer::reduce},
        config::UiLanguage,
        state::request::Action,
    };
    use neuzot_translation::TranslateMode;
    for lang in [UiLanguage::Ko, UiLanguage::En] {
        let mut d = test_domain();
        d.drawer.active_tab = TabId::Translate;
        d.drawer.anim_tab_pos = TabId::Translate.index() as f32;
        d.drawer.scale = 1;
        d.drawer.sidebar_open = false;
        d.drawer.width = 320;
        d.drawer.height = 560;
        d.drawer.font_size = 17.0;
        d.theme.ui_config.language = lang;
        d.translate.setup.backend = "gemini".into();
        d.translate.force_mode = TranslateMode::Auto;
        d.translate.input.text = "hello".into();
        d.translate.setup.consent = None;
        let _ = reduce(&mut d, AppCommand::SubmitActiveInput);
        assert!(d.active_input().is_none());
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        let labels = scene
            .texts
            .iter()
            .map(|t| t.text.as_str())
            .collect::<String>();
        assert!(
            labels.contains("Google") && labels.contains("Gemini"),
            "{labels}"
        );
        let review = d.ai.panel.as_mut().unwrap();
        assert_eq!(review.key(28, false), None);
        assert_eq!(review.key(15, false), None);
        assert_eq!(review.key(28, false), Some(Action::View(0)));
        assert_eq!(review.key(1, false), Some(Action::Cancel));
        let mut right = 0.;
        for a in [Action::Cancel, Action::Save, Action::Once] {
            let b = scene
                .hitboxes
                .iter()
                .find(|h| h.action == ClickAction::Request(a))
                .unwrap();
            assert!(b.x >= right && b.y > 0. && b.w > 30. && b.h > 16.);
            assert!(b.x + b.w <= 320. && b.y + b.h <= 560.);
            right = b.x + b.w;
        }
        let _ = reduce(
            &mut d,
            AppCommand::Click(ClickAction::Request(Action::Cancel)),
        );
        let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        assert!(
            !scene
                .hitboxes
                .iter()
                .any(|h| h.action == ClickAction::Request(Action::Once))
        );
    }
}
