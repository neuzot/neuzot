use std::sync::Arc;

use crate::AppState;
use crate::app::{AppCommand, ClipboardRequestKind, SideEffect, SystemThemeOp, reducer};
use crate::apps::{launch_app_with_fallback, save_app_frecency};
use crate::comp_ipc;
use crate::paths;
use crate::services::{
    ai_backend,
    drawer_persistence::{
        PersistedDrawerState, detect_system_font_size, save_persisted_drawer_state,
    },
    process::{
        copy_to_clipboard, copy_to_clipboard_with_status, kill_pid, launch_detached,
        launch_detached_with_status,
    },
    translate_provider::spawn_translate,
};
use crate::state::{SettingsEditor, TabId};
use crate::state::files::Notice as FileNotice;
use crate::theme;
use crate::ui::ClickAction;
use neuzot_keyboard::load_kbd_keymap;
use neuzot_translation::store::save_glossary;

fn settings_editor_command(editor: SettingsEditor) -> std::process::Command {
    let target = match editor {
        SettingsEditor::MouseButtons => "mouse",
        SettingsEditor::PingDial => "pingdial",
        SettingsEditor::Popup => "popup",
    };
    let mut command = std::process::Command::new("/usr/bin/neuzot-ctl");
    command.args(["settings", target]);
    command
}

fn settings_editor_exit(
    editor: SettingsEditor,
    lang: crate::config::UiLanguage,
    ok: bool,
) -> Option<crate::ipc::IpcCommand> {
    use crate::ipc::IpcCommand;
    if ok {
        return (editor == SettingsEditor::Popup).then_some(IpcCommand::PopupEditorClosed);
    }
    Some(IpcCommand::Toast(format!(
        "{} · {}",
        editor.label(lang),
        lang.pick(
            "설정을 열 수 없습니다. 설치를 확인하세요.",
            "Could not open settings. Check installation.",
        ),
    )))
}

fn focus_window(id: u64) -> bool {
    comp_ipc::send_comp_ipc(&format!("focus-id {id}")).as_deref() == Some("ok")
        && comp_ipc::query_comp_json("focused").and_then(|v| v["id"].as_u64()) == Some(id)
}

impl AppState {
    pub(crate) fn is_term_cli_active(&self) -> bool {
        self.domain.drawer.surface_mode == crate::SurfaceMode::Drawer
            && self.domain.drawer.drawer_focused
            && self.domain.drawer.active_tab == TabId::Term
            && !self.domain.drawer.info_modal_open
            && !self.domain.drawer.menu_open
    }

    pub(crate) fn refresh_term_snapshot(&mut self) {
        self.domain.kbd.term_snapshot_pending = false;
        // Synced with ~/.config/kitty/kitty.conf (foreground #eef0f2, background #000000)
        let default_fg = [238, 240, 242];
        let default_bg = [0, 0, 0];
        self.domain.kbd.term_snapshot = self.runtime.term_pty.snapshot(default_fg, default_bg);
        if self.domain.kbd.term_search_open && !self.domain.kbd.term_search_query.is_empty() {
            self.domain.kbd.term_search_matches = self
                .runtime
                .term_pty
                .search_visible(&self.domain.kbd.term_search_query);
            if self.domain.kbd.term_search_matches.is_empty() {
                self.domain.kbd.term_search_idx = 0;
            } else {
                self.domain.kbd.term_search_idx %= self.domain.kbd.term_search_matches.len();
            }
        } else {
            self.domain.kbd.term_search_matches.clear();
            self.domain.kbd.term_search_idx = 0;
        }
    }

    pub(crate) fn sync_term_pty_size(&mut self) {
        if !self.is_term_cli_active() {
            return;
        }
        let (cols, rows) = self.domain.kbd.desired_term_grid;
        if !self.runtime.term_pty.is_alive() {
            self.runtime.term_pty.ensure_started(cols, rows);
            self.refresh_term_snapshot();
            self.domain.drawer.dirty = true;
        } else if self.domain.kbd.term_snapshot.cols != cols
            || self.domain.kbd.term_snapshot.rows != rows
        {
            self.runtime.term_pty.resize(cols, rows);
            self.refresh_term_snapshot();
            self.domain.drawer.dirty = true;
        }
    }

    /// Offloads a blocking `wl-paste` call to a worker thread and resumes the
    /// original intent when `AiEvent::ClipboardDone` arrives on the loop.
    fn clipboard_destination(&self, kind: ClipboardRequestKind) -> Option<super::clipboard::Destination> {
        super::clipboard::Destination::capture(&self.domain, kind, self.runtime.term_pty.input_epoch())
    }

