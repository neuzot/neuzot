use crate::app::{AppCommand, PopupOption, SideEffect, SystemThemeOp};
use crate::services::ai_backend::{AiEffort, AiModel, ChatMessage};
use crate::services::qmk_service;
use crate::services::translate_provider::TranslateRequest;
use crate::state::drawer::SurfaceMode;
use crate::state::translate_state::{TargetLang, TranslateMode, TranslatePolicy};
use crate::state::{DomainState, TabId};
use crate::theme;
use crate::ui::ClickAction;

pub fn query_drawer_state(state: &DomainState) -> &'static str {
    state.drawer.ipc_state_str()
}

pub fn reduce_smart_close(state: &mut DomainState) -> (bool, Vec<SideEffect>) {
    let handled = state.drawer.surface_mode != SurfaceMode::None && state.drawer.drawer_focused;
    if handled {
        (true, vec![SideEffect::CloseDrawer])
    } else {
        (false, Vec::new())
    }
}

pub fn reduce_smart_width_cycle(state: &mut DomainState) -> (bool, Vec<SideEffect>) {
    let handled = state.drawer.surface_mode == SurfaceMode::Drawer && state.drawer.drawer_focused;
    if handled {
        (true, reduce(state, AppCommand::CycleWidthPreset))
    } else {
        (false, Vec::new())
    }
}

pub fn reduce_smart_width_adjust(state: &mut DomainState, delta: i32) -> (bool, Vec<SideEffect>) {
    let handled = state.drawer.surface_mode == SurfaceMode::Drawer && state.drawer.drawer_focused;
    if handled {
        (true, reduce(state, AppCommand::AdjustCustomWidth(delta)))
    } else {
        (false, Vec::new())
    }
}

/// Pure state transition function: mutates `DomainState` and returns declarative `SideEffect`s.
pub fn reduce(state: &mut DomainState, cmd: AppCommand) -> Vec<SideEffect> {
    let mut effects = Vec::new();
    match cmd {
        AppCommand::Click(action) => reduce_click(state, action, &mut effects),
        AppCommand::AppsToggleViewMode => {
            state.apps.toggle_view_mode();
            effects.push(SideEffect::SaveAppConfig);
            effects.push(SideEffect::Redraw);
        }
        AppCommand::DrawerToggle => {
            if state.drawer.surface_mode == SurfaceMode::Drawer {
                effects.push(SideEffect::CloseDrawer);
            } else {
                effects.push(SideEffect::OpenDrawer(None));
            }
        }
        AppCommand::DrawerSmartToggle => {
            if state.drawer.surface_mode != SurfaceMode::Drawer {
                effects.push(SideEffect::OpenDrawer(None));
            } else if state.drawer.drawer_focused {
                effects.push(SideEffect::SetDrawerFocus(false));
            } else {
                effects.push(SideEffect::SetDrawerFocus(true));
            }
        }
        AppCommand::DrawerOpen => effects.push(SideEffect::OpenDrawer(None)),
        AppCommand::DrawerClose => effects.push(SideEffect::CloseDrawer),
        AppCommand::DrawerSetFocus(focused) => effects.push(SideEffect::SetDrawerFocus(focused)),
        AppCommand::DrawerToggleSide => {
            state.drawer.side = state.drawer.side.toggle();
            effects.push(SideEffect::SaveDrawerPersistence);
            effects.push(SideEffect::SyncDrawerSide);
            effects.push(SideEffect::Redraw);
        }
        AppCommand::DrawerSetSide(side) => {
            if state.drawer.side != side {
                state.drawer.side = side;
                effects.push(SideEffect::SaveDrawerPersistence);
                effects.push(SideEffect::SyncDrawerSide);
                effects.push(SideEffect::Redraw);
            }
        }
        AppCommand::OpenTab(tab) => {
            if state.drawer.surface_mode != SurfaceMode::Drawer {
                effects.push(SideEffect::OpenDrawer(Some(tab)));
            } else {
                if state.drawer.active_tab != tab {
                    state.drawer.active_tab = tab;
                    if let Some(b) = state.active_input_mut() {
                        b.sel_anchor = None;
                    }
                    effects.push(SideEffect::ResetImeInput);
                    if tab == TabId::Translate {
                        effects.push(SideEffect::MaybeAutoloadPrimaryTranslate);
                    }
                    effects.push(SideEffect::Redraw);
                }
                if !state.drawer.drawer_focused {
                    effects.push(SideEffect::SetDrawerFocus(true));
                }
            }
        }
        AppCommand::OpenSystemKeyboard => {
            state.kbd.system_tab = crate::state::kbd_state::SystemSubTab::Keyboard;
            state.kbd.term_scroll = 0.0;
            if state.drawer.surface_mode != SurfaceMode::Drawer {
                effects.push(SideEffect::OpenDrawer(Some(TabId::System)));
            } else {
                if state.drawer.active_tab != TabId::System {
                    state.drawer.active_tab = TabId::System;
                    if let Some(b) = state.active_input_mut() {
                        b.sel_anchor = None;
                    }
                    effects.push(SideEffect::ResetImeInput);
                }
                effects.push(SideEffect::Redraw);
                if !state.drawer.drawer_focused {
                    effects.push(SideEffect::SetDrawerFocus(true));
                }
            }
        }
        AppCommand::CycleTab { reverse } => {
            state.drawer.active_tab = if reverse {
                state.drawer.active_tab.prev()
            } else {
                state.drawer.active_tab.next()
            };
            if let Some(b) = state.active_input_mut() {
                b.sel_anchor = None;
            }
            effects.push(SideEffect::ResetImeInput);
            effects.push(SideEffect::Redraw);
        }
        AppCommand::CheatsheetToggle => {
            if state.drawer.surface_mode == SurfaceMode::Cheatsheet {
                effects.push(SideEffect::CloseDrawer);
            } else {
                effects.push(SideEffect::OpenCheatsheet);
            }
        }
        AppCommand::LocusToggle => {
            if state.locus.is_open {
                state.locus.is_open = false;
                effects.push(SideEffect::CloseLocus);
            } else {
                state.locus.is_open = true;
                effects.push(SideEffect::OpenLocus);
            }
        }
        AppCommand::LocusOpen => {
            state.locus.is_open = true;
            effects.push(SideEffect::OpenLocus);
        }
        AppCommand::LocusClose => {
            if state.locus.is_open {
                state.locus.is_open = false;
                effects.push(SideEffect::CloseLocus);
            }
        }
        AppCommand::ControlToggle(sec) => {
            if state.drawer.surface_mode == SurfaceMode::ControlCenter {
                effects.push(SideEffect::CloseDrawer);
            } else {
                effects.push(SideEffect::OpenControlCenter(sec));
            }
        }
        AppCommand::ControlOpen(sec) => {
            effects.push(SideEffect::OpenControlCenter(sec));
        }
        AppCommand::ControlClose => {
            if state.drawer.surface_mode == SurfaceMode::ControlCenter {
                effects.push(SideEffect::CloseDrawer);
            }
        }
        AppCommand::ZoomDelta(delta) => {
            state.drawer.font_size = (state.drawer.font_size + delta).clamp(16.0, 32.0);
            effects.push(SideEffect::Redraw);
            effects.push(SideEffect::SaveDrawerPersistence);
        }
        AppCommand::ZoomReset => {
            effects.push(SideEffect::ResetZoomToSystem);
            effects.push(SideEffect::Redraw);
        }
        AppCommand::SetWidthPreset(preset) => {
            state.drawer.width_preset = preset.min(2);
            effects.push(SideEffect::SaveDrawerPersistence);
            effects.push(SideEffect::SyncDrawerSize);
        }
        AppCommand::CycleWidthPreset => {
            let next = (state.drawer.width_preset + 1) % 3;
            state.drawer.width_preset = next;
            effects.push(SideEffect::SaveDrawerPersistence);
            effects.push(SideEffect::SyncDrawerSize);
        }
        AppCommand::AdjustCustomWidth(delta) => {
            let next_w = (state.drawer.drawer_width as i32) + delta;
            state.drawer.drawer_width = next_w.clamp(360, 1400) as u32;
            state.drawer.width_preset = 0;
            effects.push(SideEffect::SaveDrawerPersistence);
            effects.push(SideEffect::SyncDrawerSize);
        }
        AppCommand::SetThemeMode(mode) => {
            if state.theme.theme.mode != mode {
                effects.push(SideEffect::ReloadTheme(mode));
                effects.push(SideEffect::SaveDrawerPersistence);
                effects.push(SideEffect::Redraw);
            }
        }
        AppCommand::ToggleThemeMode => {
            let next = state.theme.theme.mode.toggle();
            if state.theme.theme.mode != next {
                effects.push(SideEffect::ReloadTheme(next));
                effects.push(SideEffect::SaveDrawerPersistence);
                effects.push(SideEffect::Redraw);
            }
        }
        AppCommand::TriggerTranslate(override_mode) => {
            prepare_drawer_translate(state, override_mode, &mut effects);
        }
        AppCommand::TranslatePopupTrigger => {
            if state.drawer.surface_mode == SurfaceMode::Drawer
                && state.drawer.drawer_focused
                && state.drawer.active_tab == TabId::Translate
            {
                prepare_drawer_translate(state, None, &mut effects);
            } else {
                effects.push(SideEffect::TriggerPopupTranslateFromClipboard);
            }
        }
        AppCommand::TranslatePopupClose => {
            effects.push(SideEffect::CloseTranslatePopup);
        }
        AppCommand::PopupCycleOption(opt) => {
            match opt {
                PopupOption::Mode => state.translate.cycle_popup_mode(),
                PopupOption::Target => state.translate.cycle_popup_target(),
                PopupOption::Tone => state.translate.cycle_popup_tone(),
                PopupOption::Alt => {
                    state.translate.popup_cfg.alt_mode = !state.translate.popup_cfg.alt_mode;
                }
            }
            effects.push(SideEffect::SavePopupConfig);
            effects.push(SideEffect::RetranslateOpenPopup);
        }
        AppCommand::ScrollWheel { delta } => {
            if delta != 0 {
                if state.drawer.surface_mode == SurfaceMode::Cheatsheet {
                    if delta < 0 {
                        state.kbd.cheatsheet_scroll = state.kbd.cheatsheet_scroll.saturating_sub(1);
                    } else {
                        state.kbd.cheatsheet_scroll = state.kbd.cheatsheet_scroll.saturating_add(1);
                    }
                    effects.push(SideEffect::Redraw);
                } else if state.drawer.surface_mode == SurfaceMode::Drawer {
                    match state.drawer.active_tab {
                        TabId::Ai => {
                            if delta < 0 {
                                state.ai.scroll = state.ai.scroll.saturating_add(2);
                            } else {
                                state.ai.scroll = state.ai.scroll.saturating_sub(2);
                            }
                            effects.push(SideEffect::Redraw);
                        }
                        TabId::Translate => {
                            if delta < 0 {
                                state.translate.scroll = state.translate.scroll.saturating_sub(2);
                            } else {
                                state.translate.scroll = state.translate.scroll.saturating_add(2);
                            }
                            effects.push(SideEffect::Redraw);
                        }
                        TabId::Apps => {
                            let step = if state.apps.view_mode == crate::state::apps_state::AppsViewMode::Grid {
                                state.apps.last_grid_cols.max(1)
                            } else {
                                2
                            };
                            state.apps.follow_selected = false;
                            if delta < 0 {
                                state.apps.scroll = state.apps.scroll.saturating_sub(step);
                            } else {
                                state.apps.scroll = state.apps.scroll.saturating_add(step);
                            }
                            effects.push(SideEffect::Redraw);
                        }
                        TabId::Term => {}
                        TabId::System => {
                            let step = 48.0 * (state.drawer.scale.max(1) as f32);
                            if delta < 0 {
                                state.kbd.term_scroll = (state.kbd.term_scroll - step).max(0.0);
                            } else {
                                state.kbd.term_scroll =
                                    (state.kbd.term_scroll + step).min(state.kbd.term_max_scroll);
                            }
                            effects.push(SideEffect::Redraw);
                        }
                    }
                }
            }
        }
        AppCommand::SubmitActiveInput => {
            submit_active_input(state, &mut effects);
        }
        AppCommand::DismissOverlays => {
            if state.drawer.menu_open
                || state.drawer.info_modal_open
                || state.drawer.settings_modal_open
                || state.ai.model_menu_open
                || state.ai.effort_menu_open
                || state.kbd.kbd_menu_open
            {
                state.drawer.menu_open = false;
                state.drawer.info_modal_open = false;
                state.drawer.settings_modal_open = false;
                state.ai.model_menu_open = false;
                state.ai.effort_menu_open = false;
                state.kbd.kbd_menu_open = false;
                effects.push(SideEffect::Redraw);
            }
        }
        AppCommand::Volume(act) => effects.push(SideEffect::TriggerOsdVolume(act)),
        AppCommand::Toast(msg) => effects.push(SideEffect::TriggerOsdToast(msg)),
        AppCommand::Quit => state.drawer.should_quit = true,
    }
    effects
}

