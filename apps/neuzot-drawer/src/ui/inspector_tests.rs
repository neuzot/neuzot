mod inspector {
    use super::*;
    use crate::app::{AppCommand, reducer::reduce};
    use crate::config::UiLanguage::{En, Ko};
    use crate::services::component_inspector::{ComponentInspector, Press};
    use ClickAction::*;

    fn present(d: &mut DomainState, inspector: &mut ComponentInspector) {
        let mut scene = build_drawer_scene(d, "", &mut StubTextMeasurer);
        let frame = inspector.draw(&mut scene, d, false, &mut StubTextMeasurer);
        inspector.present(frame);
        d.drawer.hitboxes = scene.hitboxes;
    }

    fn center(d: &DomainState, action: ClickAction) -> [f32; 2] {
        let h = d
            .drawer
            .hitboxes
            .iter()
            .find(|h| h.action == action)
            .unwrap();
        [h.x + h.w / 2., h.y + h.h / 2.]
    }

    fn reference(i: &mut ComponentInspector, d: &mut DomainState, point: [f32; 2]) -> String {
        let Press::Copy(text) = i.press(d, true, point) else {
            panic!("missing name at {point:?}");
        };
        assert!(i.release());
        assert!(!i.release());
        text
    }

    #[test]
    fn plugin_and_skill_controls_have_localized_names_without_catalog_data() {
        use crate::state::ai_state::AiSelector::Plugins;
        let mut d = test_domain();
        let mut i = ComponentInspector::default();
        d.drawer.height = 800;
        d.ai.catalog.skills = vec!["private:internal".into()];
        for lang in [Ko, En] {
            d.theme.ui_config.language = lang;
            d.ai.close_popups();
            present(&mut d, &mut i);
            let button = center(&d, AiToggleSelector(Plugins));
            let name = reference(&mut i, &mut d, button);
            assert!(name.ends_with(lang.pick("플러그인 [AiToggleSelector::Plugins]", "Plugins [AiToggleSelector::Plugins]")));
            d.ai.toggle_cmd_palette();
            present(&mut d, &mut i);
            let skill = center(&d, AiInsertSkill(0));
            let name = reference(&mut i, &mut d, skill);
            assert!(name.ends_with(lang.pick("스킬 삽입 [AiInsertSkill]", "Insert skill [AiInsertSkill]")));
            assert!(!name.contains("private") && d.ai.input.text.is_empty());
        }
    }

    #[test]
    fn workspace_and_config_controls_share_accessible_and_inspector_names() {
        use crate::state::kbd_state::SystemSubTab;
        use neuzot_ui::accessibility::{Frame, Rect};

        let mut d = test_domain();
        let mut inspector = ComponentInspector::default();
        d.drawer.height = 1200;
        d.drawer.active_tab = TabId::System;
        d.drawer.anim_tab_pos = TabId::System.index() as f32;
        d.kbd.system_tab = SystemSubTab::Appearance;
        d.kbd.appearance_collapsed_mask = 0b11;
        for lang in [Ko, En] {
            d.theme.ui_config.language = lang;
            let scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
            let mut frame = Frame::window("probe", Rect::ZERO);
            crate::accessibility::build(&d, &scene, &mut frame);
            let editor = lang.pick("comp.json 열기", "Open comp.json");
            assert!(scene.texts.iter().any(|t| t.text == editor));
            present(&mut d, &mut inspector);
            for (action, label) in [
                (CycleWorkspace, lang.pick("다음 작업공간", "Next workspace")),
                (SettingsOpenConfig, editor),
            ] {
                let node = frame.node(frame.id(&format!("{action:?}")).unwrap());
                assert_eq!(node.label(), Some(label));
                let point = center(&d, action);
                let name = reference(&mut inspector, &mut d, point);
                assert!(name.ends_with(&format!("{label} [{action:?}]")));
            }
        }
    }

    #[test]
    fn minimap_inset_row_and_marker_are_distinct_and_private() {
        let mut d = test_domain();
        d.drawer.sidebar_open = true;
        d.drawer.drawer_focused = true;
        d.drawer.height = 800;
        d.comp.windows.push(crate::comp_ipc::OpenWindow {
            id: 12345,
            workspace: 1,
            title: "private title".into(),
            app_id: "private.app".into(),
            is_focused: true,
            ..Default::default()
        });
        let mut i = ComponentInspector::default();
        for lang in [Ko, En] {
            d.theme.ui_config.language = lang;
            for scale in [1, 2] {
                d.drawer.scale = scale;
                d.comp.moving = None;
                present(&mut d, &mut i);
                let point = center(&d, MapFocus(12345));
                let marker = reference(&mut i, &mut d, point);
                assert_eq!(
                    marker,
                    lang.pick(
                        "Neuzot Drawer › 사이드바 › 작업공간 미니맵 › 창 마커 [MapFocus]",
                        "Neuzot Drawer › Sidebar › Workspace minimap › Window marker [MapFocus]",
                    )
                );
                let row = center(&d, Workspace(2));
                assert!(reference(&mut i, &mut d, row).ends_with("[Workspace]"));
                let top = d
                    .drawer
                    .hitboxes
                    .iter()
                    .find(|h| h.action == Workspace(1))
                    .unwrap()
                    .y;
                assert!(
                    reference(&mut i, &mut d, [row[0], top - 1.]).ends_with("[WorkspaceMinimap]")
                );
                d.comp.moving = Some(12345);
                present(&mut d, &mut i);
                let target = center(&d, MoveHere(12345, 2));
                assert!(reference(&mut i, &mut d, target).ends_with("[MoveHere]"));
                assert_eq!(d.comp.moving, Some(12345));
                assert!(d.comp.drag.is_none());
            }
        }
    }

    #[test]
    fn inspecting_uses_the_presented_frame_and_owns_the_whole_gesture() {
        let mut d = test_domain();
        let mut i = ComponentInspector::default();
        d.drawer.drawer_focused = true;
        d.drawer.scale = 2;
        d.drawer.height = 800;
        d.ai.input.text = "private draft".into();
        present(&mut d, &mut i);
        let (x, y, w, h, _) = d.drawer.active_input_box.unwrap();
        let point = [(x + w * 0.5) / 2., (y + h * 0.5) / 2.];
        assert_eq!(i.press(&mut d, false, point), Press::Pass);
        assert!(!i.release());
        d.drawer.active_tab = TabId::Term;
        let mut pending = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        let next = i.draw(&mut pending, &d, true, &mut StubTextMeasurer);
        assert!(reference(&mut i, &mut d, point).ends_with("[AiInput]"));
        i.present(next);
        d.drawer.hitboxes = pending.hitboxes;
        let v = d.kbd.term_viewport;
        let cell = [(v.inner_x + v.cell_w) / 2., (v.inner_y + v.line_h) / 2.];
        assert!(reference(&mut i, &mut d, cell).ends_with("[TermViewport]"));
        assert!(d.kbd.term_app_drag.is_none() && !d.kbd.term_selecting);
        d.kbd.term_app_drag = Some((1, 1));
        assert_eq!(i.press(&mut d, true, cell), Press::Pass);
        assert!(!i.release());
        d.kbd.term_app_drag = None;
        assert!(matches!(i.press(&mut d, true, cell), Press::Copy(_)));
        d.drawer.drawer_focused = false;
        i.set_pointer(None);
        assert!(i.release());
        assert_eq!(i.press(&mut d, true, cell), Press::Pass);
        assert_eq!(d.ai.input.text, "private draft");
    }

    #[test]
    fn fields_keep_full_names_across_locales_and_scale_changes() {
        let mut d = test_domain();
        d.drawer.width = 440;
        d.drawer.height = 800;
        d.drawer.sidebar_open = true;
        let mut i = ComponentInspector::default();
        for scale in [1, 2] {
            let s = scale as f32;
            d.drawer.scale = scale;
            for lang in [Ko, En] {
                d.theme.ui_config.language = lang;
                d.drawer.active_tab = TabId::Files;
                present(&mut d, &mut i);
                let (x, y, w, h, _) = d.drawer.active_input_box.unwrap();
                let point = [(x + w * 0.5) / s, (y + h * 0.5) / s];
                let app = reference(&mut i, &mut d, point);
                assert!(app.contains(lang.pick("앱 검색", "Search apps")));
                d.drawer.active_tab = TabId::Translate;
                d.translate.result = "private translation".into();
                present(&mut d, &mut i);
                assert!(reference(&mut i, &mut d, [280., 490.]).ends_with("[TranslateResult]"));
                d.drawer.active_tab = TabId::Term;
                d.kbd.term_search_open = true;
                d.kbd.term_search_query = "private query".into();
                present(&mut d, &mut i);
                let y = d.kbd.term_viewport.inner_y / s - 32.;
                let name = reference(&mut i, &mut d, [280., y]);
                assert!(name.ends_with("[TermSearch]") && !name.contains("private"));
            }
        }
    }

    #[test]
    fn inspecting_jump_to_latest_preserves_scrollback() {
        let mut d = test_domain();
        d.drawer.active_tab = TabId::Term;
        d.drawer.drawer_focused = true;
        d.drawer.height = 560;
        d.drawer.width = 320;
        d.drawer.sidebar_open = false;
        d.kbd.term_snapshot.sessions = vec![("private".into(), true)];
        d.kbd.term_snapshot.scrollback = 2000;
        let mut i = ComponentInspector::default();
        for lang in [Ko, En] {
            d.theme.ui_config.language = lang;
            present(&mut d, &mut i);
            let jump = center(&d, TermJumpToLatest);
            let text = reference(&mut i, &mut d, jump);
            assert!(text.contains(lang.pick("최신 출력으로 이동", "Jump to latest output")));
            assert!(text.ends_with("[TermJumpToLatest]"));
            assert_eq!(d.kbd.term_snapshot.scrollback, 2000);
        }
    }

    #[test]
    fn only_visible_output_is_identified_and_never_includes_its_content() {
        use crate::state::drawer::OutputTextBox;
        let mut d = test_domain();
        d.drawer.drawer_focused = true;
        d.drawer.height = 800;
        d.drawer.scale = 2;
        d.drawer.active_tab = TabId::Ai;
        let mut scene = build_drawer_scene(&mut d, "", &mut StubTextMeasurer);
        d.drawer.output_text_boxes.push(OutputTextBox {
            card_idx: 97531,
            text: "private reply".into(),
            left: 200.,
            top: 400.,
            width: 360.,
            bottom: 640.,
            font_size: 24.,
            clip_top: 460.,
            clip_bottom: 600.,
        });
        let mut i = ComponentInspector::default();
        let frame = i.draw(&mut scene, &d, false, &mut StubTextMeasurer);
        i.present(frame);
        d.drawer.hitboxes = scene.hitboxes;
        for y in [215., 305.] {
            assert_eq!(i.press(&mut d, true, [200., y]), Press::Consume);
            assert!(i.release());
        }
        let text = reference(&mut i, &mut d, [200., 250.]);
        assert!(text.ends_with("[OutputTextBox]"));
        assert!(!text.contains("private") && !text.contains("97531"));
        assert!(d.drawer.output_sel.is_none());
    }

    #[test]
    fn menu_pick_is_one_shot_and_overlays_hide_underlying_fields() {
        let mut d = test_domain();
        d.drawer.drawer_focused = true;
        d.drawer.height = 800;
        d.drawer.sidebar_open = true;
        let mut i = ComponentInspector::default();
        present(&mut d, &mut i);
        let (x, y, _, _, _) = d.drawer.active_input_box.unwrap();
        let input = [x + 1., y + 1.];
        reduce(&mut d, AppCommand::SidebarMenuAt([12., 50.]));
        present(&mut d, &mut i);
        assert_eq!(i.press(&mut d, true, input), Press::Consume);
        assert!(i.release() && d.drawer.menu_open);
        let card = &d.drawer.hitboxes[0];
        let pad = [card.x + 1., card.y + 1.];
        assert_eq!(i.press(&mut d, true, pad), Press::Consume);
        assert!(i.release());
        let quit = center(&d, MenuQuit);
        assert!(reference(&mut i, &mut d, quit).ends_with("[MenuQuit]"));
        reduce(&mut d, AppCommand::Click(MenuInspect));
        assert!(d.drawer.inspect_once && !d.drawer.menu_open);
        present(&mut d, &mut i);
        assert!(
            matches!(i.press(&mut d, false, input), Press::Copy(s) if s.ends_with("[AiInput]"))
        );
        assert!(!d.drawer.inspect_once && i.release());
        assert_eq!(i.press(&mut d, false, input), Press::Pass);
        d.drawer.info_modal_open = true;
        present(&mut d, &mut i);
        assert_eq!(i.press(&mut d, true, input), Press::Consume);
        assert!(i.release());
        let close = center(&d, CloseInfoModal);
        assert!(reference(&mut i, &mut d, close).ends_with("[CloseInfoModal]"));
    }
}