    pub(crate) fn request_clipboard(&mut self, primary: bool, kind: ClipboardRequestKind) {
        let Some(target) = self.clipboard_destination(kind) else {
            return;
        };
        let request_id = self.runtime.clipboard_next_id.wrapping_add(1).max(1);
        self.runtime.clipboard_next_id = request_id;
        self.runtime.clipboard_requests.retain(|_, (previous, _)| {
            *previous != kind && !(kind == ClipboardRequestKind::PasteAndTranslate
                && *previous == ClipboardRequestKind::AutoloadPrimaryTranslate)
        });
        self.runtime.clipboard_requests.insert(request_id, (kind, target));
        let tx = self.runtime.ai_tx.clone();
        std::thread::spawn(move || {
            let text = crate::services::process::read_clipboard(primary);
            let _ = tx.send(ai_backend::AiEvent::ClipboardDone { request_id, text });
        });
    }

    pub(crate) fn handle_clipboard_result(&mut self, request_id: u64, raw: &str) {
        let Some((kind, target)) = self.runtime.clipboard_requests.remove(&request_id) else {
            return;
        };
        if self.clipboard_destination(kind) != Some(target) {
            return;
        }
        let clean = raw.trim();
        match kind {
            ClipboardRequestKind::AutoloadPrimaryTranslate => {
                if !clean.is_empty() && clean != self.domain.translate.input.text {
                    self.domain.translate.input.text = clean.to_string();
                    self.domain.translate.input.cursor = self.domain.translate.input.text.len();
                    self.domain.translate.input_scroll = 0.0;
                    self.clear_selection();
                    self.dispatch(AppCommand::TriggerTranslate(None));
                }
            }
            ClipboardRequestKind::InjectAiAuth => {
                if clean.is_empty() {
                    self.show_toast(
                        self.domain.theme.ui_config.language.pick("클립보드가 비어 있습니다", "Clipboard is empty"),
                    );
                } else {
                    let sent = self
                        .runtime
                        .ai_stdin_tx
                        .as_ref()
                        .is_some_and(|tx| tx.send(format!("{clean}\n")).is_ok());
                    if sent {
                        self.domain.ai.mark_auth_code_sent();
                        self.show_toast(
                            self.domain.theme.ui_config.language.pick("✓ 클립보드 인증 코드 전송됨", "✓ Code sent from clipboard"),
                        );
                    } else {
                        self.domain.ai.mark_auth_process_exited();
                        self.show_toast(
                            self.domain.theme.ui_config.language.pick("실행 중인 AI 세션이 없습니다 · 터미널 로그인을 사용하세요", "No AI session. Sign in from the terminal."),
                        );
                    }
                }
                self.domain.drawer.dirty = true;
            }
            ClipboardRequestKind::PasteAndTranslate => {
                if !clean.is_empty() {
                    self.domain.translate.input.text = clean.to_string();
                    self.domain.translate.input.cursor = self.domain.translate.input.text.len();
                    self.domain.translate.input_scroll = 0.0;
                    self.clear_selection();
                    self.reset_ime_input();
                    self.dispatch(AppCommand::TriggerTranslate(None));
                }
            }
            ClipboardRequestKind::PasteIntoActiveInput => {
                if !raw.is_empty() {
                    if self.is_term_cli_active() {
                        self.domain.kbd.clear_term_selection();
                        self.runtime.term_pty.write_paste(raw);
                        self.refresh_term_snapshot();
                    } else {
                        if self.domain.editing_memo() {
                            self.domain.memo.detect_paste(raw);
                        }
                        self.insert_at_cursor(raw);
                        if self.domain.apps_active() {
                            self.domain.apps.reset_selection();
                        }
                    }
                    self.domain.drawer.dirty = true;
                }
            }
        }
    }