fn submit_active_input(state: &mut DomainState, effects: &mut Vec<SideEffect>) {
    if state.drawer.submit_armed {
        state.drawer.submit_armed = false;
        if let Some(buf) = state.active_input_mut() {
            let c = rice_input::clamp_cursor(&buf.text, buf.cursor);
            if c > 0 && buf.text.as_bytes().get(c - 1) == Some(&b'\n') {
                buf.text.remove(c - 1);
                buf.cursor = c - 1;
            }
        }
    }
    match state.drawer.active_tab {
        TabId::Ai => prepare_ai_send_or_cancel(state, effects),
        TabId::Translate => {
            state.translate.scroll = 0;
            prepare_drawer_translate(state, None, effects);
        }
        TabId::Apps | TabId::Term | TabId::System => {}
    }
}

fn prepare_ai_send_or_cancel(state: &mut DomainState, effects: &mut Vec<SideEffect>) {
    if state.ai.generating {
        let pending_code = state.ai.input.text.trim().to_string();
        if state.ai.is_waiting_auth_code() && !pending_code.is_empty() {
            state.ai.input.text.clear();
            state.ai.input.cursor = 0;
            state.ai.input.sel_anchor = None;
            state.ai.input_scroll = 0.0;
            state.ai.mark_auth_code_sent();
            effects.push(SideEffect::Redraw);
            effects.push(SideEffect::ResetImeInput);
            effects.push(SideEffect::SendAiStdin(pending_code));
            return;
        }
        state.ai.cancel_streaming();
        effects.push(SideEffect::Redraw);
        effects.push(SideEffect::KillAiProcess);
        return;
    }

    let raw_prompt = state.ai.input.text.trim().to_string();
    if raw_prompt.is_empty() && state.ai.attachments.is_empty() {
        return;
    }
    state.ai.close_popups();
    state.ai.auth_prompt = None;
    let prompt = state.ai.expand_prompt(&raw_prompt);
    state.ai.input.text.clear();
    state.ai.input.cursor = 0;
    state.ai.input.sel_anchor = None;
    state.ai.input_scroll = 0.0;
    state.ai.scroll = 0;
    state.ai.error.clear();
    state.ai.streaming.clear();
    state.ai.gen_id += 1;
    let gen_id = state.ai.gen_id;
    let history = state.ai.messages.clone();

    state.ai.messages.push(ChatMessage {
        is_user: true,
        content: prompt.clone(),
    });
    state.ai.generating = true;
    effects.push(SideEffect::Redraw);

    effects.push(SideEffect::ResetImeInput);
    effects.push(SideEffect::SpawnAiChat {
        gen_id,
        prompt,
        history,
        backend: "agy".to_string(),
        model_id: state.ai.resolved_model_id(),
    });
}