    pub(crate) fn dispatch(&mut self, cmd: AppCommand) {
        // Commit into the current editor before the reducer changes its owner.
        let opening_terminal = matches!(
            cmd,
            AppCommand::TerminalCopyDone { id, ok: true }
                if reducer::terminal_copy_current(&self.domain, id)
        );
        let changing_editor = matches!(
            cmd,
            AppCommand::Quit
                | AppCommand::Click(ClickAction::MenuQuit)
                | AppCommand::CycleTab { .. }
                | AppCommand::OpenTab(_)
                | AppCommand::OpenApps
                | AppCommand::ToggleAppsFiles
                | AppCommand::AppsToggleViewMode
                | AppCommand::ControlOpen(_)
                | AppCommand::ControlToggle(_)
                | AppCommand::Click(ClickAction::SidebarAlerts)
                | AppCommand::Click(ClickAction::OpenDashboard | ClickAction::Git(_))
                | AppCommand::Click(ClickAction::OpenActivity)
                | AppCommand::OpenSystemKeyboard
                | AppCommand::CheatsheetToggle
                | AppCommand::Click(
                    ClickAction::SelectTab(_)
                        | ClickAction::ShowApps
                        | ClickAction::AppsSetViewMode(_)
                        | ClickAction::Files(_)
                        | ClickAction::Memo(
                            crate::state::memo::Action::SwitchMode
                                | crate::state::memo::Action::SetMode(_)
                                | crate::state::memo::Action::Menu
                                | crate::state::memo::Action::Pick(_)
                                | crate::state::memo::Action::Reformat
                                | crate::state::memo::Action::Diagnostic
                                | crate::state::memo::Action::Choose(_)
                                | crate::state::memo::Action::Fold(_)
                                | crate::state::memo::Action::Format(_)
                        )
                        | ClickAction::MemoNew
                        | ClickAction::MemoOpen(_)
                        | ClickAction::MemoList
                        | ClickAction::MemoRetry
                        | ClickAction::SetSystemSubTab(_)
                        | ClickAction::AiQuickPrompt(_)
                        | ClickAction::AiInsertSkill(_)
                )
        );
        if (changing_editor || opening_terminal)
            && self.domain.preserve_drawer_preedit(&self.runtime.wl.ime_preedit)
        {
            self.reset_ime_input();
        }
        if matches!(
            cmd,
            AppCommand::SubmitActiveInput
                | AppCommand::TriggerTranslate(_)
                | AppCommand::Click(
                    ClickAction::AiSendOrStop
                        | ClickAction::TranslateRun
                        | ClickAction::TranslateRetryDeep
                )
        ) {
            self.commit_ime_preedit();
        }
        // The popup writes the same translation profile and consent. A
        // confirmation must never be reused after its recipient changes.
        if matches!(cmd, AppCommand::TriggerTranslate(_))
            || (self.domain.drawer.active_tab == TabId::Translate
                && matches!(
                    cmd,
                    AppCommand::SubmitActiveInput
                        | AppCommand::Click(
                            ClickAction::TranslateRun
                                | ClickAction::TranslateRetryDeep
                                | ClickAction::TranslateToggleSettings
                                | ClickAction::TranslateToggleMode
                                | ClickAction::TranslateCycleTone
                                | ClickAction::TranslateCycleTarget
                                | ClickAction::TranslateToggleAlt
                                | ClickAction::TranslateSwap
                                | ClickAction::Request(_)
                        )
                ))
        {
            let latest = crate::state::translate_state::routing::Setup::load();
            if latest != self.domain.translate.setup {
                self.domain.translate.setup = latest;
                if self.domain.ai.panel.take().is_some() {
                    self.domain.drawer.dirty = true;
                    self.show_toast(self.domain.theme.ui_config.language.pick(
                        "번역 설정이 변경되었습니다. 다시 확인하세요.",
                        "Translation preferences changed. Review and try again.",
                    ));
                    return;
                }
            }
        }
        let effects = reducer::reduce(&mut self.domain, cmd);
        self.execute_effects(effects);
    }