fn prepare_drawer_translate(
    state: &mut DomainState,
    override_mode: Option<TranslateMode>,
    effects: &mut Vec<SideEffect>,
) {
    state.translate.scroll = 0;
    let clean = state.translate.input.text.trim().to_string();
    if clean.is_empty() {
        state.translate.result.clear();
        state.translate.error.clear();
        effects.push(SideEffect::Redraw);
        return;
    }

    let target = TranslatePolicy::resolve_target(state.translate.force_target, &clean);
    let req_mode = override_mode.unwrap_or(state.translate.force_mode);
    let mode = TranslatePolicy::resolve_mode(
        req_mode,
        state.translate.alt_mode,
        !state.translate.glossary.is_empty(),
        state.translate.tone,
        &target,
        &clean,
    );

    state.translate.result.clear();
    state.translate.error.clear();
    state.translate.active_mode = mode.clone();
    state.translate.target_lang = target.clone();
    state.translate.running = true;
    state.translate.gen_id += 1;
    let gen_id = state.translate.gen_id;
    effects.push(SideEffect::Redraw);

    effects.push(SideEffect::SpawnTranslate {
        gen_id,
        req: TranslateRequest {
            source_text: clean,
            mode,
            target_lang: target,
            tone: state.translate.tone.as_str().to_string(),
            alt_mode: state.translate.alt_mode,
            wiki_mode: false,
            wiki_context: String::new(),
            glossary: state.translate.glossary.clone(),
            cli_backend: state.ai.cli_backend.clone(),
        },
    });
}