    pub(crate) fn execute_effects(&mut self, effects: Vec<SideEffect>) {
        for effect in effects {
            match effect {
                SideEffect::Quit => {
                    if self.domain.memo.flush() {
                        self.domain.drawer.should_quit = true;
                    } else {
                        self.domain.drawer.close_menu();
                        self.domain.drawer.info_modal_open = false;
                        self.dispatch(AppCommand::OpenTab(TabId::Memo));
                        self.domain.drawer.dirty = true;
                    }
                }
                SideEffect::Memo(command) => {
                    use super::MemoCommand;
                    let memo = &mut self.domain.memo;
                    match command {
                        MemoCommand::Act(action) => memo.act(action),
                        MemoCommand::Refresh => { memo.refresh(); }
                        MemoCommand::Flush => { memo.flush(); }
                        MemoCommand::New => { memo.new_note(); }
                        MemoCommand::Open(index) => { memo.open(index); }
                        MemoCommand::List => { memo.show_list(); }
                        MemoCommand::Retry if !memo.is_dirty() => { memo.refresh(); }
                        MemoCommand::Retry => { memo.flush(); }
                    }
                    self.domain.drawer.mouse_selecting = false;
                    self.domain.drawer.reset_cursor_blink();
                    self.domain.drawer.dirty = true;
                }
                SideEffect::OpenDrawer(tab) => self.open_drawer(tab),
                SideEffect::CloseDrawer => self.close_drawer(),
                SideEffect::SetDrawerFocus(focused) => self.set_drawer_focus(focused),
                SideEffect::SyncDrawerSize => self.sync_drawer_size(),
                SideEffect::SyncDrawerSide => self.sync_drawer_side(),
                SideEffect::OpenWindows => {
                    if comp_ipc::send_comp_ipc("overview").as_deref() == Some("ok") {
                        self.set_drawer_focus(false);
                    }
                }
                SideEffect::ControlClick(act) => self.handle_control_click(act),
                SideEffect::ResetImeInput => self.reset_ime_input(),
                SideEffect::MaybeAutoloadPrimaryTranslate => {
                    self.maybe_autoload_primary_translate();
                }
                SideEffect::SaveDrawerPersistence => self.persist_drawer_state(),
                SideEffect::SaveAiSessions => {
                    crate::services::ai_history::save_ai_sessions(&self.domain.ai.sessions);
                }
                SideEffect::LoadAiCatalog => {
                    if let Some(request) = self.domain.ai.begin_catalog_load() {
                        let backend = self.domain.ai.cli_backend.clone();
                        let tx = self.runtime.ai_tx.clone();
                        std::thread::spawn(move || {
                            let catalog = ai_backend::installed_catalog(&backend);
                            let _ = tx.send(ai_backend::AiEvent::Catalog { request, catalog });
                        });
                    }
                }
                SideEffect::KeyHub(action, id) => {
                    let tx = self.runtime.hub_tx.clone();
                    let section = self.domain.hub.section;
                    std::thread::spawn(move || {
                        let _ = tx.send(crate::state::keyhub::execute(action, &id, section));
                    });
                }
                SideEffect::Gather { gen_id, job } => {
                    let tx = self.runtime.ai_tx.clone();
                    let lang = self.domain.theme.ui_config.language;
                    std::thread::spawn(move || {
                        let _ = tx.send(crate::services::ai_materials::collect(*job, gen_id, lang));
                    });
                }
                SideEffect::SaveConsent => {
                    if let Some(pair) = &self.domain.translate.setup.consent
                        && pair.save().is_err()
                    {
                        self.domain.translate.setup.consent = None;
                        self.show_toast(self.domain.theme.ui_config.language.pick(
                            "자동 번역 동의를 저장할 수 없습니다.",
                            "Could not save consent.",
                        ));
                    }
                }
                SideEffect::LoadAgyModels => {
                    if !self.domain.ai.agy_loading {
                        self.domain.ai.agy_loading = true;
                        self.domain.ai.agy_models.clear();
                        ai_backend::fetch_agy_models(self.runtime.ai_tx.clone());
                    }
                }
                kind @ (SideEffect::SaveAppConfig
                | SideEffect::SaveChatConfig
                | SideEffect::SaveTranslationConfig) => {
                    let saved = crate::config::update_app_config(|cfg| match kind {
                        SideEffect::SaveChatConfig => {
                            let mut profiles = cfg.ai.profiles();
                            profiles.chat.clone_from(&self.domain.ai.profile);
                            cfg.ai.set_profiles(profiles);
                            if cfg.ai.backend != self.domain.ai.cli_backend
                                && cfg.translate.legacy_backend.is_none()
                            {
                                cfg.translate.legacy_backend = Some(cfg.ai.backend.clone());
                            }
                            cfg.ai.backend.clone_from(&self.domain.ai.cli_backend);
                        }
                        SideEffect::SaveTranslationConfig => {
                            let mut profiles = cfg.ai.profiles();
                            profiles
                                .translation
                                .clone_from(&self.domain.translate.setup.profile);
                            cfg.ai.set_profiles(profiles);
                            cfg.translate.drawer_mode =
                                Some(self.domain.translate.force_mode.as_str().into());
                        }
                        _ => {
                            cfg.apps.view_mode = self.domain.apps.view_mode.into();
                            cfg.apps.show_search = self.domain.files.show_search;
                            cfg.apps.show_hidden = self.domain.files.show_hidden;
                            cfg.apps.preview = self.domain.files.preview.enabled;
                        }
                    });
                    if saved.is_err() {
                        self.show_toast(
                            self.domain
                                .theme
                                .ui_config
                                .language
                                .pick("설정을 저장할 수 없습니다.", "Could not save settings."),
                        );
                    }
                }
                SideEffect::SaveUiConfig => {
                    self.refresh_shortcuts(false);
                    self.domain.theme.ui_config_mtime =
                        crate::config::save_ui_config(&self.domain.theme.ui_config);
                }
                SideEffect::OpenSettingsEditor(editor) => {
                    let mut command = settings_editor_command(editor);
                    let lang = self.domain.theme.ui_config.language;
                    let tx = self.runtime.ipc_tx.clone();
                    let done = move |ok| {
                        if let Some(event) = settings_editor_exit(editor, lang, ok) {
                            let _ = tx.send(event);
                        }
                    };
                    // The dispatcher can start successfully but fail to find the installed editor.
                    match launch_detached_with_status(&mut command, done.clone()) {
                        Ok(()) => self.set_drawer_focus(false),
                        Err(error) => {
                            eprintln!("Could not launch {command:?}: {error}");
                            done(false);
                        }
                    }
                }
                SideEffect::RefreshPointerCapabilities => {
                    let tx = self.runtime.pointer_status_tx.clone();
                    std::thread::spawn(move || {
                        let caps = crate::comp_ipc::query_comp_json("status")
                            .and_then(|json| serde_json::from_value(json["pointer_capabilities"].clone()).ok())
                            .unwrap_or_default();
                        let _ = tx.send(caps);
                    });
                }
                SideEffect::SavePointerPreferences(next) => {
                    let previous = self.domain.theme.comp_settings.clone();
                    if let Err(error) = super::pointer::persist(
                        &mut self.domain.theme.comp_settings,
                        next,
                        |candidate| neuzot_comp_settings::save(&previous, candidate).map(|_| ()),
                    ) {
                        eprintln!("Could not save pointer preferences: {error}");
                        let lang = self.domain.theme.ui_config.language;
                        self.dispatch(AppCommand::Toast(
                            lang.pick(
                                "포인터 설정을 저장하지 못했습니다",
                                "Could not save pointer settings",
                            )
                            .into(),
                        ));
                    }
                    self.domain.drawer.dirty = true;
                }
                SideEffect::SaveCompSettings(previous) => {
                    match neuzot_comp_settings::save(&previous, &self.domain.theme.comp_settings) {
                        Ok(merged) => self.domain.theme.comp_settings = merged,
                        Err(error) => {
                            self.domain.theme.comp_settings = neuzot_comp_settings::load().unwrap_or(previous);
                            eprintln!("[drawer] could not save compositor preferences: {error}");
                            let lang = self.domain.theme.ui_config.language;
                            self.dispatch(AppCommand::Toast(lang.pick(
                                "창 설정을 저장하지 못했습니다. 현재 설정을 확인해 주세요.",
                                "Could not save window settings. Check the current values.",
                            ).into()));
                        }
                    }
                }
                SideEffect::ResetZoomToSystem => {
                    self.domain.drawer.font_size = detect_system_font_size();
                    self.persist_drawer_state();
                }
                SideEffect::Redraw => self.domain.drawer.dirty = true,
                SideEffect::SaveGlossary => save_glossary(&self.domain.translate.glossary),
                SideEffect::ReloadPopupConfig => {
                    self.domain.popup_cfg = neuzot_popup_settings::PopupTranslateConfig::load();
                }
                SideEffect::SavePopupConfig { previous } => {
                    match self.domain.popup_cfg.save_changes(&previous) {
                        Ok(merged) => self.domain.popup_cfg = merged,
                        Err(e) => {
                            eprintln!("[drawer] could not save translation popup settings: {e}");
                            self.domain.popup_cfg =
                                neuzot_popup_settings::PopupTranslateConfig::load();
                            let lang = self.domain.theme.ui_config.language;
                            let message = if e.kind() == std::io::ErrorKind::WouldBlock {
                                lang.pick(
                                    "다른 곳에서 변경한 팝업 설정을 다시 불러왔습니다.",
                                    "Popup settings changed elsewhere and have been reloaded.",
                                )
                            } else {
                                lang.pick(
                                    "번역 팝업 설정을 저장할 수 없습니다.",
                                    "Could not save translation popup settings.",
                                )
                            };
                            self.show_toast(message);
                        }
                    }
                }
                SideEffect::ReloadTheme(mode) => self.domain.theme.reload(mode),
                SideEffect::ApplyAppearance(value) => {
                    self.domain.theme.observe(value);
                    self.domain.drawer.dirty = true;
                }
                SideEffect::DisableCustomColors => {
                    if self.domain.theme.disable_custom_colors_for_system_theme() {
                        self.domain.theme.ui_config_mtime =
                            crate::config::save_ui_config(&self.domain.theme.ui_config);
                    }
                }
                SideEffect::SystemTheme(op) => match op {
                    SystemThemeOp::ToggleColorScheme => theme::toggle_system_color_scheme(),
                    SystemThemeOp::SyncMatugen => theme::sync_matugen_theme(),
                    SystemThemeOp::SetAccentHex(hex) => theme::set_system_accent_hex(hex),
                    SystemThemeOp::CycleIconTheme(cur) => theme::cycle_system_icon_theme(&cur),
                    SystemThemeOp::SetIconSize(sz) => theme::set_system_icon_size(sz),
                },
                SideEffect::SpawnAiChat {
                    gen_id,
                    prompt,
                    selection,
                    sandbox,
                } => {
                    let (stdin_tx, stdin_rx) = std::sync::mpsc::channel();
                    self.runtime.ai_stdin_tx = (selection.provider != "codex"
                        && !ai_backend::pipe_prompt(&prompt))
                    .then_some(stdin_tx);
                    ai_backend::spawn_chat(
                        gen_id,
                        prompt,
                        selection,
                        sandbox,
                        Arc::clone(&self.domain.ai.pid),
                        stdin_rx,
                        self.runtime.ai_tx.clone(),
                    );
                }
                SideEffect::SendAiStdin(code) => {
                    let clean = code.trim();
                    if clean.is_empty() {
                        continue;
                    }
                    let sent = self
                        .runtime
                        .ai_stdin_tx
                        .as_ref()
                        .is_some_and(|tx| tx.send(format!("{clean}\n")).is_ok());
                    if sent {
                        self.domain.ai.mark_auth_code_sent();
                        self.show_toast(
                            self.domain.theme.ui_config.language.pick("✓ 인증 코드 전송됨", "✓ Code sent"),
                        );
                    } else {
                        self.domain.ai.mark_auth_process_exited();
                        self.show_toast(
                            self.domain.theme.ui_config.language.pick("실행 중인 AI 세션이 없습니다 · 터미널 로그인을 사용하세요", "No AI session. Sign in from the terminal."),
                        );
                    }
                }
                SideEffect::InjectAiAuthFromClipboard => {
                    self.request_clipboard(false, ClipboardRequestKind::InjectAiAuth);
                }
                SideEffect::FileRequest(request) => {
                    if let crate::services::files::Work::Read(path) = &request.work {
                        // Watch before the worker scans so changes during a read aren't lost.
                        let watches = &mut self.runtime.file_watches;
                        watches.resize_with(1, Default::default);
                        watches[0].arm(path);
                    }
                    if let Err(err) = self.runtime.files_tx.send(*request) {
                        let effects = self.domain.finish_files(crate::services::files::Reply {
                            serial: err.0.serial,
                            result: Err(FileNotice::Local(neuzot_file_system::Error::Io(
                                std::io::ErrorKind::BrokenPipe,
                            ))),
                        });
                        self.execute_effects(effects);
                    }
                }
                SideEffect::TerminalAt(path) => {
                    let (cols, rows) = self.domain.kbd.desired_term_grid;
                    if self.runtime.term_pty.new_session(cols, rows, Some(path)) {
                        self.domain.kbd.clear_term_selection();
                        self.domain.kbd.term_search_open = false;
                        self.refresh_term_snapshot();
                        self.dispatch(AppCommand::OpenTab(TabId::Term));
                    } else {
                        self.domain.files.notice = Some(FileNotice::TermFailed);
                        self.domain.drawer.dirty = true;
                    }
                }
                SideEffect::OpenUrl(url) => {
                    let _ = launch_detached(std::process::Command::new("xdg-open").arg(&url));
                }
                SideEffect::OpenAiAuthTerminal(backend) => {
                    ai_backend::spawn_auth_terminal(&backend);
                }
                SideEffect::KillAiProcess => {
                    self.runtime.ai_stdin_tx = None;
                    kill_pid(&self.domain.ai.pid);
                }
                SideEffect::SpawnTranslate {
                    gen_id,
                    req,
                    selection,
                } => {
                    spawn_translate(
                        gen_id,
                        *req,
                        selection,
                        Arc::clone(&self.domain.translate.pid),
                        self.runtime.ai_tx.clone(),
                    );
                }
                SideEffect::KillTranslateProcess => kill_pid(&self.domain.translate.pid),
                SideEffect::CopyToClipboard(text) => copy_to_clipboard(&text),
                SideEffect::Quota(command) => {
                    crate::services::quota::command(command);
                }
                SideEffect::CopyGitText(id, text) => {
                    let tx = self.runtime.control_client.events.clone();
                    copy_to_clipboard_with_status(text, move |ok| {
                        let _ = tx.send(crate::services::control_backend::ControlEvent::GitCopied(id, ok));
                    });
                }
                SideEffect::CopyForTerminal { id, text } => {
                    let tx = self.runtime.terminal_copy_tx.clone();
                    copy_to_clipboard_with_status(text, move |ok| {
                        let _ = tx.send((id, ok));
                    });
                }
                SideEffect::PickFileForAi => {
                    let gen_id = self.domain.ai.gen_id;
                    let tx = self.runtime.ai_tx.clone();
                    let start_dir = paths::home_dir().to_string_lossy().into_owned();
                    std::thread::spawn(move || {
                        let Ok(out) = std::process::Command::new("kdialog")
                            .args(["--getopenfilename", &start_dir])
                            .output()
                        else {
                            return;
                        };
                        if !out.status.success() {
                            return;
                        }
                        let raw = String::from_utf8_lossy(&out.stdout);
                        let trimmed = raw.trim();
                        if !trimmed.is_empty() {
                            let _ = tx.send(ai_backend::AiEvent::FilePicked {
                                gen_id,
                                path: std::path::PathBuf::from(trimmed),
                            });
                        }
                    });
                }
                SideEffect::PasteClipboardAndTranslate => {
                    self.request_clipboard(false, ClipboardRequestKind::PasteAndTranslate);
                }
                SideEffect::LaunchApp { argv, fallback_cmd } => {
                    launch_app_with_fallback(
                        if argv.is_empty() { None } else { Some(&argv) },
                        Some(&fallback_cmd),
                    );
                }
                SideEffect::SaveAppFrecency => save_app_frecency(&self.domain.apps.frecency),
                SideEffect::OpenNotification(key) => {
                    use crate::state::notifications::Target;
                    let Some(note) = self.domain.control.notification(key) else { continue };
                    let apps = &self.domain.apps.all_apps;
                    let opened = match note.target(apps, &self.domain.comp) {
                        Some(Target::Window(id)) => focus_window(id),
                        Some(Target::Launcher(i)) => {
                            launch_app_with_fallback(Some(&apps[i].exec_argv), None)
                        }
                        None => false,
                    };
                    if opened {
                        self.set_drawer_focus(false);
                    } else {
                        let lang = self.domain.theme.ui_config.language;
                        self.dispatch(AppCommand::Toast(
                            lang.pick("알림을 보낸 앱을 열 수 없습니다", "Could not open the app that sent this alert").into(),
                        ));
                    }
                }
                SideEffect::FocusMapWindow(id) => {
                    if focus_window(id) {
                        self.set_drawer_focus(false);
                    }
                }
                SideEffect::MoveWindow(id, workspace) => {
                    self.domain.comp.move_failed = comp_ipc::send_comp_ipc(
                        &format!("move-id {id} {workspace}")
                    ).as_deref() != Some("ok");
                    self.domain.drawer.dirty = true;
                }
                SideEffect::SwitchWorkspace(workspace) => comp_ipc::switch_workspace(workspace),
                SideEffect::CycleWorkspace => comp_ipc::cycle_workspace(),
                SideEffect::CycleLayout => comp_ipc::cycle_layout(),
                SideEffect::RefreshKbdAndKeybinds => {
                    self.domain.kbd.replace_keyboard(load_kbd_keymap());
                    self.refresh_shortcuts(true);
                }
                SideEffect::EnsureTermPty => {
                    let (cols, rows) = self.domain.kbd.desired_term_grid;
                    self.runtime.term_pty.ensure_started(cols, rows);
                    self.refresh_term_snapshot();
                    self.domain.drawer.dirty = true;
                }
                SideEffect::RestartTermPty => {
                    let (cols, rows) = self.domain.kbd.desired_term_grid;
                    self.runtime.term_pty.restart(cols, rows);
                    self.refresh_term_snapshot();
                    self.domain.drawer.dirty = true;
                }
                SideEffect::TermJumpToLatest => {
                    self.runtime.term_pty.jump_to_latest();
                    self.refresh_term_snapshot();
                }
                SideEffect::TermNewSession => {
                    let (cols, rows) = self.domain.kbd.desired_term_grid;
                    self.runtime.term_pty.new_session(cols, rows, None);
                    self.refresh_term_snapshot();
                    self.domain.drawer.dirty = true;
                }
                SideEffect::TermSelectSession(idx) => {
                    let (cols, rows) = self.domain.kbd.desired_term_grid;
                    self.runtime.term_pty.select_session(idx, cols, rows);
                    self.refresh_term_snapshot();
                    self.domain.drawer.dirty = true;
                }
                SideEffect::TermCloseSession(idx) => {
                    let (cols, rows) = self.domain.kbd.desired_term_grid;
                    self.runtime.term_pty.close_session(idx, cols, rows);
                    self.refresh_term_snapshot();
                    self.domain.drawer.dirty = true;
                }
                SideEffect::OpenCompConfigEditor => {
                    // Drawer has no controlling terminal. Keep its graphical
                    // editor choice while the CLI resolves the personal file.
                    let mut cmd = std::process::Command::new("sh");
                    cmd.args(["-c", r#"
                        if command -v zed >/dev/null; then
                            export VISUAL=zed
                        else
                            export VISUAL="kitty -e ${EDITOR:-nano}"
                        fi
                        exec /usr/bin/neuzot-ctl settings compositor
                    "#]);
                    let tx = self.runtime.ipc_tx.clone();
                    let lang = self.domain.theme.ui_config.language;
                    let message = lang.pick("창 설정을 열 수 없습니다", "Cannot open compositor settings");
                    if launch_detached_with_status(&mut cmd, move |ok| {
                        if !ok {
                            let _ = tx.send(crate::ipc::IpcCommand::Toast(message.into()));
                        }
                    }).is_err() {
                        self.dispatch(AppCommand::Toast(message.into()));
                    }
                }
                SideEffect::ApplyWallpaper(path) => {
                    let tx = self.runtime.ipc_tx.clone();
                    let lang = self.domain.theme.ui_config.language;
                    std::thread::spawn(move || {
                        let out = std::process::Command::new("neuzot-wallpaper").arg(&path).output();
                        let msg = match out {
                            Ok(o) if o.status.success() => lang.pick("배경화면이 적용되었습니다", "Wallpaper applied").to_string(),
                            Ok(o) => {
                                let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                                if err.is_empty() {
                                    lang.pick("배경화면 적용에 실패했습니다", "Failed to apply wallpaper").to_string()
                                } else {
                                    format!("{}: {err}", lang.pick("배경화면 적용 실패", "Wallpaper failed"))
                                }
                            }
                            Err(e) => format!("{}: {e}", lang.pick("배경화면 적용 실패", "Wallpaper failed")),
                        };
                        let _ = tx.send(crate::ipc::IpcCommand::Toast(msg));
                    });
                }
                SideEffect::PickWallpaperFolder => {
                    let tx = self.runtime.ipc_tx.clone();
                    let start_dir = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from("/")).join("Pictures/wallpapers");
                    let start = start_dir.to_string_lossy().into_owned();
                    std::thread::spawn(move || {
                        let out = std::process::Command::new("kdialog")
                            .args(["--getexistingdirectory", &start])
                            .output();
                        let Ok(out) = out else { return; };
                        if !out.status.success() { return; }
                        let dir = String::from_utf8_lossy(&out.stdout).trim().to_string();
                        if dir.is_empty() { return; }
                        let mut files: Vec<String> = std::fs::read_dir(&dir).ok().into_iter().flatten().flatten()
                            .map(|e| e.path())
                            .filter(|p| p.is_file() && reducer::is_wallpaper_path(p))
                            .map(|p| p.to_string_lossy().into_owned())
                            .collect();
                        files.sort();
                        let first = files.first().cloned();
                        let _ = tx.send(crate::ipc::IpcCommand::WallpaperFolderPicked { dir, files, first });
                    });
                }
                SideEffect::AdjustLevel(act) => {
                    let id = self.runtime.level_id.wrapping_add(1);
                    self.runtime.level_id = id;
                    if let Err(update) = self.runtime.levels.queue(id, act) {
                        self.show_volume(update);
                    }
                }
                SideEffect::TriggerOsdToast(msg) => self.show_toast(&msg),
            }
        }
    }

    pub(crate) fn show_toast(&mut self, text: &str) {
        // A pending device probe must not overwrite a newer message.
        self.runtime.level_id = self.runtime.level_id.wrapping_add(1);
        let _ = crate::osd::toast(text);
    }

    pub(crate) fn copy_with_feedback(&self, text: String, success: String) {
        let tx = self.runtime.ipc_tx.clone();
        let lang = self.domain.theme.ui_config.language;
        copy_to_clipboard_with_status(text, move |ok| {
            let message = if ok {
                success
            } else {
                lang.pick("복사하지 못했습니다", "Could not copy to clipboard").into()
            };
            let _ = tx.send(crate::ipc::IpcCommand::Toast(message));
        });
    }

    pub(crate) fn show_volume(&mut self, update: crate::services::volume::Update) {
        if update.id == self.runtime.level_id {
            crate::osd::report(update.info);
        }
    }

    pub(crate) fn hot_reload_ui_config(&mut self) -> bool {
        let ui_path = crate::config::ui_config_path();
        if let Ok(meta) = std::fs::metadata(&ui_path)
            && let Ok(mtime) = meta.modified()
            && (self.domain.theme.ui_source != ui_path || self.domain.theme.ui_config_mtime_changed(mtime))
            && let Ok(raw) = std::fs::read_to_string(&ui_path)
            && let Ok(cfg) = serde_json::from_str::<crate::config::UiConfig>(&raw)
        {
            if cfg.schema_version > crate::config::UI_CONFIG_SCHEMA { return false; }
            self.domain.theme.ui_source = ui_path;
            self.domain.theme.apply_reloaded_ui_config(cfg, mtime);
            return true;
        }
        false
    }

    fn persist_drawer_state(&self) {
        let snapshot = PersistedDrawerState {
            font_size: self.domain.drawer.font_size,
            drawer_width: self.domain.drawer.drawer_width,
            width_preset: self.domain.drawer.width_preset,
            theme_mode: self.domain.theme.theme.mode,
            accent_override: self.domain.theme.accent_override.clone(),
            side: self.domain.drawer.side,
        };
        save_persisted_drawer_state(&snapshot);
    }

}

#[test]
fn settings_editors_use_the_installed_dispatcher_and_report_failures() {
    use crate::config::UiLanguage::{En, Ko};
    use crate::ipc::IpcCommand;
    for (editor, target) in [
        (SettingsEditor::MouseButtons, "mouse"),
        (SettingsEditor::PingDial, "pingdial"),
        (SettingsEditor::Popup, "popup"),
    ] {
        let command = settings_editor_command(editor);
        assert_eq!(command.get_program(), "/usr/bin/neuzot-ctl");
        assert!(command.get_args().eq(["settings", target]));
        for lang in [Ko, En] {
            let Some(IpcCommand::Toast(message)) = settings_editor_exit(editor, lang, false) else {
                panic!("missing failure notice for {editor:?}");
            };
            assert!(message.contains(editor.label(lang)));
        }
        let success = settings_editor_exit(editor, En, true);
        if editor == SettingsEditor::Popup {
            assert!(matches!(success, Some(IpcCommand::PopupEditorClosed)));
        } else {
            assert!(success.is_none());
        }
    }
}