fn reduce_click(state: &mut DomainState, action: ClickAction, effects: &mut Vec<SideEffect>) {
    let mut closed_overlay = false;
    if state.drawer.menu_open && action != ClickAction::ToggleMenu {
        state.drawer.menu_open = false;
        closed_overlay = true;
    }
    if state.ai.model_menu_open
        && !matches!(
            action,
            ClickAction::AiToggleModelMenu | ClickAction::AiSelectModel(_)
        )
    {
        state.ai.model_menu_open = false;
        closed_overlay = true;
    }
    if state.ai.effort_menu_open
        && !matches!(
            action,
            ClickAction::AiToggleEffortMenu | ClickAction::AiSelectEffort(_)
        )
    {
        state.ai.effort_menu_open = false;
        closed_overlay = true;
    }
    if state.kbd.kbd_menu_open
        && !matches!(
            action,
            ClickAction::ToggleKbdMenu | ClickAction::SelectKeyboard(_)
        )
    {
        state.kbd.kbd_menu_open = false;
        closed_overlay = true;
    }

    match action {
        ClickAction::SelectTab(idx) => {
            state.drawer.active_tab = TabId::from_index(idx);
            state.ai.close_popups();
            if state.drawer.active_tab == TabId::Ai {
                state.drawer.anim_hero_scramble_epoch = std::time::Instant::now();
            }
            if state.drawer.active_tab == TabId::Term {
                effects.push(SideEffect::EnsureTermPty);
            }
            state.drawer.disarm_submit();
            state.drawer.clear_output_selection();
            if let Some(b) = state.active_input_mut() {
                b.sel_anchor = None;
            }
            effects.push(SideEffect::ResetImeInput);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::ToggleTheme => {
            let next = state.theme.theme.mode.toggle();
            effects.push(SideEffect::ReloadTheme(next));
            effects.push(SideEffect::SaveDrawerPersistence);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::ToggleDrawerSide => {
            state.drawer.side = state.drawer.side.toggle();
            effects.push(SideEffect::SaveDrawerPersistence);
            effects.push(SideEffect::SyncDrawerSide);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::CycleTag => {
            let next_tag = (state.mango.active_tag % 9) + 1;
            effects.push(SideEffect::MangoSwitchTag(next_tag));
        }
        ClickAction::CycleLayout => effects.push(SideEffect::MangoCycleLayout),
        ClickAction::CloseDrawer => effects.push(SideEffect::CloseDrawer),
        ClickAction::LaunchApp(orig_idx) => {
            if let Some((app_id, exec_argv, exec)) = state.apps.all_apps.get(orig_idx).map(|app| {
                (
                    app.id.clone(),
                    app.exec_argv.clone(),
                    app.exec.clone(),
                )
            }) {
                state.apps.record_launch(&app_id);
                effects.push(SideEffect::SaveAppFrecency);
                effects.push(SideEffect::SetDrawerFocus(false));
                effects.push(SideEffect::LaunchApp {
                    argv: exec_argv,
                    fallback_cmd: exec,
                });
            }
        }
        ClickAction::AppsSetViewMode(is_grid) => {
            state.apps.view_mode = if is_grid {
                crate::state::apps_state::AppsViewMode::Grid
            } else {
                crate::state::apps_state::AppsViewMode::List
            };
            state.apps.scroll = 0;
            state.apps.follow_selected = true;
            state.apps.scrollbar_dragging = false;
            effects.push(SideEffect::SaveAppConfig);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiToggleModelMenu => {
            state.ai.model_menu_open = !state.ai.model_menu_open;
            state.ai.effort_menu_open = false;
            state.ai.cmd_palette_open = false;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiSelectModel(idx) => {
            state.ai.model = AiModel::from_index(idx);
            state.ai.model_menu_open = false;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiToggleEffortMenu => {
            state.ai.effort_menu_open = !state.ai.effort_menu_open;
            state.ai.model_menu_open = false;
            state.ai.cmd_palette_open = false;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiSelectEffort(idx) => {
            state.ai.effort = AiEffort::from_index(idx);
            state.ai.effort_menu_open = false;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiToggleCmdPalette => {
            state.ai.model_menu_open = false;
            state.ai.effort_menu_open = false;
            state.ai.cmd_palette_open = !state.ai.cmd_palette_open;
            state.ai.cmd_palette_selected = 0;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiAttachFile => {
            state.ai.close_popups();
            effects.push(SideEffect::SetDrawerFocus(false));
            effects.push(SideEffect::PickFileForAi);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiRemoveAttachment(idx) => {
            if idx < state.ai.attachments.len() {
                state.ai.attachments.remove(idx);
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::AiClear => {
            effects.push(SideEffect::KillAiProcess);
            if state.ai.archive_current_session() {
                effects.push(SideEffect::SaveAiSessions);
            }
            state.ai.clear_conversation();
            state.drawer.clear_output_selection();
            state.drawer.anim_hero_scramble_epoch = std::time::Instant::now();
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiToggleHistory => {
            state.ai.close_popups();
            state.ai.history_open = !state.ai.history_open;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiLoadSession(idx) => {
            effects.push(SideEffect::KillAiProcess);
            if state.ai.load_session(idx) {
                state.drawer.clear_output_selection();
                effects.push(SideEffect::SaveAiSessions);
            }
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiDeleteSession(idx) => {
            if state.ai.delete_session(idx) {
                effects.push(SideEffect::SaveAiSessions);
            }
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiSendOrStop => {
            state.ai.scroll = 0;
            submit_active_input(state, effects);
        }
        ClickAction::AiQuickPrompt(idx) => {
            let prefix = state.ai.quick_prompt(idx);
            state.ai.input.text = format!("{prefix} ");
            state.ai.input.cursor = state.ai.input.text.len();
            state.ai.input.sel_anchor = None;
            state.ai.cmd_palette_open = false;
            state.ai.cmd_palette_selected = 0;
            effects.push(SideEffect::ResetImeInput);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiAuthOpenUrl => {
            if let Some(url) = state
                .ai
                .auth_prompt
                .as_ref()
                .and_then(|p| p.url.clone())
            {
                effects.push(SideEffect::SetDrawerFocus(false));
                effects.push(SideEffect::OpenUrl(url));
            }
        }
        ClickAction::AiAuthInjectClipboard => {
            effects.push(SideEffect::InjectAiAuthFromClipboard);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiAuthOpenTerminal => {
            effects.push(SideEffect::SetDrawerFocus(false));
            effects.push(SideEffect::OpenAiAuthTerminal("agy".to_string()));
        }
        ClickAction::AiAuthDismiss => {
            state.ai.dismiss_auth_prompt();
            effects.push(SideEffect::Redraw);
        }
        ClickAction::CopyAiMessage(idx) => {
            if let Some(msg) = state.ai.messages.get(idx) {
                let text = msg.content.trim();
                if !text.is_empty() {
                    effects.push(SideEffect::CopyToClipboard(text.to_string()));
                    state.drawer.set_copied_feedback(Some(idx));
                }
            }
        }
        ClickAction::CopyCodeBlock(msg_idx, block_idx) => {
            state.ai.sync_md_cache();
            if let Some(Some(blocks)) = state.ai.md_cache.get(msg_idx)
                && let Some(crate::ui::markdown::MdBlock::CodeBlock { code, .. }) = blocks.get(block_idx)
                && !code.is_empty()
            {
                effects.push(SideEffect::CopyToClipboard(code.clone()));
                state.drawer.set_copied_code_feedback(msg_idx, block_idx);
            }
        }
        ClickAction::TranslateToggleMode => {
            state.translate.force_mode = state.translate.force_mode.cycle();
            if !state.translate.input.text.trim().is_empty() {
                prepare_drawer_translate(state, None, effects);
            } else {
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::TranslateCycleTarget => {
            state.translate.force_target = state.translate.force_target.cycle();
            if !state.translate.input.text.trim().is_empty() {
                prepare_drawer_translate(state, None, effects);
            } else {
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::TranslateCycleTone => {
            state.translate.tone = state.translate.tone.cycle();
            if !state.translate.input.text.trim().is_empty() {
                prepare_drawer_translate(state, None, effects);
            } else {
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::TranslateToggleAlt => {
            state.translate.alt_mode = !state.translate.alt_mode;
            if !state.translate.input.text.trim().is_empty() {
                prepare_drawer_translate(state, None, effects);
            } else {
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::TranslateToggleGlossary => {
            state.translate.glossary_open = !state.translate.glossary_open;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::PopupCycleMode => {
            state.translate.cycle_popup_mode();
            effects.push(SideEffect::SavePopupConfig);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::PopupCycleTarget => {
            state.translate.cycle_popup_target();
            effects.push(SideEffect::SavePopupConfig);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::PopupCycleTone => {
            state.translate.cycle_popup_tone();
            effects.push(SideEffect::SavePopupConfig);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::PopupToggleAlt => {
            state.translate.popup_cfg.alt_mode = !state.translate.popup_cfg.alt_mode;
            effects.push(SideEffect::SavePopupConfig);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::PopupToggleGlossary => {
            state.translate.popup_cfg.use_glossary = !state.translate.popup_cfg.use_glossary;
            effects.push(SideEffect::SavePopupConfig);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::PopupFontDec => {
            state.translate.popup_cfg.font_size =
                (state.translate.popup_cfg.font_size - 2.0).clamp(14.0, 44.0);
            effects.push(SideEffect::SavePopupConfig);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::PopupFontInc => {
            state.translate.popup_cfg.font_size =
                (state.translate.popup_cfg.font_size + 2.0).clamp(14.0, 44.0);
            effects.push(SideEffect::SavePopupConfig);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::PopupSizeCycle => {
            state.translate.cycle_popup_size();
            effects.push(SideEffect::SavePopupConfig);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::TranslateGlossaryAddCurrent => {
            if state.translate.add_glossary_current() {
                effects.push(SideEffect::SaveGlossary);
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::TranslateGlossaryRemove(gidx) => {
            if state.translate.remove_glossary(gidx) {
                effects.push(SideEffect::SaveGlossary);
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::TranslateRetryDeep => {
            if !state.translate.input.text.trim().is_empty() {
                prepare_drawer_translate(state, Some(TranslateMode::Deep), effects);
            }
        }
        ClickAction::TranslateClear => {
            state.translate.running = false;
            state.translate.gen_id += 1;
            state.translate.input.text.clear();
            state.translate.input.cursor = 0;
            state.translate.input.sel_anchor = None;
            state.translate.result.clear();
            state.translate.error.clear();
            state.translate.input_scroll = 0.0;
            state.translate.scroll = 0;
            effects.push(SideEffect::KillTranslateProcess);
            effects.push(SideEffect::ResetImeInput);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::TranslateSwap => {
            let res = state.translate.result.trim().to_string();
            if !res.is_empty() {
                state.translate.input.text = res;
                state.translate.input.cursor = state.translate.input.text.len();
                state.translate.input.sel_anchor = None;
                state.translate.input_scroll = 0.0;
                state.translate.force_target = match state.translate.target_lang.as_str() {
                    "en" => TargetLang::Ko,
                    "ko" => TargetLang::En,
                    _ => TargetLang::Auto,
                };
                effects.push(SideEffect::ResetImeInput);
                prepare_drawer_translate(state, None, effects);
            }
        }
        ClickAction::TranslatePaste => {
            effects.push(SideEffect::PasteClipboardAndTranslate);
        }
        ClickAction::TranslateRun => {
            if state.translate.running {
                state.translate.running = false;
                state.translate.gen_id += 1;
                effects.push(SideEffect::Redraw);
                effects.push(SideEffect::KillTranslateProcess);
            } else {
                submit_active_input(state, effects);
            }
        }
        ClickAction::TranslateHistoryPick(idx) => {
            if let Some((hsrc, hres, hlang)) = state.translate.history.get(idx).cloned() {
                state.translate.input.text = hsrc;
                state.translate.input.cursor = state.translate.input.text.len();
                state.translate.input.sel_anchor = None;
                state.translate.result = hres;
                state.translate.target_lang = hlang;
                state.translate.error.clear();
                state.translate.input_scroll = 0.0;
                state.translate.scroll = 0;
                effects.push(SideEffect::ResetImeInput);
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::TranslateHistoryPage(page) => {
            state.translate.set_history_page(page);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::TranslateCopy => {
            let trimmed = state.translate.result.trim();
            if !trimmed.is_empty() {
                effects.push(SideEffect::CopyToClipboard(trimmed.to_string()));
                state.drawer.set_copied_feedback(None);
            }
        }
        ClickAction::ClearTermSearch => {
            state.kbd.input.text.clear();
            state.kbd.input.cursor = 0;
            state.kbd.input.sel_anchor = None;
            state.kbd.term_scroll = 0.0;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SetSystemSubTab(sub) => {
            state.kbd.system_tab = sub;
            state.kbd.term_scroll = 0.0;
            state.kbd.color_edit_field = None;
            state.kbd.color_edit_buf.clear();
            state.drawer.settings_word_focused = false;
            state.drawer.settings_word_editing = None;
            effects.push(SideEffect::ResetImeInput);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SettingsToggleSection(idx) => {
            if idx < 16 {
                state.kbd.appearance_collapsed_mask ^= 1u16 << idx;
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::SettingsCompCycleDecoration => {
            use neuzot_proto::WindowDecorationMode as M;
            state.theme.comp_settings.decoration_mode =
                match state.theme.comp_settings.decoration_mode {
                    M::ServerSide => M::ClientSide,
                    M::ClientSide => M::Auto,
                    M::Auto => M::ServerSide,
                };
            effects.push(SideEffect::SaveCompSettings);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SettingsCompCycleLayout => {
            use neuzot_proto::CompLayoutMode as L;
            state.theme.comp_settings.default_layout =
                match state.theme.comp_settings.default_layout {
                    L::CenterTile => L::Tile,
                    L::Tile => L::Scroller,
                    L::Scroller => L::CenterTile,
                };
            effects.push(SideEffect::SaveCompSettings);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SettingsCompGapStep(delta) => {
            let next = (state.theme.comp_settings.gap_inner + delta).clamp(0, 32);
            state.theme.comp_settings.gap_inner = next;
            state.theme.comp_settings.gap_outer = next;
            effects.push(SideEffect::SaveCompSettings);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SettingsCompToggleBlur => {
            state.theme.comp_settings.blur_enabled = !state.theme.comp_settings.blur_enabled;
            effects.push(SideEffect::SaveCompSettings);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SettingsUiNumStep(field, dir) => {
            field.step(&mut state.theme.ui_config, dir);
            effects.push(SideEffect::SaveUiConfig);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SettingsToggleCustomColors => {
            let mode = state.theme.theme.mode;
            state.theme.ui_config.colors.use_custom_colors =
                !state.theme.ui_config.colors.use_custom_colors;
            effects.push(SideEffect::SaveUiConfig);
            effects.push(SideEffect::ReloadTheme(mode));
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SettingsUiColorFocus(field) => {
            state.drawer.settings_word_focused = false;
            state.drawer.settings_word_editing = None;
            state.kbd.color_edit_buf = field.get(&state.theme.ui_config).to_string();
            state.kbd.color_edit_field = Some(field);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SettingsUiColorCommit => {
            if let Some(field) = state.kbd.color_edit_field {
                let trimmed = state.kbd.color_edit_buf.trim().to_string();
                if theme::parse_css_color(&trimmed).is_some() {
                    field.set(&mut state.theme.ui_config, trimmed);
                    state.kbd.color_edit_field = None;
                    state.kbd.color_edit_buf.clear();
                    effects.push(SideEffect::SaveUiConfig);
                    if field.is_theme_color() {
                        let mode = state.theme.theme.mode;
                        effects.push(SideEffect::ReloadTheme(mode));
                    }
                    effects.push(SideEffect::Redraw);
                }
            }
        }
        ClickAction::SettingsUiColorCancel => {
            state.kbd.color_edit_field = None;
            state.kbd.color_edit_buf.clear();
            effects.push(SideEffect::Redraw);
        }
        ClickAction::TermRestart => {
            state.kbd.clear_term_selection();
            effects.push(SideEffect::RestartTermPty);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::TermNewSession => {
            state.kbd.clear_term_selection();
            effects.push(SideEffect::TermNewSession);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::TermSelectSession(idx) => {
            state.kbd.clear_term_selection();
            effects.push(SideEffect::TermSelectSession(idx));
            effects.push(SideEffect::Redraw);
        }
        ClickAction::TermCloseSession(idx) => {
            state.kbd.clear_term_selection();
            effects.push(SideEffect::TermCloseSession(idx));
            effects.push(SideEffect::Redraw);
        }
        ClickAction::TermToggleSearch => {
            state.kbd.term_search_open = !state.kbd.term_search_open;
            if !state.kbd.term_search_open {
                state.kbd.term_search_query.clear();
                state.kbd.term_search_matches.clear();
                state.kbd.term_search_idx = 0;
            }
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SelectKbdLayer(idx) => {
            state.kbd.layer = idx;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::ToggleKbdMenu => {
            state.kbd.kbd_menu_open = !state.kbd.kbd_menu_open;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SelectKeyboard(idx) => {
            state.kbd.kbd_menu_open = false;
            if let Some(keyboard) = state.kbd.keymap.keyboards.get(idx) {
                let id = keyboard.id.clone();
                state.kbd.keymap = qmk_service::load_keyboard_keymap(&id);
                qmk_service::save_active_keyboard(&id);
                state.kbd.layer = 0;
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::RefreshKbdKeymap => {
            effects.push(SideEffect::RefreshKbdAndKeybinds);
            effects.push(SideEffect::Redraw);
        }
        act @ (ClickAction::LocusActivateRow(_)
        | ClickAction::LocusToggleScope
        | ClickAction::LocusToggleActions
        | ClickAction::LocusToggleInspector
        | ClickAction::LocusRunAction(_)
        | ClickAction::LocusMirrorPickSpace(_)
        | ClickAction::LocusCreateSpaceFocus(_)
        | ClickAction::LocusCreateSpaceSubmit
        | ClickAction::LocusCreateSpaceCancel) => {
            effects.push(SideEffect::LocusClick(act));
        }
        act @ (ClickAction::ControlSelectSection(_)
        | ClickAction::ControlActivateItem(_)
        | ClickAction::ControlAudioVol(_, _)
        | ClickAction::ControlAudioMute(_)
        | ClickAction::ControlToggleWifi
        | ClickAction::ControlToggleBtPower) => {
            effects.push(SideEffect::ControlClick(act));
        }
        ClickAction::ToggleMenu => {
            state.drawer.menu_open = !state.drawer.menu_open;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::MenuKeybinds => {
            state.drawer.menu_open = false;
            effects.push(SideEffect::OpenCheatsheet);
        }
        ClickAction::MenuSettings => {
            state.drawer.menu_open = false;
            state.drawer.info_modal_open = false;
            state.drawer.settings_modal_open = !state.drawer.settings_modal_open;
            if state.drawer.settings_modal_open {
                effects.push(SideEffect::RefreshSystemColorScheme);
            }
            effects.push(SideEffect::Redraw);
        }
        ClickAction::MenuInfo => {
            state.drawer.menu_open = false;
            state.drawer.settings_modal_open = false;
            state.drawer.info_modal_open = !state.drawer.info_modal_open;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::CloseInfoModal => {
            state.drawer.info_modal_open = false;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::CloseSettingsModal => {
            state.drawer.settings_modal_open = false;
            state.drawer.settings_word_focused = false;
            state.drawer.settings_word_editing = None;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::ModalCard => {}
        ClickAction::SettingsToggleColorScheme => {
            let mode = state.theme.theme.mode;
            effects.push(SideEffect::DisableCustomColors);
            effects.push(SideEffect::SystemTheme(SystemThemeOp::ToggleColorScheme));
            effects.push(SideEffect::RefreshSystemColorScheme);
            effects.push(SideEffect::ReloadTheme(mode));
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SettingsSyncMatugen => {
            let mode = state.theme.theme.mode;
            state.theme.accent_override = None;
            effects.push(SideEffect::DisableCustomColors);
            effects.push(SideEffect::SystemTheme(SystemThemeOp::SyncMatugen));
            effects.push(SideEffect::SaveDrawerPersistence);
            effects.push(SideEffect::ReloadTheme(mode));
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SettingsAccent(idx) => {
            if let Some(&(hex, _, _, _)) = theme::ACCENT_PRESETS.get(idx) {
                let mode = state.theme.theme.mode;
                state.theme.accent_override = Some(hex.to_string());
                effects.push(SideEffect::DisableCustomColors);
                effects.push(SideEffect::SystemTheme(SystemThemeOp::SetAccentHex(hex)));
                effects.push(SideEffect::SaveDrawerPersistence);
                effects.push(SideEffect::ReloadTheme(mode));
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::SettingsFontDec => {
            state.drawer.font_size = (state.drawer.font_size - 1.0).clamp(16.0, 32.0);
            effects.push(SideEffect::Redraw);
            effects.push(SideEffect::SaveDrawerPersistence);
        }
        ClickAction::SettingsFontInc => {
            state.drawer.font_size = (state.drawer.font_size + 1.0).clamp(16.0, 32.0);
            effects.push(SideEffect::Redraw);
            effects.push(SideEffect::SaveDrawerPersistence);
        }
        ClickAction::SettingsCycleIconTheme => {
            let mode = state.theme.theme.mode;
            let cur = state.theme.theme.icon_theme.clone();
            effects.push(SideEffect::SystemTheme(SystemThemeOp::CycleIconTheme(cur)));
            effects.push(SideEffect::ReloadTheme(mode));
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SettingsIconSizeDec => {
            let mode = state.theme.theme.mode;
            let next_sz = state.theme.theme.icon_size - 2.0;
            effects.push(SideEffect::SystemTheme(SystemThemeOp::SetIconSize(next_sz)));
            effects.push(SideEffect::ReloadTheme(mode));
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SettingsIconSizeInc => {
            let mode = state.theme.theme.mode;
            let next_sz = state.theme.theme.icon_size + 2.0;
            effects.push(SideEffect::SystemTheme(SystemThemeOp::SetIconSize(next_sz)));
            effects.push(SideEffect::ReloadTheme(mode));
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SettingsOpenConfig => {
            state.drawer.settings_modal_open = false;
            state.drawer.settings_word_focused = false;
            state.drawer.settings_word_editing = None;
            effects.push(SideEffect::SetDrawerFocus(false));
            effects.push(SideEffect::OpenMangoConfigEditor);
        }
        ClickAction::SettingsWordFocusInput => {
            state.kbd.color_edit_field = None;
            state.kbd.color_edit_buf.clear();
            state.drawer.settings_word_focused = true;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SettingsWordSave => {
            let trimmed = state.drawer.settings_word_input.trim().to_string();
            if !trimmed.is_empty() {
                if let Some(idx) = state.drawer.settings_word_editing {
                    if let Some(slot) = state.theme.ui_config.ai_hero_words.get_mut(idx) {
                        *slot = trimmed;
                    }
                } else {
                    state.theme.ui_config.ai_hero_words.push(trimmed);
                }
                state.drawer.settings_word_input.clear();
                state.drawer.settings_word_editing = None;
                state.drawer.settings_word_focused = false;
                state.drawer.anim_hero_scramble_epoch = std::time::Instant::now();
                effects.push(SideEffect::SaveUiConfig);
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::SettingsWordEdit(idx) => {
            if let Some(existing) = state.theme.ui_config.ai_hero_words.get(idx).cloned() {
                state.drawer.settings_word_input = existing;
                state.drawer.settings_word_editing = Some(idx);
                state.drawer.settings_word_focused = true;
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::SettingsWordDelete(idx) => {
            if idx < state.theme.ui_config.ai_hero_words.len() {
                state.theme.ui_config.ai_hero_words.remove(idx);
                if state.drawer.settings_word_editing == Some(idx) {
                    state.drawer.settings_word_editing = None;
                    state.drawer.settings_word_input.clear();
                } else if let Some(ed) = state.drawer.settings_word_editing
                    && ed > idx
                {
                    state.drawer.settings_word_editing = Some(ed - 1);
                }
                state.drawer.anim_hero_scramble_epoch = std::time::Instant::now();
                effects.push(SideEffect::SaveUiConfig);
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::SettingsToggleHeroLoop => {
            state.theme.ui_config.ai_hero_loop_refresh =
                !state.theme.ui_config.ai_hero_loop_refresh;
            state.drawer.anim_hero_scramble_epoch = std::time::Instant::now();
            effects.push(SideEffect::SaveUiConfig);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::MenuQuit => {
            state.drawer.menu_open = false;
            state.drawer.should_quit = true;
        }
        ClickAction::ControlToggleDnd
        | ClickAction::ControlClearNotifications
        | ClickAction::ControlMediaPrev
        | ClickAction::ControlMediaPlayPause
        | ClickAction::ControlMediaNext => {}
    }

    if closed_overlay && !effects.contains(&SideEffect::Redraw) {
        effects.push(SideEffect::Redraw);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mango_ipc::MangoState;
    use crate::services::qmk_service::{KbdKeymapData, KbdLayer};
    use crate::state::{
        ai_state::AiState,
        apps_state::AppsState,
        drawer::DrawerWindowState,
        kbd_state::KbdState,
        theme_state::ThemeState,
        translate_state::TranslateState,
    };
    use crate::theme::{Theme, ThemeMode};
    use crate::tr_popup::PopupTranslateConfig;
    use crate::config::UiConfig;

    fn mock_domain() -> DomainState {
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
            kbd: KbdState::new(
                KbdKeymapData {
                    source: "mock".into(),
                    layers: vec![KbdLayer {
                        index: 0,
                        name: "Base".into(),
                        keys: vec!["A".into(); 4],
                        rows: Vec::new(),
                    }],
                    ..KbdKeymapData::default()
                },
                "keyboard-us".into(),
            ),
        }
    }

    #[test]
    fn drawer_smart_toggle_fsm_and_smart_close_contract() {
        let mut st = mock_domain();
        assert_eq!(query_drawer_state(&st), "closed");
        assert_eq!(
            reduce(&mut st, AppCommand::DrawerSmartToggle),
            vec![SideEffect::OpenDrawer(None)]
        );

        // Simulate open + focused
        st.drawer.surface_mode = SurfaceMode::Drawer;
        st.drawer.drawer_focused = true;
        assert_eq!(query_drawer_state(&st), "focused");
        assert_eq!(
            reduce(&mut st, AppCommand::DrawerSmartToggle),
            vec![SideEffect::SetDrawerFocus(false)]
        );

        // Simulate unfocused ("open")
        st.drawer.drawer_focused = false;
        assert_eq!(query_drawer_state(&st), "open");
        assert_eq!(
            reduce(&mut st, AppCommand::DrawerSmartToggle),
            vec![SideEffect::SetDrawerFocus(true)]
        );
        // SmartClose passes through when unfocused, closes when focused
        assert_eq!(reduce_smart_close(&mut st), (false, vec![]));
        st.drawer.drawer_focused = true;
        assert_eq!(
            reduce_smart_close(&mut st),
            (true, vec![SideEffect::CloseDrawer])
        );
    }

    #[test]
    fn ai_submit_strips_armed_newline_and_cancel_kills_pid() {
        let mut st = mock_domain();
        st.drawer.active_tab = TabId::Ai;
        st.ai.input.text = "Explain Wayland\n".into();
        st.ai.input.cursor = st.ai.input.text.len();
        st.drawer.submit_armed = true;

        let effs = reduce(&mut st, AppCommand::SubmitActiveInput);
        assert!(!st.drawer.submit_armed);
        assert!(st.ai.generating);
        assert_eq!(st.ai.messages.len(), 1);
        assert_eq!(st.ai.messages[0].content, "Explain Wayland");
        assert!(effs.iter().any(|e| matches!(
            e,
            SideEffect::SpawnAiChat { prompt, backend, model_id, .. }
            if prompt == "Explain Wayland"
                && backend == "agy"
                && model_id == "gemini-4-neon-medium"
        )));

        // Calling submit while generating cancels streaming
        st.ai.streaming = "Partial answer".into();
        let cancel_effs = reduce(&mut st, AppCommand::Click(ClickAction::AiSendOrStop));
        assert!(!st.ai.generating);
        assert_eq!(
            cancel_effs,
            vec![SideEffect::Redraw, SideEffect::KillAiProcess]
        );
        assert_eq!(st.ai.messages.len(), 2);
        assert!(st.ai.messages[1].content.contains("[중단됨]"));
    }

    #[test]
    fn translate_swap_glossary_and_popup_options_are_pure() {
        let mut st = mock_domain();
        st.drawer.active_tab = TabId::Translate;
        st.translate.input.text = "drawer".into();
        st.translate.result = "드로어".into();
        st.translate.target_lang = "ko".into();

        let g_effs = reduce(&mut st, AppCommand::Click(ClickAction::TranslateGlossaryAddCurrent));
        assert_eq!(g_effs, vec![SideEffect::SaveGlossary, SideEffect::Redraw]);
        assert_eq!(st.translate.glossary.len(), 1);

        let swap_effs = reduce(&mut st, AppCommand::Click(ClickAction::TranslateSwap));
        assert_eq!(st.translate.input.text, "드로어");
        assert_eq!(st.translate.force_target, TargetLang::En);
        assert!(swap_effs.iter().any(|e| matches!(
            e,
            SideEffect::SpawnTranslate { req, .. } if req.target_lang == "en" && req.mode == "deep"
        )));

        let pop_effs = reduce(&mut st, AppCommand::PopupCycleOption(PopupOption::Mode));
        assert_eq!(st.translate.popup_cfg.mode, "fast");
        assert_eq!(
            pop_effs,
            vec![SideEffect::SavePopupConfig, SideEffect::RetranslateOpenPopup]
        );
    }

    #[test]
    fn width_zoom_emits_expected_effects() {
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;
        st.drawer.drawer_focused = true;

        let (handled, effs) = reduce_smart_width_cycle(&mut st);
        assert!(handled);
        assert_eq!(st.drawer.width_preset, 1);
        assert_eq!(
            effs,
            vec![SideEffect::SaveDrawerPersistence, SideEffect::SyncDrawerSize]
        );

        let (handled_adj, effs_adj) = reduce_smart_width_adjust(&mut st, 40);
        assert!(handled_adj);
        assert_eq!(st.drawer.width_preset, 0);
        assert_eq!(st.drawer.drawer_width, 480);
        assert_eq!(
            effs_adj,
            vec![SideEffect::SaveDrawerPersistence, SideEffect::SyncDrawerSize]
        );
    }

    #[test]
    fn apps_view_mode_command_toggles_and_persists() {
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;
        assert_eq!(
            st.apps.view_mode,
            crate::state::apps_state::AppsViewMode::List
        );

        let effs = reduce(&mut st, AppCommand::AppsToggleViewMode);
        assert_eq!(
            st.apps.view_mode,
            crate::state::apps_state::AppsViewMode::Grid
        );
        assert!(effs.contains(&SideEffect::SaveAppConfig));
        assert!(effs.contains(&SideEffect::Redraw));
    }

    #[test]
    fn apps_view_mode_click_persists_choice() {
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;

        let to_grid = reduce(&mut st, AppCommand::Click(ClickAction::AppsSetViewMode(true)));
        assert_eq!(
            st.apps.view_mode,
            crate::state::apps_state::AppsViewMode::Grid
        );
        assert!(to_grid.contains(&SideEffect::SaveAppConfig));

        let to_list = reduce(&mut st, AppCommand::Click(ClickAction::AppsSetViewMode(false)));
        assert_eq!(
            st.apps.view_mode,
            crate::state::apps_state::AppsViewMode::List
        );
        assert!(to_list.contains(&SideEffect::SaveAppConfig));
    }

    #[test]
    fn apps_grid_wheel_scrolls_by_grid_cols() {
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;
        st.drawer.active_tab = TabId::Apps;
        st.apps.view_mode = crate::state::apps_state::AppsViewMode::Grid;
        st.apps.last_grid_cols = 4;
        st.apps.scroll = 0;

        let _ = reduce(&mut st, AppCommand::ScrollWheel { delta: 1 });
        assert_eq!(st.apps.scroll, 4);
        let _ = reduce(&mut st, AppCommand::ScrollWheel { delta: 1 });
        assert_eq!(st.apps.scroll, 8);
        let _ = reduce(&mut st, AppCommand::ScrollWheel { delta: -1 });
        assert_eq!(st.apps.scroll, 4);
    }

    #[test]
    fn ai_clear_kills_stream_and_attach_clipboard_is_pure_effect() {
        let mut st = mock_domain();
        st.ai.generating = true;
        st.ai.gen_id = 7;
        st.ai.streaming = "partial".into();

        let clear_effs = reduce(&mut st, AppCommand::Click(ClickAction::AiClear));
        assert!(clear_effs.contains(&SideEffect::KillAiProcess));
        assert!(!st.ai.generating);
        assert_eq!(st.ai.gen_id, 8);
        assert!(!st.ai.push_chunk(7, "stale chunk"));

        let att_effs = reduce(&mut st, AppCommand::Click(ClickAction::AiAttachFile));
        assert_eq!(
            att_effs,
            vec![
                SideEffect::SetDrawerFocus(false),
                SideEffect::PickFileForAi,
                SideEffect::Redraw,
            ]
        );

        let _ = reduce(&mut st, AppCommand::Click(ClickAction::AiToggleModelMenu));
        assert!(st.ai.model_menu_open);
        assert!(!st.ai.effort_menu_open);
        let _ = reduce(&mut st, AppCommand::Click(ClickAction::AiSelectModel(5)));
        assert_eq!(st.ai.model, AiModel::Opus55);
        assert!(!st.ai.model_menu_open);

        let _ = reduce(&mut st, AppCommand::Click(ClickAction::AiToggleEffortMenu));
        assert!(st.ai.effort_menu_open);
        let _ = reduce(&mut st, AppCommand::Click(ClickAction::AiSelectEffort(3)));
        assert_eq!(st.ai.effort, AiEffort::XHigh);
        assert!(!st.ai.effort_menu_open);
        // Opus 5.5 does not support xhigh -> falls back to high
        assert_eq!(st.ai.resolved_model_id(), "claude-opus-5-5-high");
    }

    #[test]
    fn copy_code_block_and_slash_palette_filtering_work() {
        let mut st = mock_domain();
        st.ai.messages.push(ChatMessage {
            is_user: false,
            content: "Here is code:\n\n```rust\nlet x = 42;\n```".into(),
        });
        st.ai.sync_md_cache();

        let effs = reduce(&mut st, AppCommand::Click(ClickAction::CopyCodeBlock(0, 1)));
        assert_eq!(effs, vec![SideEffect::CopyToClipboard("let x = 42;".into())]);
        assert_eq!(st.drawer.copied_code_block, Some((0, 1)));

        st.ai.input.text = "/rev".into();
        let filtered = st.ai.filtered_slash_commands();
        assert_eq!(filtered, vec![1]);
    }

    #[test]
    fn settings_ui_num_color_and_section_actions_work() {
        use crate::config::{UiColorField, UiNumField};

        let mut st = mock_domain();
        let orig_pad = st.theme.ui_config.inner_pad;
        let effs = reduce(
            &mut st,
            AppCommand::Click(ClickAction::SettingsUiNumStep(UiNumField::InnerPad, 1)),
        );
        assert_eq!(st.theme.ui_config.inner_pad, orig_pad + 2.0);
        assert!(effs.contains(&SideEffect::SaveUiConfig));

        let _ = reduce(&mut st, AppCommand::Click(ClickAction::SettingsToggleSection(3)));
        assert_eq!(st.kbd.appearance_collapsed_mask, 1 << 3);

        let effs = reduce(&mut st, AppCommand::Click(ClickAction::SettingsToggleCustomColors));
        assert!(st.theme.ui_config.colors.use_custom_colors);
        assert!(effs.contains(&SideEffect::SaveUiConfig));
        assert!(effs.iter().any(|e| matches!(e, SideEffect::ReloadTheme(_))));

        let _ = reduce(
            &mut st,
            AppCommand::Click(ClickAction::SettingsUiColorFocus(UiColorField::AccentColor)),
        );
        assert_eq!(st.kbd.color_edit_field, Some(UiColorField::AccentColor));
        st.kbd.color_edit_buf = "#123456".to_string();
        let effs = reduce(&mut st, AppCommand::Click(ClickAction::SettingsUiColorCommit));
        assert_eq!(st.theme.ui_config.colors.accent_color, "#123456");
        assert_eq!(st.kbd.color_edit_field, None);
        assert!(effs.contains(&SideEffect::SaveUiConfig));
        assert!(effs.iter().any(|e| matches!(e, SideEffect::ReloadTheme(_))));
    }

    #[test]
    fn settings_ai_hero_words_add_edit_delete() {
        let mut st = mock_domain();
        assert_eq!(
            st.theme.ui_config.ai_hero_words,
            vec!["Welcome to the Matrix, Neo.".to_string()]
        );

        // Add
        st.drawer.settings_word_input = "Follow the white rabbit.".into();
        let add_effs = reduce(&mut st, AppCommand::Click(ClickAction::SettingsWordSave));
        assert!(add_effs.contains(&SideEffect::SaveUiConfig));
        assert_eq!(st.theme.ui_config.ai_hero_words.len(), 2);

        // Edit
        let _ = reduce(&mut st, AppCommand::Click(ClickAction::SettingsWordEdit(1)));
        assert_eq!(st.drawer.settings_word_editing, Some(1));
        st.drawer.settings_word_input = "Wake up, Neo.".into();
        let _ = reduce(&mut st, AppCommand::Click(ClickAction::SettingsWordSave));
        assert_eq!(st.theme.ui_config.ai_hero_words[1], "Wake up, Neo.");

        // Delete
        let del_effs = reduce(&mut st, AppCommand::Click(ClickAction::SettingsWordDelete(0)));
        assert!(del_effs.contains(&SideEffect::SaveUiConfig));
        assert_eq!(st.theme.ui_config.ai_hero_words, vec!["Wake up, Neo.".to_string()]);
    }

    #[test]
    fn apps_launch_unfocuses_drawer_instead_of_closing() {
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;
        st.drawer.drawer_focused = true;
        st.apps.all_apps.push(crate::apps::AppEntry {
            id: "firefox".into(),
            name: "Firefox".into(),
            exec: "firefox".into(),
            exec_argv: vec!["firefox".into()],
            exec_bin: "firefox".into(),
            ..Default::default()
        });

        let effs = reduce(&mut st, AppCommand::Click(ClickAction::LaunchApp(0)));
        assert_eq!(
            effs,
            vec![
                SideEffect::SaveAppFrecency,
                SideEffect::SetDrawerFocus(false),
                SideEffect::LaunchApp {
                    argv: vec!["firefox".into()],
                    fallback_cmd: "firefox".into(),
                },
            ]
        );
        assert_eq!(st.apps.frecency.get("firefox").map(|f| f.count), Some(1));
    }

    #[test]
    fn ai_auth_waiting_submits_code_to_stdin_instead_of_canceling() {
        let mut st = mock_domain();
        st.drawer.active_tab = TabId::Ai;
        st.ai.cli_backend = "agy".into();
        st.ai.gen_id = 3;
        st.ai.generating = true;
        assert!(st.ai.push_stderr(
            3,
            "Visit https://accounts.google.com/o/oauth2/auth and enter authorization code:"
        ));

        // Submitting non-empty input injects code into stdin and does NOT cancel or leak into chat messages
        st.ai.input.text = "  4/0A-secret-code  ".into();
        st.ai.input.cursor = st.ai.input.text.len();
        let effs = reduce(&mut st, AppCommand::SubmitActiveInput);
        assert!(st.ai.generating);
        assert!(st.ai.messages.is_empty());
        assert!(st.ai.input.text.is_empty());
        assert_eq!(
            effs,
            vec![
                SideEffect::Redraw,
                SideEffect::ResetImeInput,
                SideEffect::SendAiStdin("4/0A-secret-code".into()),
            ]
        );
        assert_eq!(
            st.ai.auth_prompt.as_ref().map(|p| p.status),
            Some(crate::state::ai_state::AuthPromptStatus::CodeSent)
        );

        // Auth card button clicks emit expected side effects
        assert_eq!(
            reduce(&mut st, AppCommand::Click(ClickAction::AiAuthOpenUrl)),
            vec![
                SideEffect::SetDrawerFocus(false),
                SideEffect::OpenUrl("https://accounts.google.com/o/oauth2/auth".into()),
            ]
        );
        assert_eq!(
            reduce(&mut st, AppCommand::Click(ClickAction::AiAuthInjectClipboard)),
            vec![SideEffect::InjectAiAuthFromClipboard, SideEffect::Redraw]
        );
        assert_eq!(
            reduce(&mut st, AppCommand::Click(ClickAction::AiAuthOpenTerminal)),
            vec![
                SideEffect::SetDrawerFocus(false),
                SideEffect::OpenAiAuthTerminal("agy".into()),
            ]
        );
        assert_eq!(
            reduce(&mut st, AppCommand::Click(ClickAction::AiAuthDismiss)),
            vec![SideEffect::Redraw]
        );
        assert!(st.ai.auth_prompt.is_none());
    }

    #[test]
    fn dismiss_overlays_and_click_auto_close_menus() {
        let mut st = mock_domain();
        st.drawer.menu_open = true;
        st.drawer.info_modal_open = true;
        st.drawer.settings_modal_open = true;
        st.ai.model_menu_open = true;
        st.ai.effort_menu_open = true;

        let effs = reduce(&mut st, AppCommand::DismissOverlays);
        assert_eq!(effs, vec![SideEffect::Redraw]);
        assert!(!st.drawer.menu_open);
        assert!(!st.drawer.info_modal_open);
        assert!(!st.drawer.settings_modal_open);
        assert!(!st.ai.model_menu_open);
        assert!(!st.ai.effort_menu_open);

        // No-op when all overlays are already closed
        assert!(reduce(&mut st, AppCommand::DismissOverlays).is_empty());

        // Clicking an unrelated action closes open menus, while keeping matching menu open
        st.drawer.menu_open = true;
        st.ai.model_menu_open = true;
        let effs_click = reduce(&mut st, AppCommand::Click(ClickAction::AiToggleModelMenu));
        assert!(effs_click.contains(&SideEffect::Redraw));
        assert!(!st.drawer.menu_open);
        assert!(!st.ai.model_menu_open); // toggled closed by AiToggleModelMenu

        st.drawer.menu_open = true;
        st.ai.effort_menu_open = true;
        let _ = reduce(&mut st, AppCommand::Click(ClickAction::AiToggleEffortMenu));
        assert!(!st.drawer.menu_open);
    }
}
