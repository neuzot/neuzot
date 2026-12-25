use crate::app::{AppCommand, MemoCommand, SideEffect, SystemThemeOp};
use crate::services::ai_backend::AiEffort;
#[cfg(test)]
use crate::services::ai_backend::ChatMessage;
use crate::services::qmk_service;
use crate::state::drawer::SurfaceMode;
use crate::state::ai_state::PendingTerminalCopy;
use crate::state::apps_state::AppsViewMode;
use crate::state::files::{Action as FileAction, Preference};
use crate::state::control_state::{ControlSection, DashboardPage, ReturnTo};
use crate::state::kbd_state::SystemSubTab;
use crate::state::git_files::{Action as GitAction, GitView};
use crate::state::translate_state::{TargetLang, TranslateMode};
use crate::state::{DomainState, TabId};
use crate::theme;
use crate::ui::ClickAction;
use crate::ui::markdown::{MdBlock, terminal_command};
use std::path::{Path, PathBuf};

fn wallpaper_config_path() -> PathBuf {
    crate::paths::config_home().join("neuzot/current_wallpaper")
}

fn wallpaper_dir() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/")).join("Pictures/wallpapers")
}

fn read_current_wallpaper() -> String {
    std::fs::read_to_string(wallpaper_config_path())
        .ok()
        .map(|s| s.trim_end_matches(['\r','\n']).to_string())
        .unwrap_or_default()
}

pub(crate) fn is_wallpaper_path(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.to_ascii_lowercase())
            .as_deref(),
        Some("jpg" | "jpeg" | "png" | "webp" | "gif")
    )
}

fn list_wallpapers() -> Vec<String> {
    let dir = wallpaper_dir();
    let mut out: Vec<String> = std::fs::read_dir(&dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && is_wallpaper_path(p))
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

fn refresh_wallpaper_state(state: &mut DomainState) {
    state.kbd.wallpaper_current = read_current_wallpaper();
    state.kbd.wallpapers = list_wallpapers();
    if state.kbd.wallpaper_path_input.is_empty() {
        state.kbd.wallpaper_path_input = state.kbd.wallpaper_current.clone();
    }
}

fn resolve_wallpaper_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() { return None; }
    let expanded = if let Some(rest) = trimmed.strip_prefix("~/") {
        std::env::var_os("HOME").map(PathBuf::from).map(|h| h.join(rest))
    } else if trimmed == "~" {
        std::env::var_os("HOME").map(PathBuf::from)
    } else {
        Some(PathBuf::from(trimmed))
    }?;
    let path = if expanded.is_absolute() { expanded } else { std::env::current_dir().ok()?.join(expanded) };
    Some(path)
}

pub fn query_drawer_state(state: &DomainState) -> &'static str {
    state.drawer.ipc_state_str()
}

pub fn reduce_smart_close(state: &mut DomainState) -> (bool, Vec<SideEffect>) {
    let handled = state.drawer.surface_mode != SurfaceMode::None && state.drawer.drawer_focused;
    if handled && (state.drawer.menu_open || state.ai.panel.is_some()) {
        return (true, reduce(state, AppCommand::DismissOverlays));
    }
    if handled && state.ai.dashboard_return.is_some() {
        return (true, reduce(state, AppCommand::Click(ClickAction::CloseDashboard)));
    }
    if handled && state.control_active() {
        (true, reduce(state, AppCommand::ControlClose))
    } else if handled {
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

fn terminal_copy_view(state: &DomainState) -> bool {
    let ai = &state.ai;
    let drawer = &state.drawer;
    // The first pointer press can precede wl_keyboard::Enter. A subsequent
    // focus loss cancels the request in the leave handler even if we return.
    drawer.surface_mode == SurfaceMode::Drawer
        && drawer.active_tab == TabId::Ai
        && !drawer.compact
        && !drawer.menu_open
        && !drawer.info_modal_open
        && !state.locus.is_open
        && !state.kbd.kbd_menu_open
        && !ai.history_open
        && ai.dashboard_return.is_none()
        && ai.selector.is_none()
        && !ai.effort_menu_open
        && !ai.is_cmd_palette_visible()
        && ai.auth_prompt.is_none()
}

pub(crate) fn terminal_copy_current(state: &DomainState, id: u64) -> bool {
    state.ai.pending_terminal_copy.as_ref().is_some_and(|pending| {
        pending.id == id
            && pending.generation == state.ai.gen_id
            && pending.session == state.ai.active_session_id
            && terminal_copy_view(state)
    })
}

/// Pure state transition function: mutates `DomainState` and returns declarative `SideEffect`s.
pub fn reduce(state: &mut DomainState, cmd: AppCommand) -> Vec<SideEffect> {
    let mut effects = Vec::new();
    match cmd {
        AppCommand::Click(action) => reduce_click(state, action, &mut effects),
        AppCommand::TerminalCopyDone { id, ok } => {
            if state.ai.pending_terminal_copy.as_ref().map(|p| p.id) != Some(id) {
                return effects;
            }
            let current = terminal_copy_current(state, id);
            state.ai.pending_terminal_copy = None;
            if !current {
                return effects;
            }
            let lang = state.theme.ui_config.language;
            let message = if ok {
                state.kbd.term_search_open = false;
                open_tab(state, TabId::Term, &mut effects);
                lang.pick("명령어 복사됨 · Ctrl+V로 붙여넣기", "Command copied · Ctrl+V to paste")
            } else {
                lang.pick("명령어를 복사하지 못했습니다", "Could not copy command")
            };
            effects.push(SideEffect::TriggerOsdToast(message.into()));
        }
        AppCommand::PointerCapabilities(caps) => {
            super::pointer::reduce(state, super::pointer::Input::Capabilities(caps), &mut effects);
        },
        AppCommand::SidebarMenuAt([x, y]) => {
            let drawer = &state.drawer;
            if !drawer.in_sidebar(x) || !(0.0..drawer.height as f32).contains(&y) {
                return effects;
            }
            // The right edge stays fixed when the compact rail expands.
            let offset = if drawer.compact && drawer.side == crate::state::drawer::DrawerSide::Right {
                drawer.expanded_width().saturating_sub(drawer.width) as f32
            } else {
                0.
            };
            reduce_click(state, ClickAction::OpenSidebarMenu, &mut effects);
            if state.drawer.menu_open {
                state.drawer.menu_anchor = [x + offset, y];
            }
        }
        AppCommand::AppsToggleViewMode => {
            let mode = if state.apps.view_mode == AppsViewMode::Grid {
                AppsViewMode::List
            } else {
                AppsViewMode::Grid
            };
            set_files_view(state, mode, None, &mut effects);
        }
        AppCommand::CycleFileSource { reverse } => {
            if state.apps_active() {
                let source = if reverse { FileAction::Store } else { FileAction::Local };
                set_files_view(state, AppsViewMode::Files, Some(source), &mut effects);
            } else if state.files_active() && state.files.editing.is_none() {
                if state.files.page.local() == reverse {
                    set_files_view(state, state.apps.last_app_view, None, &mut effects);
                } else {
                    let source = if reverse { FileAction::Local } else { FileAction::Store };
                    state.files_action(source, &mut effects);
                }
            }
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
        // Direct IPC requests select the named view. The tab strip resumes the last view.
        AppCommand::OpenApps => {
            set_files_view(state, state.apps.last_app_view, None, &mut effects);
            open_tab(state, TabId::Files, &mut effects);
        }
        AppCommand::OpenTab(tab) => {
            if tab == TabId::Files {
                set_files_view(state, AppsViewMode::Files, None, &mut effects);
            }
            open_tab(state, tab, &mut effects);
        }
        AppCommand::CheatsheetToggle
            if state.drawer.surface_mode == SurfaceMode::Drawer
                && !state.drawer.compact
                && state.drawer.active_tab == TabId::System
                && state.kbd.system_tab == SystemSubTab::Keyboard =>
        {
            effects.push(SideEffect::CloseDrawer);
        }
        AppCommand::OpenSystemKeyboard | AppCommand::CheatsheetToggle => {
            use crate::state::kbd_state::SystemSubTab::Keyboard;
            if state.kbd.system_tab != Keyboard {
                reduce_click(state, ClickAction::SetSystemSubTab(Keyboard), &mut effects);
            }
            open_tab(state, TabId::System, &mut effects);
        }
        AppCommand::CycleTab { reverse } => {
            let tab = if reverse {
                state.drawer.active_tab.prev()
            } else {
                state.drawer.active_tab.next()
            };
            reduce_click(state, ClickAction::SelectTab(tab.index()), &mut effects);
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
        AppCommand::ControlToggle(_) if state.control_active() => close_control(state, &mut effects),
        AppCommand::ControlOpen(sec) | AppCommand::ControlToggle(sec) => {
            open_control(state, sec.map(ControlSection::from_index), &mut effects);
        }
        AppCommand::ControlClose => close_control(state, &mut effects),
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
            let next_w = i64::from(state.drawer.effective_width()) + i64::from(delta);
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
        AppCommand::ScrollWheel { delta } => {
            if delta != 0 && state.drawer.surface_mode == SurfaceMode::Drawer {
                match state.drawer.active_tab {
                    TabId::Ai => {
                        if state.ai.dashboard_return.is_some() {
                            if let Some(view) = &state.control.git {
                                let step = if view.preview.is_some() { 3 } else { 1 };
                                let action = view.step(delta.signum() as isize * step);
                                reduce_click(state, ClickAction::Git(action), &mut effects);
                                return effects;
                            }
                            // Page through exactly the same records as the visible arrows.
                            let current = state.control.dashboard_offset;
                            if let Some(action) = state.drawer.hitboxes.iter().map(|h| h.action).find(
                                |a| matches!(a, ClickAction::DashboardOffset(n)
                                    if *n != current && (*n > current) == (delta > 0))
                            ) {
                                reduce_click(state, action, &mut effects);
                            }
                            return effects;
                        }
                        if state.ai.history_open {
                            state.ai.move_history(delta.signum() as isize);
                        } else if delta < 0 {
                            state.ai.scroll = state.ai.scroll.saturating_add(2);
                        } else {
                            state.ai.scroll = state.ai.scroll.saturating_sub(2);
                        }
                        effects.push(SideEffect::Redraw);
                    }
                    TabId::Translate => {
                        if state.translate.glossary_open {
                            state.translate.glossary_offset = state.translate.glossary_offset
                                .saturating_add_signed(delta as isize);
                        } else if state.translate.settings_open {
                            return effects;
                        } else if state.translate.history_open {
                            let page = state.translate.history_page.saturating_add_signed(delta.signum() as isize);
                            state.translate.set_history_page(page);
                        } else if delta < 0 {
                            state.translate.scroll = state.translate.scroll.saturating_sub(2);
                        } else {
                            state.translate.scroll = state.translate.scroll.saturating_add(2);
                        }
                        effects.push(SideEffect::Redraw);
                    }
                    TabId::Files if state.apps_active() => {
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
                    TabId::Memo => {
                        if state.memo.view == crate::state::memo::MemoView::List {
                            let max = state.memo.matches().len().saturating_sub(state.memo.list_capacity.max(1));
                            state.memo.scroll_list_to(state.memo.list_offset.saturating_add_signed(delta as isize).min(max));
                            effects.push(SideEffect::Redraw);
                        }
                    }
                    TabId::Files => {
                        if state.files.editing.is_none() {
                            let page = &mut state.files.page;
                            page.scroll_to(page.scroll.saturating_add_signed(delta.signum() as isize * 3));
                            effects.push(SideEffect::Redraw);
                        }
                    }
                    TabId::Term => {}
                    TabId::System if state.control_active() => {
                        state.control.move_selection(delta.signum() as isize);
                        effects.push(SideEffect::Redraw);
                    }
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
        AppCommand::SubmitActiveInput => {
            submit_active_input(state, &mut effects);
        }
        AppCommand::DismissOverlays => {
            if state.ai.panel.take().is_some() {
                effects.push(SideEffect::Redraw);
            }
            let palette = state.drawer.active_tab == TabId::Ai && state.ai.is_cmd_palette_visible();
            if state.drawer.menu_open
                || state.drawer.info_modal_open
                || palette
                || state.ai.selector.is_some()
                || state.ai.effort_menu_open
                || state.kbd.kbd_menu_open
            {
                dismiss_sidebar_menu(state, true, &mut effects);
                state.drawer.info_modal_open = false;
                if palette {
                    state.ai.toggle_cmd_palette();
                }
                state.ai.selector = None;
                state.ai.effort_menu_open = false;
                state.kbd.kbd_menu_open = false;
                effects.push(SideEffect::Redraw);
            }
        }
        AppCommand::Workspace(view) => {
            // One compositor commit, including focus and geometry. A mirrored
            // workspace name is local UI state, never a SetActiveSpace action.
            let comp = &mut state.comp;
            if comp.moving.is_some_and(|id| {
                !view.clients.iter().any(|w| w.id == id && w.is_focused)
            }) {
                comp.moving = None;
            }
            if view.workspace != comp.active_workspace
                && let Some(space) = state.locus.space_for_workspace(view.workspace)
                && !space.name.eq_ignore_ascii_case(&state.locus.active_space)
            {
                state.locus.active_space = space.name.clone();
            }
            comp.active_workspace = view.workspace;
            comp.layout = view.layout;
            comp.windows = view.clients;
            state.drawer.dirty = true;
        }
        AppCommand::Devices(value) => {
            if state.control.observe_devices(value)
                && (state.control_active() || state.drawer.sidebar_open)
            {
                state.drawer.dirty = true;
            }
        }
        AppCommand::Appearance(value) => {
            // A new revision can also refresh local palette details without
            // changing the shared light flag or accent.
            effects.push(SideEffect::ApplyAppearance(value));
        }
        AppCommand::AdjustLevel(act) => effects.push(SideEffect::AdjustLevel(act)),
        AppCommand::Toast(msg) => effects.push(SideEffect::TriggerOsdToast(msg)),
        AppCommand::Quit => effects.push(SideEffect::Quit),
    }
    // Leaving and returning before the clipboard replies must not reopen the terminal.
    if let Some(pending) = &state.ai.pending_terminal_copy
        && (!terminal_copy_current(state, pending.id)
            || effects.iter().any(|effect| matches!(effect,
                SideEffect::CloseDrawer | SideEffect::SetDrawerFocus(false) | SideEffect::OpenLocus
            )))
    {
        state.ai.pending_terminal_copy = None;
    }
    effects
}

fn open_control(state: &mut DomainState, section: Option<ControlSection>, effects: &mut Vec<SideEffect>) {
    if let Some(section) = section {
        state.control.set_section(section);
    }
    if !state.control_active() {
        state.drawer.close_menu();
        state.drawer.info_modal_open = false;
        let previous = ReturnTo {
            tab: state.drawer.active_tab,
            sub: state.kbd.system_tab,
            compact: state.drawer.compact,
            focused: state.drawer.drawer_focused,
            closed: state.drawer.surface_mode != SurfaceMode::Drawer,
        };
        reduce_click(state, ClickAction::SetSystemSubTab(SystemSubTab::Control), effects);
        open_tab(state, TabId::System, effects);
        state.control.return_to = Some(previous);
    } else {
        open_tab(state, TabId::System, effects);
        effects.push(SideEffect::ControlClick(ClickAction::ControlRefresh));
    }
    effects.push(SideEffect::Redraw);
}

fn close_control(state: &mut DomainState, effects: &mut Vec<SideEffect>) {
    if !state.control_active() {
        return;
    }
    let Some(previous) = state.control.return_to.take() else {
        reduce_click(state, ClickAction::SetSystemSubTab(SystemSubTab::Appearance), effects);
        return;
    };
    reduce_click(state, ClickAction::SetSystemSubTab(previous.sub), effects);
    if previous.tab != TabId::System {
        reduce_click(state, ClickAction::SelectTab(previous.tab.index()), effects);
    }
    if previous.closed {
        effects.push(SideEffect::CloseDrawer);
    } else if previous.compact {
        reduce_click(state, ClickAction::ToggleCompact, effects);
    } else if !previous.focused {
        effects.push(SideEffect::SetDrawerFocus(false));
    }
}

fn set_files_view(
    state: &mut DomainState,
    mode: AppsViewMode,
    source: Option<FileAction>,
    effects: &mut Vec<SideEffect>,
) {
    let previous = state.apps.view_mode;
    if previous == mode {
        return;
    }
    if previous == AppsViewMode::Files {
        state.files.leave();
    }
    state.apps.set_view_mode(mode);
    // Drop old click/clipboard/IME targets before the incoming view is presented.
    if previous == AppsViewMode::Files || mode == AppsViewMode::Files {
        state.files.switch_input();
    }
    if state.drawer.active_tab == TabId::Files {
        state.drawer.hitboxes.clear();
        state.drawer.active_input_box = None;
        state.drawer.mouse_selecting = false;
        state.drawer.scroll_drag = None;
        state.drawer.hovered_action = None;
        state.drawer.disarm_submit();
        state.drawer.reset_cursor_blink();
        effects.push(SideEffect::ResetImeInput);
        if mode == AppsViewMode::Files && state.drawer.surface_mode == SurfaceMode::Drawer {
            let request = match source {
                Some(FileAction::Local) if !state.files.page.local() => FileAction::Local,
                Some(FileAction::Store) if state.files.page.local() => FileAction::Store,
                _ => FileAction::Refresh,
            };
            state.files_action(request, effects);
        }
    }
    effects.push(SideEffect::SaveAppConfig);
    effects.push(SideEffect::Redraw);
}

fn open_tab(state: &mut DomainState, tab: TabId, effects: &mut Vec<SideEffect>) {
    if state.drawer.surface_mode != SurfaceMode::Drawer {
        effects.push(SideEffect::OpenDrawer(Some(tab)));
        return;
    }
    if state.drawer.active_tab != tab || state.ai.dashboard_return.is_some() {
        reduce_click(state, ClickAction::SelectTab(tab.index()), effects);
        // Only an explicit request to open Translate imports the primary selection.
        if tab == TabId::Translate {
            effects.push(SideEffect::MaybeAutoloadPrimaryTranslate);
        }
    }
    if !state.drawer.drawer_focused {
        effects.push(SideEffect::SetDrawerFocus(true));
    }
}

fn submit_active_input(state: &mut DomainState, effects: &mut Vec<SideEffect>) {
    if state.drawer.active_tab == TabId::Ai && (state.ai.history_open || state.ai.dashboard_return.is_some()) {
        return;
    }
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
        TabId::Files => state.files_action(crate::state::files::Action::Open, effects),
        TabId::Term | TabId::System | TabId::Memo => {}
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
        if state.ai.archive_current_session() {
            effects.push(SideEffect::SaveAiSessions);
        }
        return;
    }

    let raw_prompt = state.ai.input.text.trim().to_string();
    if raw_prompt.is_empty() && state.ai.attachments.is_empty() {
        return;
    }
    if state.ai.panel.is_none() {
        super::requests::chat(state, effects);
    }
}

fn prepare_drawer_translate(
    state: &mut DomainState,
    override_mode: Option<TranslateMode>,
    effects: &mut Vec<SideEffect>,
) {
    state.translate.scroll = 0;
    let clean = state.translate.input.text.trim().to_string();
    if clean.is_empty() {
        if state.translate.running {
            state.translate.invalidate_request();
            effects.push(SideEffect::KillTranslateProcess);
        }
        state.translate.result.clear();
        state.translate.error.clear();
        effects.push(SideEffect::Redraw);
        return;
    }

    if state.ai.panel.is_none() {
        super::requests::translate(state, clean, override_mode, effects);
    }
}

pub(crate) fn apply_backend(state: &mut DomainState, backend: &str, effects: &mut Vec<SideEffect>) {
    if backend != "codex" {
        state.ai.sandbox = Default::default();
    }
    if backend == "agy" && (state.ai.cli_backend != backend || state.ai.agy_models.is_empty()) {
        effects.push(SideEffect::LoadAgyModels);
    }
    if backend != state.ai.cli_backend {
        state.ai.panel = None;
        state.ai.cli_backend = backend.to_owned();
        state.ai.invalidate_catalog();
        effects.push(SideEffect::LoadAiCatalog);
    }
}

fn dismiss_sidebar_menu(state: &mut DomainState, restore: bool, effects: &mut Vec<SideEffect>) {
    let compact = restore && state.drawer.menu_from_compact && !state.drawer.compact;
    state.drawer.close_menu();
    if compact {
        reduce_click(state, ClickAction::ToggleCompact, effects);
    }
}

fn reduce_click(state: &mut DomainState, action: ClickAction, effects: &mut Vec<SideEffect>) {
    // Check before the normal click path dismisses any open menus.
    if matches!(action, ClickAction::CopyToTerminal(..)) {
        if state.ai.pending_terminal_copy.is_some() || !terminal_copy_view(state) {
            return;
        }
    } else {
        // Another action (including plain Copy) supersedes the pending switch.
        state.ai.pending_terminal_copy = None;
    }
    if action == ClickAction::OpenSidebarMenu
        && (!state.drawer.sidebar_open || state.drawer.info_modal_open || state.pointer_busy())
    {
        return;
    }
    state.drawer.scroll_drag = None;
    let mut closed_overlay = false;
    let moving = state.comp.moving.take();
    state.comp.move_failed = false;
    if moving.is_some() {
        effects.push(SideEffect::Redraw);
    }
    if state.drawer.menu_open && action != ClickAction::OpenSidebarMenu {
        let restore = matches!(action, ClickAction::ToggleTheme | ClickAction::MenuLocus | ClickAction::OpenWindows);
        dismiss_sidebar_menu(state, restore, effects);
        closed_overlay = true;
    }
    if state.drawer.active_tab == TabId::Ai && state.ai.is_cmd_palette_visible()
        && !matches!(action,
            ClickAction::AiToggleCmdPalette | ClickAction::AiPalettePage(_)
                | ClickAction::AiQuickPrompt(_) | ClickAction::AiInsertSkill(_) | ClickAction::ModalCard
        )
    {
        state.ai.toggle_cmd_palette();
        closed_overlay = true;
    }
    if state.ai.selector.is_some()
        && !matches!(
            action,
            ClickAction::AiToggleSelector(_)
                | ClickAction::AiPluginsPage(_)
                | ClickAction::ModalCard
                | ClickAction::AiSelectSandbox(_)
                | ClickAction::AiSelectModel(_)
                | ClickAction::AiSelectBackend(_)
        )
    {
        state.ai.selector = None;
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
        ClickAction::Request(action) => super::requests::act(state, action, effects),
        ClickAction::SelectTab(idx) => {
            state.ai.panel = None;
            if TabId::from_index(idx) == TabId::Ai {
                state.ai.selected_item = if state.files_active() {
                    state.files.page.current().map(|r| r.name().into_owned())
                } else {
                    state
                        .control
                        .git
                        .as_ref()
                        .and_then(|g| g.rows.get(g.selected))
                        .map(|row| row.path.display().to_string())
                };
            }
            state.ai.dashboard_return = None;
            state.control.git = None;
            state.control.activity.clear();
            if state.drawer.active_tab != TabId::from_index(idx) {
                state.control.return_to = None;
                if state.files_active() {
                    state.files.leave();
                }
                if state.drawer.active_tab == TabId::Memo {
                    effects.push(SideEffect::Memo(MemoCommand::Flush));
                }
            }
            state.drawer.active_tab = TabId::from_index(idx);
            if state.files_active() {
                state.files_action(crate::state::files::Action::Refresh, effects);
            }
            if state.drawer.active_tab == TabId::Memo {
                effects.push(SideEffect::Memo(MemoCommand::Refresh));
            }
            state.ai.close_popups();
            if state.drawer.active_tab == TabId::Ai {
                state.drawer.anim_hero_scramble_epoch = std::time::Instant::now();
            }
            if state.drawer.active_tab == TabId::Term {
                effects.push(SideEffect::EnsureTermPty);
            }
            state.drawer.disarm_submit();
            state.drawer.clear_output_selection();
            // The selection belongs to the tab's input buffer, the drag to its old surface.
            state.drawer.mouse_selecting = false;
            state.drawer.reset_cursor_blink();
            effects.push(SideEffect::ResetImeInput);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::Files(action) => state.files_action(action, effects),
        ClickAction::Memo(action) => {
            if state.drawer.active_tab == TabId::Memo
                && state.memo.view == crate::state::memo::MemoView::Editor
            {
                use crate::state::memo::Action;
                if matches!(action, Action::Task(_) | Action::Link(_))
                    && (!state.memo.is_markdown() || state.memo.menu.is_some() || !state.memo.layout.current(&state.memo.editor.text))
                {
                    return;
                }
                if let Action::Link(start) = action {
                    if let Some(url) =
                        crate::state::memo::markdown::link(&state.memo.editor.text, start)
                    {
                        effects.push(SideEffect::OpenUrl(url));
                    }
                } else {
                    effects.push(SideEffect::Memo(MemoCommand::Act(action)));
                }
            }
        }
        ClickAction::MemoNew => effects.push(SideEffect::Memo(MemoCommand::New)),
        ClickAction::MemoOpen(index) => effects.push(SideEffect::Memo(MemoCommand::Open(index))),
        ClickAction::MemoList => effects.push(SideEffect::Memo(MemoCommand::List)),
        ClickAction::MemoRetry => effects.push(SideEffect::Memo(MemoCommand::Retry)),
        ClickAction::ToggleTheme | ClickAction::ToggleLightDark => {
            let next = if action == ClickAction::ToggleLightDark {
                state.theme.opposite_mode()
            } else {
                state.theme.theme.mode.toggle()
            };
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
        ClickAction::Workspace(workspace) => effects.push(SideEffect::SwitchWorkspace(workspace)),
        ClickAction::ToggleCompact => {
            if state.drawer.compact {
                effects.push(SideEffect::SetDrawerFocus(true));
            } else {
                state.control.git = None;
                state.drawer.enter_compact();
                state.comp.drag = None;
                effects.push(SideEffect::SetDrawerFocus(false));
                effects.push(SideEffect::SyncDrawerSize);
            }
            effects.push(SideEffect::Redraw);
        }
        ClickAction::ToggleSidebar => {
            state.drawer.sidebar_open = !state.drawer.sidebar_open;
            state.comp.drag = None;
            state.ai.close_popups();
            state.drawer.disarm_submit();
            effects.push(SideEffect::ResetImeInput);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::Git(GitAction::Open(repo, incoming)) => {
            if repo.is_some_and(|i| i >= state.control.status.git.len()) { return; }
            if state.ai.dashboard_return.is_none() {
                reduce_click(state, ClickAction::OpenDashboard, effects);
            }
            state.control.dashboard_page = DashboardPage::Status;
            state.control.activity.clear();
            state.control.git = Some(GitView::new(&state.control.status.git, repo, incoming));
            effects.push(SideEffect::Redraw);
        }
        ClickAction::Git(GitAction::Back) => reduce_click(state, ClickAction::CloseDashboard, effects),
        ClickAction::Git(action) => {
            let control = &mut state.control;
            if let Some(view) = &mut control.git {
                if let Some((id, text)) = view.apply(&control.status.git, action) {
                    effects.push(SideEffect::CopyGitText(id, text));
                }
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::OpenDashboard | ClickAction::OpenActivity => {
            let previous = state.ai.dashboard_return.unwrap_or((state.drawer.active_tab, state.drawer.compact, state.drawer.drawer_focused));
            let control_return = state.control.return_to.take();
            reduce_click(state, ClickAction::SelectTab(TabId::Ai.index()), effects);
            state.control.return_to = control_return;
            state.ai.dashboard_return = Some(previous);
            state.control.dashboard_bucket = None;
            state.control.dashboard_page = if action == ClickAction::OpenActivity {
                DashboardPage::Activity
            } else {
                DashboardPage::Overview
            };
            state.control.dashboard_offset = 0;
            if !state.drawer.drawer_focused || state.drawer.compact {
                effects.push(SideEffect::SetDrawerFocus(true));
            }
        }
        ClickAction::DashboardPage(page) => {
            if (state.control.git.is_some() || state.control.dashboard_page == DashboardPage::Activity)
                && let Some(report) = state.control.report.as_mut()
            {
                report.credit = Default::default();
            }
            state.control.git = None;
            state.control.activity.clear();
            state.control.dashboard_page = page;
            state.control.dashboard_bucket = None;
            state.control.dashboard_offset = 0;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::Quota(command) => {
            if state.ai.dashboard_return.is_some()
                && state.control.dashboard_page == DashboardPage::Limits
                && state.control.git.is_none()
            {
                effects.push(SideEffect::Quota(command));
            }
        }
        ClickAction::DashboardPeriod(week) => {
            state.control.dashboard_week = week;
            state.control.dashboard_bucket = None;
            state.control.dashboard_offset = 0;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::DashboardBucket(index) => {
            let c = &mut state.control;
            if matches!(c.dashboard_page, DashboardPage::Overview | DashboardPage::Usage)
                && c.report.as_ref().is_some_and(|r| r.query.week == c.dashboard_week
                    && index < r.analytics.series.len())
            {
                c.dashboard_bucket = (c.dashboard_bucket != Some(index)).then_some(index);
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::DashboardOffset(index) => {
            state.control.dashboard_offset = index;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::ActivityTask(id) => {
            let view = &mut state.control.activity;
            if state.ai.dashboard_return.is_some() && state.control.dashboard_page == DashboardPage::Activity
                && view.detail.is_none() && let Some(task) = view.find(id).cloned()
            {
                view.detail = Some(task);
                state.control.dashboard_offset = 0;
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::CloseDashboard => {
            if let Some(view) = &mut state.control.git {
                if !view.back() {
                    state.control.git = None;
                }
                effects.push(SideEffect::ResetImeInput);
                effects.push(SideEffect::Redraw);
                return;
            }
            if let Some(task) = state.control.activity.detail.take() {
                state.control.dashboard_offset = state.control.activity.tasks().iter()
                    .position(|t| t.id == task.id).unwrap_or(0);
                effects.push(SideEffect::Redraw);
                return;
            }
            if let Some((tab, compact, focused)) = state.ai.dashboard_return.take() {
                let control_return = state.control.return_to.take();
                reduce_click(state, ClickAction::SelectTab(tab.index()), effects);
                state.control.return_to = control_return;
                if compact && !state.drawer.compact {
                    reduce_click(state, ClickAction::ToggleCompact, effects);
                } else if !focused {
                    effects.push(SideEffect::SetDrawerFocus(false));
                }
            }
        }
        ClickAction::SidebarNotification(key) | ClickAction::ControlNotification(key) => {
            if state.control.notification(key).is_some() {
                if matches!(action, ClickAction::ControlNotification(_)) {
                    state.control.selected = key.index;
                    effects.push(SideEffect::Redraw);
                }
                effects.push(SideEffect::OpenNotification(key));
            }
        }
        ClickAction::SidebarPage(page) => {
            state.control.sidebar_page = page;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::Calendar(nav) => {
            state.control.calendar.navigate(nav);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SidebarAlerts => open_control(state, Some(ControlSection::Notifications), effects),
        ClickAction::MenuLocus => {
            state.locus.is_open = true;
            effects.push(SideEffect::OpenLocus);
        }
        ClickAction::MapFocus(id) => {
            effects.push(SideEffect::FocusMapWindow(id));
        }
        ClickAction::BeginMove(id) => {
            if moving.is_none() && state.comp.windows.iter().any(|w| w.id == id && w.is_focused) {
                state.comp.moving = Some(id);
            }
            effects.push(SideEffect::Redraw);
        }
        ClickAction::MoveHere(id, workspace) => {
            if moving == Some(id) && workspace != state.comp.active_workspace && (1..=9).contains(&workspace) {
                effects.push(SideEffect::MoveWindow(id, workspace));
            }
        }
        ClickAction::CycleWorkspace => {
            let next_workspace = (state.comp.active_workspace % 9) + 1;
            effects.push(SideEffect::SwitchWorkspace(next_workspace));
        }
        ClickAction::CycleLayout => effects.push(SideEffect::CycleLayout),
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
        ClickAction::AppsClearSearch | ClickAction::ClearKbdSearch => {
            let input = if action == ClickAction::AppsClearSearch {
                if !state.apps_active() || !state.files.show_search {
                    return;
                }
                state.apps.reset_selection();
                state.drawer.anim_app_sel_vis = 0.0;
                &mut state.apps.input
            } else {
                state.kbd.term_scroll = 0.0;
                &mut state.kbd.input
            };
            if !input.text.is_empty() {
                input.push_undo();
                input.text.clear();
                input.cursor = 0;
                input.sel_anchor = None;
            }
            state.drawer.reset_cursor_blink();
            effects.push(SideEffect::ResetImeInput);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::ShowApps => set_files_view(state, state.apps.last_app_view, None, effects),
        ClickAction::AppsSetViewMode(mode) => set_files_view(state, mode, None, effects),
        ClickAction::SettingsFiles(pref) => {
            state.files.toggle_preference(pref);
            if pref == Preference::Search {
                state.apps.reset_selection();
            }
            effects.push(SideEffect::SaveAppConfig);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiToggleSelector(selector) => {
            state.ai.selector_row = None;
            state.ai.selector = (state.ai.selector != Some(selector)).then_some(selector);
            if state.ai.selector == Some(crate::state::ai_state::AiSelector::Plugins) {
                state.ai.plugins_page = 0;
                effects.push(SideEffect::LoadAiCatalog);
            }
            if state.ai.cli_backend == "agy" && state.ai.agy_models.is_empty()
                && state.ai.selector == Some(crate::state::ai_state::AiSelector::Model)
            {
                effects.push(SideEffect::LoadAgyModels);
            }
            state.ai.effort_menu_open = false;
            state.ai.cmd_palette_open = false;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiPluginsPage(delta) => {
            let pages = state.ai.catalog.plugins.len().div_ceil(crate::state::ai_state::AiState::AI_PAGE_SIZE);
            state.ai.plugins_page = state.ai.plugins_page.saturating_add_signed(delta).min(pages.saturating_sub(1));
            state.ai.selector_row = None;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiSelectSandbox(mode) => {
            if state.ai.cli_backend == "codex" {
                state.ai.sandbox = mode;
            }
            state.ai.selector = None;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiSelectModel(idx) => {
            if state.ai.cli_backend == "codex" && idx <= state.ai.codex_models.len() {
                let model = idx
                    .checked_sub(1)
                    .and_then(|i| state.ai.codex_models.get(i));
                state.ai.profile.set_model("codex", model);
                effects.push(SideEffect::SaveChatConfig);
            } else if state.ai.cli_backend == "agy" {
                state.ai.select_agy_model(idx);
                effects.push(SideEffect::SaveChatConfig);
            }
            state.ai.selector = None;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiToggleEffortMenu => {
            state.ai.effort_menu_open = !state.ai.effort_menu_open;
            state.ai.selector = None;
            state.ai.cmd_palette_open = false;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiSelectEffort(idx) => {
            let ai = &mut state.ai;
            if idx == AiEffort::ALL.len()
                || ai
                    .effort_choices(&ai.cli_backend, &ai.profile)
                    .iter()
                    .any(|(i, _)| *i == idx)
            {
                let effort = AiEffort::ALL.get(idx).copied();
                ai.profile.set_effort(&ai.cli_backend, effort);
                if ai.cli_backend == "agy"
                    && let Some(model) = ai
                        .agy_models
                        .iter()
                        .find(|m| m.contains(&ai.profile.agy_id))
                {
                    ai.profile.set_model("agy", Some(model));
                }
                effects.push(SideEffect::SaveChatConfig);
            }
            state.ai.effort_menu_open = false;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiSelectBackend(idx) => {
            if let Some((backend, _)) = crate::services::ai_backend::AI_BACKENDS.get(idx) {
                apply_backend(state, backend, effects);
                effects.push(SideEffect::SaveChatConfig);
            }
            state.ai.selector = None;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiToggleCmdPalette => {
            state.ai.toggle_cmd_palette();
            if state.ai.cmd_palette_open {
                effects.push(SideEffect::LoadAiCatalog);
            }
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
            state.ai.interrupt_before_reset();
            effects.push(SideEffect::KillAiProcess);
            if state.ai.archive_current_session() {
                effects.push(SideEffect::SaveAiSessions);
            }
            state.ai.new_conversation();
            effects.push(SideEffect::ResetImeInput);
            state.drawer.clear_output_selection();
            state.drawer.anim_hero_scramble_epoch = std::time::Instant::now();
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiToggleHistory => {
            state.ai.close_popups();
            state.ai.toggle_history();
            effects.push(SideEffect::ResetImeInput);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiLoadSession(idx) => {
            if state.ai.sessions.get(idx).is_some_and(|session| {
                state.ai.active_session_id.as_ref() == Some(&session.id)
            }) {
                state.ai.history_open = false;
            } else if state.ai.load_session(idx) {
                effects.push(SideEffect::KillAiProcess);
                effects.push(SideEffect::ResetImeInput);
                state.drawer.clear_output_selection();
                effects.push(SideEffect::SaveAiSessions);
            }
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiDeleteSession(idx) => {
            let active = state
                .ai
                .sessions
                .get(idx)
                .is_some_and(|s| state.ai.active_session_id.as_ref() == Some(&s.id));
            if state.ai.delete_session(idx) {
                if active {
                    effects.push(SideEffect::KillAiProcess);
                    state.drawer.clear_output_selection();
                }
                effects.push(SideEffect::SaveAiSessions);
            }
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiSendOrStop => {
            state.ai.scroll = 0;
            submit_active_input(state, effects);
        }
        ClickAction::AiPalettePage(delta) => {
            state.ai.page_palette(delta);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiInsertSkill(idx) => {
            state.ai.insert_skill(idx, state.theme.ui_config.language);
            effects.push(SideEffect::ResetImeInput);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::AiQuickPrompt(idx) => {
            state.ai.apply_quick_prompt(idx);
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
            effects.push(SideEffect::OpenAiAuthTerminal(
                state.ai.cli_backend.clone(),
            ));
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
        ClickAction::CopyToTerminal(msg_idx, block_idx) => {
            let ai = &mut state.ai;
            ai.sync_md_cache();
            if ai.messages.get(msg_idx).is_some_and(|msg| !msg.is_user)
                && let Some(Some(blocks)) = ai.md_cache.get(msg_idx)
                && let Some(MdBlock::CodeBlock { lang, code, closed: true }) = blocks.get(block_idx)
                && let Some(command) = terminal_command(lang, code)
                && let Some(id) = ai.terminal_copy_serial.checked_add(1)
            {
                ai.terminal_copy_serial = id;
                ai.pending_terminal_copy = Some(PendingTerminalCopy {
                    id,
                    generation: ai.gen_id,
                    session: ai.active_session_id.clone(),
                });
                effects.push(SideEffect::CopyForTerminal { id, text: command.to_owned() });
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
            effects.push(SideEffect::SaveTranslationConfig);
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
        ClickAction::TranslateToggleHistory => {
            state.translate.history_open = !state.translate.history_open;
            state.translate.settings_open = false;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::TranslateToggleSettings => {
            state.translate.settings_open = !state.translate.settings_open;
            state.translate.history_open = false;
            effects.push(SideEffect::Redraw);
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
        ClickAction::PopupToggleLargeChrome => {
            state.translate.popup_cfg.large_chrome = !state.translate.popup_cfg.large_chrome;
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
            state.translate.invalidate_request();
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
            if state.translate.running || !state.translate.error.is_empty() {
                return;
            }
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
                state.translate.invalidate_request();
                effects.push(SideEffect::Redraw);
                effects.push(SideEffect::KillTranslateProcess);
            } else {
                submit_active_input(state, effects);
            }
        }
        ClickAction::TranslateHistoryPick(idx) => {
            if let Some((hsrc, hres, hlang)) = state.translate.history.get(idx).cloned() {
                if state.translate.running {
                    effects.push(SideEffect::KillTranslateProcess);
                }
                state.translate.invalidate_request();
                state.translate.history_open = false;
                state.translate.manual_scroll = false;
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
            if state.translate.running || !state.translate.error.is_empty() {
                return;
            }
            let trimmed = state.translate.result.trim();
            if !trimmed.is_empty() {
                effects.push(SideEffect::CopyToClipboard(trimmed.to_string()));
                state.drawer.set_copied_feedback(None);
            }
        }
        ClickAction::SetLanguage(language) => {
            if state.theme.ui_config.language != language {
                state.theme.ui_config.language = language;
                effects.push(SideEffect::SaveUiConfig);
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::KeyHub(action) => {
            use crate::state::keyhub::Action;
            if let Action::Section(section) = action {
                if state.hub.available(action) {
                    state.hub.section = section;
                    state.hub.stores.details = crate::state::keyhub::Details::None;
                    if matches!(section, crate::state::keyhub::Section::Personal | crate::state::keyhub::Section::Applications)
                        && let Some(id) = state.hub.start(Action::Refresh) {
                        effects.push(SideEffect::KeyHub(Action::Refresh, id));
                    }
                    state.hub.notice = None;
                    state.kbd.term_scroll = 0.;
                    effects.push(SideEffect::Redraw);
                }
            } else if let Some(id) = state.hub.start(action) {
                if action.opens_window() {
                    effects.push(SideEffect::SetDrawerFocus(false));
                }
                effects.push(SideEffect::KeyHub(action, id));
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::SetSystemSubTab(sub) => {
            if sub != state.kbd.system_tab {
                state.control.return_to = (sub == SystemSubTab::Control).then_some(ReturnTo {
                    tab: state.drawer.active_tab,
                    sub: state.kbd.system_tab,
                    compact: state.drawer.compact,
                    focused: state.drawer.drawer_focused,
                    closed: false,
                });
            }
            state.kbd.system_tab = sub;
            if sub == SystemSubTab::Keyboard && state.kbd.inspector.reload(&state.kbd.keymap, false) {
                state.kbd.inspect_key(state.theme.ui_config.language);
            }
            state.kbd.wallpaper_focused = false;
            if sub == SystemSubTab::Graphic {
                refresh_wallpaper_state(state);
            }
            if sub == SystemSubTab::Pointer {
                super::pointer::reduce(
                    state, super::pointer::Input::Refresh, effects,
                );
            }
            state.kbd.term_scroll = 0.0;
            state.kbd.color_edit_field = None;
            state.kbd.color_edit_buf.clear();
            state.drawer.settings_word_focused = false;
            state.drawer.settings_word_editing = None;
            effects.push(SideEffect::ResetImeInput);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SettingsPointer(action) => {
            if state.kbd.system_tab == SystemSubTab::Pointer {
                super::pointer::reduce(state, super::pointer::Input::Control(action), effects);
            }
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
                    L::Scroller => L::Floating,
                    L::Floating => L::CenterTile,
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
        ClickAction::TermJumpToLatest => {
            if state.drawer.surface_mode == SurfaceMode::Drawer
                && state.drawer.active_tab == TabId::Term
                && state.kbd.term_snapshot.scrollback > 0
            {
                state.kbd.clear_term_selection();
                effects.push(SideEffect::TermJumpToLatest);
                effects.push(SideEffect::Redraw);
            }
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
            if idx < state.kbd.keymap.layers.len() {
                state.kbd.layer = idx;
                state.kbd.inspect_key(state.theme.ui_config.language);
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::InspectKbdKey(idx) => {
            let kbd = &mut state.kbd;
            kbd.inspector.selected = (kbd.inspector.selected != Some(idx)).then_some(idx);
            kbd.inspect_key(state.theme.ui_config.language);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::StepKbdRoute(next) => {
            let inspector = &mut state.kbd.inspector;
            let count = inspector.routes.len();
            if count > 1 {
                inspector.page = (inspector.page + if next { 1 } else { count - 1 }) % count;
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::CopyKbdSource(row) => {
            if let Some(path) = state.kbd.inspector.source(row, &state.kbd.keymap) {
                effects.push(SideEffect::CopyToClipboard(path.to_string_lossy().into_owned()));
            }
        }
        ClickAction::ToggleKbdMenu => {
            state.kbd.kbd_menu_open = !state.kbd.kbd_menu_open;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SelectKeyboard(idx) => {
            state.kbd.kbd_menu_open = false;
            if let Some(keyboard) = state.kbd.keymap.keyboards.get(idx) {
                let id = keyboard.id.clone();
                state.kbd.replace_keyboard(qmk_service::load_keyboard_keymap(&id));
                qmk_service::save_active_keyboard(&id);
                effects.push(SideEffect::Redraw);
            }
        }
        ClickAction::RefreshKbdKeymap => {
            effects.push(SideEffect::RefreshKbdAndKeybinds);
            effects.push(SideEffect::Redraw);
        }
        act @ (ClickAction::OpenWindows
        | ClickAction::LocusFocusWindow(_)
        | ClickAction::LocusActivateRow(_)
        | ClickAction::LocusClose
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
        ClickAction::ControlBrightnessUp => {
            if state.control.devices.brightness.is_some() {
                effects.push(SideEffect::AdjustLevel(crate::osd::LevelAction::BrightnessUp));
            }
        }
        ClickAction::ControlBrightnessDown => {
            if state.control.devices.brightness.is_some() {
                effects.push(SideEffect::AdjustLevel(crate::osd::LevelAction::BrightnessDown));
            }
        }
        act @ (ClickAction::ControlRefresh
        | ClickAction::ControlToggleDnd
        | ClickAction::ControlClearNotifications
        | ClickAction::ControlSelectSection(_)
        | ClickAction::ControlActivateItem(_)
        | ClickAction::ControlAudioVol(_, _)
        | ClickAction::ControlAudioMute(_)
        | ClickAction::ControlToggleWifi
        | ClickAction::ControlToggleBtPower) => {
            effects.push(SideEffect::ControlClick(act));
        }
        ClickAction::OpenSidebarMenu => {
            let drawer = &mut state.drawer;
            if !drawer.menu_open {
                drawer.menu_from_compact = drawer.compact;
            }
            drawer.menu_anchor = [8., 36.];
            drawer.menu_open = true;
            drawer.hitboxes.clear();
            drawer.hovered_action = None;
            if !drawer.drawer_focused || drawer.compact {
                effects.push(SideEffect::SetDrawerFocus(true));
            }
            effects.push(SideEffect::Redraw);
        }
        ClickAction::MenuInspect => {
            state.drawer.inspect_once = true;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::MenuInfo => {
            state.drawer.info_modal_open = !state.drawer.info_modal_open;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::CloseInfoModal => {
            state.drawer.info_modal_open = false;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::ModalCard | ClickAction::ScrollBar(_) => {}
        ClickAction::SettingsToggleColorScheme => {
            let mode = state.theme.theme.mode;
            effects.push(SideEffect::DisableCustomColors);
            effects.push(SideEffect::SystemTheme(SystemThemeOp::ToggleColorScheme));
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
            state.drawer.settings_word_focused = false;
            state.drawer.settings_word_editing = None;
            effects.push(SideEffect::SetDrawerFocus(false));
            effects.push(SideEffect::OpenCompConfigEditor);
        }
        ClickAction::SettingsWordFocusInput => {
            state.kbd.color_edit_field = None;
            state.kbd.color_edit_buf.clear();
            state.kbd.wallpaper_focused = false;
            state.drawer.settings_word_focused = true;
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SettingsWallpaperFocusInput => {
            state.kbd.color_edit_field = None;
            state.kbd.color_edit_buf.clear();
            state.drawer.settings_word_focused = false;
            state.drawer.settings_word_editing = None;
            state.kbd.wallpaper_focused = true;
            if state.kbd.wallpaper_path_input.is_empty() {
                state.kbd.wallpaper_path_input = read_current_wallpaper();
            }
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SettingsWallpaperApply => {
            let raw = state.kbd.wallpaper_path_input.trim().to_string();
            let Some(path) = resolve_wallpaper_path(&raw) else {
                effects.push(SideEffect::TriggerOsdToast(
                    state.theme.ui_config.language.pick("배경화면 경로를 입력하세요", "Enter a wallpaper path").into(),
                ));
                return;
            };
            if !path.is_file() {
                effects.push(SideEffect::TriggerOsdToast(
                    state.theme.ui_config.language.pick("배경화면 파일을 찾을 수 없습니다", "Wallpaper file not found").into(),
                ));
                return;
            }
            state.kbd.wallpaper_focused = false;
            let path = path.to_string_lossy().into_owned();
            state.kbd.wallpaper_path_input = path.clone();
            state.kbd.wallpaper_current = path.clone();
            effects.push(SideEffect::ApplyWallpaper(path));
        }
        ClickAction::SettingsWallpaperPickFolder => {
            effects.push(SideEffect::PickWallpaperFolder);
        }
        ClickAction::SettingsWallpaperRefresh => {
            refresh_wallpaper_state(state);
            effects.push(SideEffect::Redraw);
        }
        ClickAction::SettingsWallpaperPick(idx) => {
            if let Some(path) = state.kbd.wallpapers.get(idx).cloned() {
                state.kbd.wallpaper_focused = false;
                state.kbd.wallpaper_path_input = path.clone();
                state.kbd.wallpaper_current = path.clone();
                effects.push(SideEffect::ApplyWallpaper(path));
            }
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
        ClickAction::MenuQuit => effects.push(SideEffect::Quit),
        act @ (ClickAction::ControlMediaPrev | ClickAction::ControlMediaPlayPause
        | ClickAction::ControlMediaNext) => effects.push(SideEffect::ControlClick(act)),
    }

    if closed_overlay && !effects.contains(&SideEffect::Redraw) {
        effects.push(SideEffect::Redraw);
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::comp_ipc::CompState;

    #[test]
    fn gif_is_a_selectable_wallpaper_extension() {
        assert!(is_wallpaper_path(&PathBuf::from("/tmp/live.gif")));
        assert!(is_wallpaper_path(&PathBuf::from("/tmp/live.GIF")));
        assert!(!is_wallpaper_path(&PathBuf::from("/tmp/notes.txt")));
    }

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

    #[test]
    fn pointer_policy_requests_no_write_when_unavailable_and_not_while_refreshing() {
        let mut state = mock_domain();
        state.kbd.system_tab = SystemSubTab::Pointer;
        let click = AppCommand::Click(ClickAction::SettingsPointer(crate::state::pointer::Action::Tap));
        assert!(reduce(&mut state, click.clone()).is_empty());
        assert_eq!(
            reduce(&mut state, AppCommand::Click(ClickAction::SettingsPointer(crate::state::pointer::Action::Refresh))),
            vec![SideEffect::RefreshPointerCapabilities, SideEffect::Redraw],
        );
        assert!(reduce(&mut state, click.clone()).is_empty());
        let caps = neuzot_proto::PointerCapabilities {
            native: true,
            touchpad_tap: true,
            ..neuzot_proto::PointerCapabilities::default()
        };
        reduce(&mut state, AppCommand::PointerCapabilities(caps));
        let old = state.theme.comp_settings.pointer;
        let effects = reduce(&mut state, click);
        assert_eq!(state.theme.comp_settings.pointer, old);
        let [SideEffect::SavePointerPreferences(proposed)] = effects.as_slice() else {
            panic!("expected exactly one pointer write: {effects:?}");
        };
        assert_eq!(proposed.touchpad_tap, Some(true));
    }

    #[test]
    fn sidebar_context_menu_ignores_other_areas_and_preserves_the_draft() {
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;
        st.ai.input.text = "초안".into();
        let open = AppCommand::SidebarMenuAt([14., 120.]);
        assert!(reduce(&mut st, open.clone()).is_empty());
        st.drawer.sidebar_open = true;
        let edge = st.drawer.sidebar_width() as f32;
        assert!(reduce(&mut st, AppCommand::SidebarMenuAt([edge, 10.])).is_empty());
        st.drawer.info_modal_open = true;
        assert!(reduce(&mut st, open.clone()).is_empty());
        st.drawer.info_modal_open = false;
        st.comp.drag = Some((42, 14., 120.));
        assert!(reduce(&mut st, open.clone()).is_empty());
        st.comp.drag = None;
        st.ai.selector = Some(crate::state::ai_state::AiSelector::Model);
        reduce(&mut st, open);
        assert!(st.drawer.menu_open && st.ai.selector.is_none());
        reduce(&mut st, AppCommand::SidebarMenuAt([21., 300.]));
        assert_eq!(st.drawer.menu_anchor, [21., 300.]);
        reduce(&mut st, AppCommand::Click(ClickAction::ToggleTheme));
        assert!(!st.drawer.menu_open && st.drawer.sidebar_open);
        assert_eq!(st.ai.input.text, "초안");
    }

    #[test]
    fn dismissing_the_rail_menu_restores_compact_on_both_sides() {
        use crate::state::drawer::DrawerSide;
        for side in [DrawerSide::Left, DrawerSide::Right] {
            let mut st = mock_domain();
            st.drawer.side = side;
            st.drawer.surface_mode = SurfaceMode::Drawer;
            st.drawer.enter_compact();
            st.drawer.width = st.drawer.dock_width();
            let rail = st.drawer.width;
            let effects = reduce(&mut st, AppCommand::SidebarMenuAt([20., 200.]));
            assert!(effects.contains(&SideEffect::SetDrawerFocus(true)));
            let offset = if side == DrawerSide::Right { st.drawer.expanded_width() - rail } else { 0 };
            assert_eq!(st.drawer.menu_anchor, [20. + offset as f32, 200.]);
            st.drawer.compact = false;
            st.drawer.drawer_focused = true;
            st.drawer.width = st.drawer.dock_width();
            let (handled, effects) = reduce_smart_close(&mut st);
            assert!(handled && st.drawer.compact && !st.drawer.menu_open);
            assert_eq!(st.drawer.dock_width(), rail);
            assert!(effects.contains(&SideEffect::SyncDrawerSize));
            assert!(!effects.contains(&SideEffect::CloseDrawer));
        }
    }

    #[test]
    fn sidebar_preserves_draft_and_routes_launch() {
        let mut st = mock_domain();
        st.drawer.active_tab = TabId::Ai;
        st.ai.input.text = "draft".into();
        reduce(&mut st, AppCommand::Click(ClickAction::ToggleSidebar));
        assert!(st.drawer.sidebar_open && st.active_input().is_some());
        reduce(&mut st, AppCommand::Click(ClickAction::ToggleSidebar));
        assert_eq!(st.active_input().unwrap().text, "draft");
        reduce(&mut st, AppCommand::Click(ClickAction::ToggleSidebar));
        let fx = reduce(&mut st, AppCommand::Click(ClickAction::MenuLocus));
        assert!(fx.iter().any(|e|matches!(e,SideEffect::OpenLocus)));
    }

    #[test]
    fn compact_keeps_draft_scroll_and_preset() {
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;
        st.drawer.width_preset = 2;
        st.ai.input.text = "초안".into();
        st.ai.scroll = 17;
        let fx = reduce(&mut st, AppCommand::Click(ClickAction::ToggleCompact));
        assert!(fx.iter().any(|e| matches!(e, SideEffect::SetDrawerFocus(false))));
        assert_eq!(st.drawer.dock_width(), 360);
        assert_eq!(st.drawer.effective_width(), 1400);
        let fx = reduce(&mut st, AppCommand::OpenTab(TabId::Ai));
        assert!(fx.iter().any(|e| matches!(e, SideEffect::SetDrawerFocus(true))));
        assert_eq!((&*st.ai.input.text, st.ai.scroll), ("초안", 17));
    }

    fn terminal_copy_fixture() -> DomainState {
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;
        st.drawer.active_tab = TabId::Ai;
        st.ai.input.insert_text("draft");
        st.ai.messages.push(ChatMessage {
            meta: None,
            is_user: false,
            model: None,
            content: "```sh\npwd\n```".into(),
        });
        st.kbd.term_search_open = true;
        st.kbd.term_search_query = "log".into();
        st
    }

    fn start_terminal_copy(st: &mut DomainState) -> u64 {
        let click = AppCommand::Click(ClickAction::CopyToTerminal(0, 0));
        let effects = reduce(st, click.clone());
        let [SideEffect::CopyForTerminal { id, text }] = effects.as_slice() else {
            panic!("expected only a clipboard request, got {effects:?}");
        };
        assert_eq!(text, "pwd");
        assert!(reduce(st, click).is_empty());
        assert_eq!(st.drawer.active_tab, TabId::Ai);
        *id
    }

    #[test]
    fn terminal_copy_only_switches_after_success_and_keeps_the_draft_and_search() {
        let mut st = terminal_copy_fixture();
        let id = start_terminal_copy(&mut st);
        st.theme.ui_config.language = crate::config::UiLanguage::Ko;
        assert_eq!(
            reduce(&mut st, AppCommand::TerminalCopyDone { id, ok: false }),
            vec![SideEffect::TriggerOsdToast("명령어를 복사하지 못했습니다".into())]
        );
        assert!(st.kbd.term_search_open);
        let retry = start_terminal_copy(&mut st);
        assert!(retry > id);
        assert!(reduce(&mut st, AppCommand::TerminalCopyDone { id, ok: true }).is_empty());
        st.theme.ui_config.language = crate::config::UiLanguage::En;
        let done = AppCommand::TerminalCopyDone { id: retry, ok: true };
        let effects = reduce(&mut st, done.clone());
        assert!(effects.contains(&SideEffect::EnsureTermPty));
        assert!(effects.contains(&SideEffect::TriggerOsdToast("Command copied · Ctrl+V to paste".into())));
        assert_eq!(st.drawer.active_tab, TabId::Term);
        assert_eq!(st.ai.input.text, "draft");
        assert!(!st.kbd.term_search_open);
        assert_eq!(st.kbd.term_search_query, "log");
        assert!(reduce(&mut st, done).is_empty());
    }

    #[test]
    fn terminal_copy_rejects_invalid_targets_and_stale_replies() {
        let mut st = terminal_copy_fixture();
        st.ai.messages[0].is_user = true;
        assert!(reduce(&mut st, AppCommand::Click(ClickAction::CopyToTerminal(0, 0))).is_empty());
        for change in 0..5 {
            let mut st = terminal_copy_fixture();
            let id = start_terminal_copy(&mut st);
            match change {
                0 => st.ai.gen_id += 1,
                1 => st.ai.active_session_id = Some("other".into()),
                2 => {
                    reduce(&mut st, AppCommand::DrawerSetFocus(false));
                    reduce(&mut st, AppCommand::DrawerSetFocus(true));
                }
                3 => {
                    let plain = AppCommand::Click(ClickAction::CopyCodeBlock(0, 0));
                    assert_eq!(reduce(&mut st, plain), vec![SideEffect::CopyToClipboard("pwd".into())]);
                }
                _ => {
                    reduce(&mut st, AppCommand::OpenTab(TabId::Files));
                    reduce(&mut st, AppCommand::OpenTab(TabId::Ai));
                }
            }
            assert!(reduce(&mut st, AppCommand::TerminalCopyDone { id, ok: true }).is_empty());
            assert!(st.ai.pending_terminal_copy.is_none());
            assert_eq!(st.drawer.active_tab, TabId::Ai);
        }
    }

    #[test]
    fn terminal_copy_can_start_before_the_keyboard_focus_grant() {
        let mut st = terminal_copy_fixture();
        st.drawer.drawer_focused = false;
        let id = start_terminal_copy(&mut st);
        st.drawer.drawer_focused = true;
        reduce(&mut st, AppCommand::TerminalCopyDone { id, ok: true });
        assert_eq!(st.drawer.active_tab, TabId::Term);
    }

    #[test]
    fn terminal_jump_requires_scrollback_and_preserves_search() {
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;
        st.drawer.active_tab = TabId::Ai;
        st.kbd.term_snapshot.scrollback = 12;
        st.kbd.term_search_open = true;
        st.kbd.term_search_query = "error".into();
        st.kbd.select_term_word(((1, 0), (1, 4)));
        let jump = AppCommand::Click(ClickAction::TermJumpToLatest);
        assert!(reduce(&mut st, jump.clone()).is_empty());
        st.drawer.active_tab = TabId::Term;
        st.kbd.term_snapshot.scrollback = 0;
        assert!(reduce(&mut st, jump.clone()).is_empty());
        assert!(st.kbd.term_sel.is_some());
        st.kbd.term_snapshot.scrollback = 12;
        assert_eq!(
            reduce(&mut st, jump),
            vec![SideEffect::TermJumpToLatest, SideEffect::Redraw]
        );
        assert!(st.kbd.term_sel.is_none());
        assert!(st.kbd.term_search_open);
        assert_eq!(st.kbd.term_search_query, "error");
    }

    #[test]
    fn terminal_word_and_drag_replace_each_other() {
        let mut kbd = mock_domain().kbd;
        kbd.term_snapshot = crate::services::term_pty::TermSnapshot::from_test_output("\r\nabcdef");
        kbd.drag_term_selection((2, 0), (3, 5));
        assert!(!kbd.term_selecting);
        assert!(kbd.normalized_term_sel().is_none());
        let cell = (1, 2);
        assert!(!kbd.begin_term_press(cell, 10));
        assert!(kbd.begin_term_press(cell, 120));
        kbd.select_term_word((cell, cell));
        assert_eq!(kbd.normalized_term_sel(), Some((cell, cell)));
        assert!(!kbd.begin_term_press(cell, 220));
        assert_eq!(kbd.normalized_term_sel(), None);
        kbd.drag_term_selection(cell, (1, 0));
        assert_eq!(kbd.normalized_term_sel(), Some(((1, 0), cell)));
        assert!(!kbd.begin_term_press(cell, 310));
        assert!(kbd.begin_term_press(cell, 410));
        kbd.select_term_word((cell, (1, 5)));
        assert_eq!(kbd.normalized_term_sel(), Some((cell, (1, 5))));
        assert!(!kbd.term_selecting);
        assert!(kbd.term_mouse_pending.is_none());
    }

    pub(in crate::app) fn mock_domain() -> DomainState {
        DomainState {
            memo: Default::default(),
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
            locus: crate::state::locus_state::LocusState::new(),
            control: crate::state::control_state::ControlState::new(),
            hub: Default::default(),
            kbd: KbdState::new(
                KbdKeymapData {
                    layers: vec![KbdLayer {
                        index: 0,
                        name: "Base".into(),
                        keys: vec![qmk_service::KbdKey::qmk("KC_A"); 4],
                        rows: Vec::new(),
                    }],
                    ..KbdKeymapData::default()
                },
            ),
        }
    }

    #[test]
    fn keyboard_inspection_never_runs_a_binding_and_switches_layers_safely() {
        let mut st = mock_domain();
        st.drawer.active_tab = TabId::System;
        st.kbd.system_tab = SystemSubTab::Keyboard;
        st.kbd.keymap.layers = qmk_service::parse_qmk_keymap("[0] = LAYOUT(KC_A, KC_B), [1] = LAYOUT(KC_T)");
        st.kbd.keymap.keymap_path = "/fixture/keys.c".into();
        let click = |st: &mut DomainState, action| reduce(st, AppCommand::Click(action));
        assert_eq!(click(&mut st, ClickAction::InspectKbdKey(0)), vec![SideEffect::Redraw]);
        assert_eq!(st.kbd.inspector.selected, Some(0));
        st.kbd.inspector.routes.push(Default::default());
        assert_eq!(click(&mut st, ClickAction::StepKbdRoute(false)), vec![SideEffect::Redraw]);
        assert_eq!(st.kbd.inspector.page, 1);
        assert_eq!(click(&mut st, ClickAction::StepKbdRoute(true)), vec![SideEffect::Redraw]);
        assert_eq!(st.kbd.inspector.page, 0);
        assert_eq!(click(&mut st, ClickAction::CopyKbdSource(0)),
            vec![SideEffect::CopyToClipboard("/fixture/keys.c".into())]);
        click(&mut st, ClickAction::InspectKbdKey(0));
        assert!(st.kbd.inspector.selected.is_none());
        click(&mut st, ClickAction::InspectKbdKey(1));
        click(&mut st, ClickAction::SelectKbdLayer(1));
        assert!(st.kbd.inspector.selected.is_none());
        assert!(click(&mut st, ClickAction::StepKbdRoute(false)).is_empty());
        assert!(click(&mut st, ClickAction::CopyKbdSource(5)).is_empty());
    }

    #[test]
    fn observing_desktop_state_never_replays_an_action() {
        use neuzot_proto::desktop::{Devices, OpenWindow, Workspace};
        let mut st = mock_domain();
        st.comp.moving = Some(1);
        st.ai.input.text = "unchanged".into();
        let view = Workspace {
            workspace: 3,
            layout: "tile".into(),
            clients: vec![OpenWindow {
                id: 9,
                is_focused: true,
                workspace: 3,
                ..Default::default()
            }],
        };
        for _ in 0..2 {
            let devices = Devices { brightness: Some(0), ..Default::default() };
            assert!(reduce(&mut st, AppCommand::Workspace(view.clone())).is_empty());
            assert!(reduce(&mut st, AppCommand::Devices(devices)).is_empty());
            assert_eq!(st.comp.moving, None);
            assert_eq!(st.comp.active_workspace, 3);
            assert_eq!(st.comp.layout, "tile");
            assert_eq!(st.comp.windows, view.clients);
            assert_eq!(st.control.devices.brightness, Some(0));
            assert_eq!(st.ai.input.text, "unchanged");
        }
    }

    #[test]
    fn display_language_does_not_change_drafts_or_translation_language() {
        use crate::config::UiLanguage;
        let mut st = mock_domain();
        st.ai.input.text = "보존할 메시지".into();
        st.translate.force_target = crate::state::translate_state::TargetLang::Ja;
        for language in [UiLanguage::En, UiLanguage::Ko] {
            let effects = reduce(&mut st, AppCommand::Click(ClickAction::SetLanguage(language)));
            assert!(effects.contains(&SideEffect::SaveUiConfig));
            assert!(effects.contains(&SideEffect::Redraw));
            assert_eq!(st.theme.ui_config.language, language);
            assert_eq!(st.ai.input.text, "보존할 메시지");
            assert_eq!(st.translate.force_target, crate::state::translate_state::TargetLang::Ja);
        }
    }

    #[test]
    fn git_search_and_preview_leave_the_original_editor_and_session_intact() {
        use crate::services::sidebar_status::{Repository, git::LocalFile};
        let mut state = mock_domain();
        state.drawer.surface_mode = SurfaceMode::Drawer;
        state.drawer.active_tab = TabId::Translate;
        state.drawer.drawer_focused = true;
        state.ai.input.insert_text("draft");
        state.control.status.git.push(Repository {
            root: "/repo".into(), changes: Some(1),
            files: [LocalFile { path: "한글.txt".into(), old_path: None, xy: *b".M", conflict: false }].into(),
            ..Repository::default()
        });
        let click = |action| AppCommand::Click(ClickAction::Git(action));
        reduce(&mut state, click(GitAction::Open(Some(0), false)));
        assert_eq!(state.control.git.as_ref().unwrap().repo, Some(0));
        assert!(state.active_input().is_none());
        reduce(&mut state, click(GitAction::Search));
        assert!(state.preserve_drawer_preedit("한"));
        let view = state.control.git.as_mut().unwrap();
        view.sync_search(&state.control.status.git, "");
        let rev = view.revision;
        let copy = reduce(&mut state, click(GitAction::Copy(rev, 0)));
        assert!(copy.iter().any(|e| matches!(e, SideEffect::CopyGitText(_, path) if path == "/repo/한글.txt")));
        assert!(state.control.git.as_ref().unwrap().preview.is_none());
        reduce(&mut state, click(GitAction::File(rev, 0)));
        let patch = "+한글\tv\r\n";
        {
            let preview = state.control.git.as_mut().unwrap().preview.as_mut().unwrap();
            preview.diff = Some(crate::services::sidebar_status::git::Diff::Text(patch.into()));
            let mut text = preview.text.borrow_mut();
            text.layout("한글.txt\n\n", patch, [0., 0., 160., 50.], 12.);
            text.select_patch();
        }
        reduce(&mut state, AppCommand::Workspace(neuzot_proto::desktop::Workspace {
            workspace: 2, layout: "tile".into(), clients: Vec::new(),
        }));
        reduce(&mut state, AppCommand::Devices(neuzot_proto::desktop::Devices {
            brightness: Some(0), ..Default::default()
        }));
        let copy = reduce(&mut state, click(GitAction::CopySelection));
        assert!(copy.iter().any(|e| matches!(e, SideEffect::CopyGitText(_, text) if text == patch)));
        assert!(reduce_smart_close(&mut state).0);
        assert!(state.control.git.as_ref().unwrap().preview.is_none());
        assert!(reduce_smart_close(&mut state).0);
        assert!(state.control.git.is_none());
        assert_eq!(state.control.dashboard_page, DashboardPage::Status);
        assert!(state.ai.dashboard_return.is_some());
        assert!(reduce_smart_close(&mut state).0);
        assert_eq!(state.drawer.active_tab, TabId::Translate);
        assert_eq!(state.ai.input.text, "draft");
    }

    #[test]
    fn explicit_ai_request_leaves_dashboard_with_draft() {
        let mut state = mock_domain();
        state.drawer.surface_mode = SurfaceMode::Drawer;
        state.ai.input.text = "draft".into();
        reduce(&mut state, AppCommand::Click(ClickAction::OpenDashboard));
        reduce(&mut state, AppCommand::OpenTab(TabId::Ai));
        assert!(state.ai.dashboard_return.is_none());
        assert!(state.active_input().is_some());
        assert_eq!(state.ai.input.text, "draft");
    }

    #[test]
    fn dashboard_preserves_control_return_tab() {
        let mut state = mock_domain();
        state.drawer.surface_mode = SurfaceMode::Drawer;
        state.drawer.active_tab = TabId::Translate;
        state.drawer.drawer_focused = true;
        for action in [ClickAction::SidebarAlerts, ClickAction::OpenDashboard, ClickAction::CloseDashboard] {
            reduce(&mut state, AppCommand::Click(action));
        }
        assert!(state.control_active());
        reduce(&mut state, AppCommand::ControlClose);
        assert_eq!(state.drawer.active_tab, TabId::Translate);
    }

    #[test]
    fn activity_keeps_selection_during_refresh_and_drops_history_on_exit() {
        use crate::services::agent_metrics::activity::sample_feed;
        let mut state = mock_domain();
        state.drawer.surface_mode = SurfaceMode::Drawer;
        state.drawer.active_tab = TabId::Translate;
        state.ai.input.text = "미전송".into();
        state.drawer.enter_compact();
        let effects = reduce(&mut state, AppCommand::Click(ClickAction::OpenActivity));
        assert!(effects.contains(&SideEffect::SetDrawerFocus(true)));
        state.drawer.compact = false;
        state.drawer.drawer_focused = true;
        let epoch = state.control.activity.epoch;
        assert!(state.active_input().is_none());
        assert!(state.control.update_activity(epoch, sample_feed([1, 2, 3])));
        reduce(&mut state, AppCommand::Click(ClickAction::ActivityTask(42)));
        assert!(state.control.activity.detail.is_none());
        reduce(&mut state, AppCommand::Click(ClickAction::DashboardOffset(1)));
        assert!(state.control.update_activity(epoch, sample_feed([4, 1, 2, 3])));
        assert_eq!(state.control.dashboard_offset, 2);
        reduce(&mut state, AppCommand::Click(ClickAction::ActivityTask(2)));
        assert_eq!(state.control.dashboard_offset, 0);
        assert!(state.control.update_activity(epoch, sample_feed([5, 4, 1, 2, 3])));
        assert_eq!(state.control.activity.detail.as_ref().unwrap().id, 2);
        assert!(reduce_smart_close(&mut state).0);
        assert_eq!(state.control.dashboard_offset, 3);
        assert!(state.control.activity.detail.is_none() && !state.drawer.compact);
        assert!(reduce_smart_close(&mut state).0);
        assert!(state.control.activity.feed.is_none() && state.drawer.compact);
        assert_eq!(state.drawer.active_tab, TabId::Translate);
        assert_eq!(state.ai.input.text, "미전송");
        reduce(&mut state, AppCommand::Click(ClickAction::OpenActivity));
        assert!(!state.control.update_activity(epoch, sample_feed([1])));
        reduce(&mut state, AppCommand::Click(ClickAction::OpenDashboard));
        assert_eq!(state.control.dashboard_page, DashboardPage::Overview);
    }

    #[test]
    fn quota_controls_dispatch_only_from_the_limits_page() {
        use crate::services::quota::Command;
        let mut state = mock_domain();
        state.drawer.surface_mode = SurfaceMode::Drawer;
        let send = || AppCommand::Click(ClickAction::Quota(Command::Connect));
        let connect = SideEffect::Quota(Command::Connect);
        reduce(&mut state, AppCommand::Click(ClickAction::OpenDashboard));
        assert!(!reduce(&mut state, send()).contains(&connect));
        reduce(&mut state, AppCommand::Click(ClickAction::DashboardPage(DashboardPage::Limits)));
        assert!(reduce(&mut state, send()).contains(&connect));
        reduce(&mut state, AppCommand::Click(ClickAction::CloseDashboard));
        assert!(!reduce(&mut state, send()).contains(&connect));
    }

    #[test]
    fn dashboard_bucket_toggles_and_resets_when_scope_changes() {
        let mut state = mock_domain();
        reduce(&mut state, AppCommand::Click(ClickAction::OpenDashboard));
        let mut r = crate::services::agent_metrics::sample_report();
        r.analytics.series = vec![[1, 2, 3, 4]; 12];
        state.control.report = Some(Box::new(r));
        let pick = AppCommand::Click(ClickAction::DashboardBucket(3));
        for value in [Some(3), None, Some(3)] {
            reduce(&mut state, AppCommand::Click(ClickAction::DashboardBucket(3)));
            assert_eq!(state.control.dashboard_bucket, value);
        }
        reduce(&mut state, AppCommand::Click(ClickAction::DashboardPage(DashboardPage::Usage)));
        assert_eq!(state.control.dashboard_bucket, None);
        reduce(&mut state, pick);
        reduce(&mut state, AppCommand::Click(ClickAction::DashboardPeriod(true)));
        assert_eq!(state.control.dashboard_bucket, None);
        reduce(&mut state, AppCommand::Click(ClickAction::DashboardBucket(10)));
        assert_eq!(state.control.dashboard_bucket, None);
    }

    #[test]
    fn dashboard_restores_compact_tab_and_draft() {
        let mut state = mock_domain();
        state.drawer.surface_mode = SurfaceMode::Drawer;
        state.drawer.active_tab = TabId::Translate;
        state.ai.input.text = "보존할 메시지".into();
        state.drawer.enter_compact();
        let effects = reduce(&mut state, AppCommand::Click(ClickAction::OpenDashboard));
        assert!(effects.contains(&SideEffect::SetDrawerFocus(true)));
        state.drawer.compact = false;
        state.drawer.drawer_focused = true;
        assert_eq!(state.drawer.active_tab, TabId::Ai);
        assert!(state.active_input().is_none());
        assert_eq!(state.tab_escape_action(), Some(ClickAction::CloseDashboard));
        let page = state.control.dashboard_page.step(true);
        reduce(&mut state, AppCommand::Click(ClickAction::DashboardPage(page)));
        assert_eq!(state.control.dashboard_page, page);
        state.drawer.hitboxes.push(crate::ui::HitBox {
            x: 0., y: 0., w: 32., h: 32., action: ClickAction::DashboardOffset(5),
        });
        reduce(&mut state, AppCommand::ScrollWheel { delta: 1 });
        assert_eq!(state.control.dashboard_offset, 5);
        reduce(&mut state, AppCommand::Click(ClickAction::DashboardPeriod(true)));
        assert!(state.control.dashboard_week);
        assert_eq!(state.control.dashboard_offset, 0);
        let (handled, effects) = reduce_smart_close(&mut state);
        assert!(handled && !effects.contains(&SideEffect::CloseDrawer));
        assert!(state.drawer.compact && state.drawer.sidebar_open);
        assert_eq!(state.drawer.active_tab, TabId::Translate);
        assert_eq!(state.ai.input.text, "보존할 메시지");
    }

    #[test]
    fn sidebar_pages_and_theme_keep_the_compact_drawer_and_draft() {
        use crate::state::{calendar::Navigation, control_state::SidebarPage};
        let mut state = mock_domain();
        state.drawer.active_tab = TabId::Ai;
        state.drawer.enter_compact();
        state.ai.input.text = "draft".into();
        state.control.calendar.set_today(2026, 12, 15);
        assert_eq!(state.control.sidebar_page, SidebarPage::Alerts);
        for action in [
            ClickAction::SidebarPage(SidebarPage::Calendar),
            ClickAction::Calendar(Navigation::Next),
        ] {
            assert_eq!(reduce(&mut state, AppCommand::Click(action)), vec![SideEffect::Redraw]);
        }
        assert_eq!(state.control.sidebar_page, SidebarPage::Calendar);
        assert_eq!(state.control.calendar.view().unwrap().year, 2027);
        let toggle = AppCommand::Click(ClickAction::ToggleLightDark);
        for dark in [ThemeMode::Default, ThemeMode::Dark] {
            state.theme.theme = Theme::from_mode(ThemeMode::Dark);
            state.theme.theme.mode = dark;
            let effects = reduce(&mut state, toggle.clone());
            assert_eq!(effects, vec![
                SideEffect::ReloadTheme(ThemeMode::Light),
                SideEffect::SaveDrawerPersistence,
                SideEffect::Redraw,
            ]);
            state.theme.reload(ThemeMode::Light);
            let effects = reduce(&mut state, toggle.clone());
            assert_eq!(effects[0], SideEffect::ReloadTheme(dark));
        }
        state.theme.theme.mode = ThemeMode::Default;
        assert_eq!(state.theme.opposite_mode(), ThemeMode::Dark);
        reduce(&mut state, AppCommand::Click(ClickAction::SidebarPage(SidebarPage::Alerts)));
        assert_eq!(state.control.sidebar_page, SidebarPage::Alerts);
        assert_eq!(state.ai.input.text, "draft");
        assert_eq!(state.drawer.active_tab, TabId::Ai);
        assert!(state.drawer.compact && !state.drawer.drawer_focused);
    }

    #[test]
    fn each_alert_opens_its_own_app_and_replaced_rows_are_inert() {
        let mut state = mock_domain();
        state.control.visible = true;
        state.control.set_section(ControlSection::Notifications);
        let note = |name: &str| serde_json::from_value(serde_json::json!({
            "id": 1, "app_name": name, "summary": "same ID"
        })).unwrap();
        state.control.update_notifications(vec![note("A"), note("B")]);
        let first = state.control.notification_key(0);
        let second = state.control.notification_key(1);
        let click = |state: &mut DomainState, action| reduce(state, AppCommand::Click(action));
        let fx = click(&mut state, ClickAction::SidebarNotification(first));
        assert!(fx.contains(&SideEffect::OpenNotification(first)));
        let fx = click(&mut state, ClickAction::ControlNotification(second));
        assert!(fx.contains(&SideEffect::OpenNotification(second)));
        assert_eq!(state.control.selected, 1);
        assert!(!state.control.snapshot.dnd_enabled);
        state.control.update_notifications(vec![note("A"), note("B")]);
        assert_eq!(second, state.control.notification_key(1));
        state.control.update_snapshot(crate::services::control_backend::ControlSnapshot {
            notifications: vec![note("C"), note("A"), note("B")],
            ..Default::default()
        });
        assert_eq!(state.control.selected, 2);
        for action in [ClickAction::SidebarNotification(first), ClickAction::ControlNotification(second)] {
            assert!(!click(&mut state, action).iter().any(|e| matches!(e, SideEffect::OpenNotification(_))));
        }
        assert_eq!(state.control.selected, 2);
        state.control.update_notifications(Vec::new());
        assert_eq!(state.control.selected, 0);
        assert!(state.control.notification(first).is_none());
    }

    #[test]
    fn compact_alert_click_opens_notification_history() {
        let mut state = mock_domain();
        state.drawer.surface_mode = SurfaceMode::Drawer;
        state.drawer.enter_compact();
        let effects = reduce(&mut state, AppCommand::Click(ClickAction::SidebarAlerts));
        assert!(effects.contains(&SideEffect::SetDrawerFocus(true)));
        state.drawer.compact = false;
        state.drawer.drawer_focused = true;
        let (handled, close) = reduce_smart_close(&mut state);
        assert!(handled && state.drawer.compact && state.drawer.sidebar_open);
        assert!(!close.contains(&SideEffect::CloseDrawer));
        assert_eq!(state.control.section, ControlSection::Notifications);
        assert_eq!(state.kbd.system_tab, SystemSubTab::Appearance);
        assert!(!effects.contains(&SideEffect::CloseDrawer));
    }

    #[test]
    fn control_subtab_returns_to_prior_system_page() {
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;
        st.drawer.active_tab = TabId::System;
        st.kbd.system_tab = SystemSubTab::Keyboard;
        reduce(&mut st, AppCommand::Click(ClickAction::SetSystemSubTab(SystemSubTab::Control)));
        assert!(st.control_active());
        let effects = reduce(&mut st, AppCommand::ControlToggle(None));
        assert!(!effects.contains(&SideEffect::CloseDrawer));
        assert_eq!(st.kbd.system_tab, SystemSubTab::Keyboard);
    }

    #[test]
    fn control_navigation_keeps_drawer_and_returns_to_draft() {
        for sidebar in [false, true] {
            let mut st = mock_domain();
            st.drawer.surface_mode = SurfaceMode::Drawer;
            st.drawer.active_tab = TabId::Ai;
            st.drawer.sidebar_open = sidebar;
            st.ai.input.text = "draft".into();
            for command in [AppCommand::ControlOpen(None), AppCommand::ControlOpen(Some(2))] {
                let effects = reduce(&mut st, command);
                assert!(!effects.contains(&SideEffect::CloseDrawer));
                assert!(st.control_active());
            }
            assert_eq!(st.control.section, ControlSection::Bluetooth);
            let effects = reduce(&mut st, AppCommand::ControlClose);
            assert!(!effects.contains(&SideEffect::CloseDrawer));
            assert_eq!(st.drawer.active_tab, TabId::Ai);
            assert_eq!(st.ai.input.text, "draft");
            assert_eq!(st.drawer.sidebar_open, sidebar);
        }
    }

    #[test]
    fn workspace_and_layout_clicks_wait_for_the_compositor_snapshot() {
        let mut state = mock_domain();
        state.comp.active_workspace = 9;
        state.comp.layout = "center_tile".into();
        for (click, expected) in [
            (ClickAction::Workspace(3), SideEffect::SwitchWorkspace(3)),
            (ClickAction::CycleWorkspace, SideEffect::SwitchWorkspace(1)),
            (ClickAction::CycleLayout, SideEffect::CycleLayout),
        ] {
            let effects = reduce(&mut state, AppCommand::Click(click));
            assert!(effects.contains(&expected));
            assert_eq!(state.comp.active_workspace, 9);
            assert_eq!(state.comp.layout, "center_tile");
        }
    }

    #[test]
    fn settings_open_the_compositor_config_and_release_focus() {
        let mut state = mock_domain();
        let effects = reduce(&mut state, AppCommand::Click(ClickAction::SettingsOpenConfig));
        assert!(effects.contains(&SideEffect::SetDrawerFocus(false)));
        assert!(effects.contains(&SideEffect::OpenCompConfigEditor));
    }

    #[test]
    fn sidebar_move_requires_the_armed_window_and_cancels_on_second_click() {
        let mut state = mock_domain();
        state.comp.windows.push(crate::comp_ipc::OpenWindow {
            id: 12, is_focused: true, ..Default::default()
        });
        let mut click = |action| reduce(&mut state, AppCommand::Click(action));
        let moves = |effects: Vec<SideEffect>| effects.iter().any(|e| matches!(e, SideEffect::MoveWindow(..)));
        click(ClickAction::BeginMove(12));
        click(ClickAction::BeginMove(12));
        assert!(!moves(click(ClickAction::MoveHere(12, 2))));
        click(ClickAction::BeginMove(12));
        assert!(!moves(click(ClickAction::MoveHere(13, 2))));
        click(ClickAction::BeginMove(12));
        assert!(moves(click(ClickAction::MoveHere(12, 2))));
    }

    #[test]
    fn external_tab_changes_preserve_editors_and_reset_transient_state() {
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;
        st.drawer.drawer_focused = false;
        st.drawer.submit_armed = true;
        st.drawer.mouse_selecting = true;
        st.ai.selector = Some(crate::state::ai_state::AiSelector::Model);
        st.ai.input.text = "한글 초안".into();
        st.ai.input.cursor = "한글".len();
        st.ai.input.sel_anchor = Some(0);
        st.kbd.term_scroll = 42.0;
        let fx = reduce(&mut st, AppCommand::OpenTab(TabId::Term));
        assert!(fx.contains(&SideEffect::EnsureTermPty));
        assert!(fx.contains(&SideEffect::SetDrawerFocus(true)));
        assert!(fx.contains(&SideEffect::ResetImeInput));
        assert!(!st.drawer.submit_armed && !st.drawer.mouse_selecting && st.ai.selector.is_none());
        reduce(&mut st, AppCommand::OpenSystemKeyboard);
        assert_eq!(st.kbd.term_scroll, 0.0);
        st.kbd.term_scroll = 42.0;
        reduce(&mut st, AppCommand::OpenSystemKeyboard);
        assert_eq!(st.kbd.term_scroll, 42.0);
        let fx = reduce(&mut st, AppCommand::OpenTab(TabId::Translate));
        assert!(fx.contains(&SideEffect::MaybeAutoloadPrimaryTranslate));
        reduce(&mut st, AppCommand::CycleTab { reverse: true });
        assert_eq!(st.drawer.active_tab, TabId::Ai);
        assert_eq!(st.ai.input.selection_range(), Some((0, "한글".len())));
        assert_eq!(st.ai.input.text, "한글 초안");
    }

    #[test]
    fn composing_syllable_stays_in_its_editor_when_leaving_the_drawer() {
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;
        for tab in [TabId::Ai, TabId::Translate, TabId::Files] {
            st.drawer.active_tab = tab;
            let input = st.active_input_mut().unwrap();
            input.insert_text("한자 입력");
            input.sel_anchor = Some("한".len());
            input.cursor = "한자".len();
            st.drawer.submit_armed = true;
            st.apps.selected = 3;
            assert!(st.preserve_drawer_preedit("글"));
            assert!(!st.drawer.submit_armed);
            assert_eq!(st.active_input().unwrap().text, "한글 입력");
            assert_eq!(st.active_input().unwrap().cursor, "한글".len());
            assert_eq!(st.apps.selected, if tab == TabId::Files { 0 } else { 3 });
            reduce(&mut st, AppCommand::CycleTab { reverse: false });
            assert!(!st.preserve_drawer_preedit(""));
            reduce(&mut st, AppCommand::CycleTab { reverse: true });
            assert_eq!(st.active_input().unwrap().text, "한글 입력");
        }
        for tab in [TabId::Term, TabId::System] {
            st.drawer.active_tab = tab;
            assert!(!st.preserve_drawer_preedit("글"));
        }
        st.drawer.active_tab = TabId::Ai;
        st.ai.history_open = true;
        assert!(!st.preserve_drawer_preedit("글"));
        st.ai.history_open = false;
        st.locus.is_open = true;
        assert!(!st.preserve_drawer_preedit("글"));
        assert!(st.locus.input.text.is_empty() && st.kbd.input.text.is_empty());
        assert_eq!(st.ai.input.text, "한글 입력");
    }

    #[test]
    fn shortcut_search_only_edits_the_keyboard_panel() {
        use crate::state::kbd_state::SystemSubTab;
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;
        reduce(&mut st, AppCommand::OpenSystemKeyboard);
        st.kbd.term_scroll = 100.0;
        assert!(st.preserve_drawer_preedit("검색"));
        assert_eq!(st.kbd.term_scroll, 0.0);
        for sub in [SystemSubTab::Appearance, SystemSubTab::KeyHub, SystemSubTab::Graphic] {
            reduce(&mut st, AppCommand::Click(ClickAction::SetSystemSubTab(sub)));
            assert!(st.active_input().is_none() && st.active_input_mut().is_none());
            assert!(!st.preserve_drawer_preedit("다른 입력"));
        }
        reduce(&mut st, AppCommand::OpenSystemKeyboard);
        assert_eq!(st.active_input().unwrap().text, "검색");
        reduce(&mut st, AppCommand::Click(ClickAction::ToggleKbdMenu));
        assert!(st.active_input().is_none());
        reduce(&mut st, AppCommand::Click(ClickAction::ToggleKbdMenu));
        let fx = reduce(&mut st, AppCommand::Click(ClickAction::ClearKbdSearch));
        assert!(fx.contains(&SideEffect::ResetImeInput));
        assert!(st.kbd.input.text.is_empty());
        assert!(st.kbd.input.undo());
        assert_eq!(st.kbd.input.text, "검색");
    }

    #[test]
    fn app_search_survives_switches_and_clear_is_undoable() {
        let mut st = mock_domain();
        st.drawer.active_tab = TabId::Files;
        st.apps.input.text = "편집기".into();
        st.apps.input.cursor = st.apps.input.text.len();
        st.apps.input.sel_anchor = Some(0);
        st.apps.selected = 5;
        st.apps.scroll = 3;
        use crate::state::scrollbar::{ScrollBar, ScrollTarget};
        st.drawer.surface_mode = SurfaceMode::Drawer;
        st.drawer.hitboxes.push(crate::ui::HitBox {
            x: 400., y: 0., w: 15., h: 200.,
            action: ClickAction::ScrollBar(ScrollBar::new(ScrollTarget::Apps(1), 10, 5, 3)),
        });
        assert!(st.press_scrollbar(407., 48.));
        reduce(&mut st, AppCommand::CycleTab { reverse: true });
        reduce(&mut st, AppCommand::Click(ClickAction::SelectTab(TabId::Files.index())));
        assert_eq!(st.apps.input.selection_range(), Some((0, "편집기".len())));
        assert_eq!((st.apps.selected, st.apps.scroll), (5, 3));
        assert!(st.drawer.scroll_drag.is_none());
        let fx = reduce(&mut st, AppCommand::Click(ClickAction::AppsClearSearch));
        assert!(fx.contains(&SideEffect::ResetImeInput));
        assert!(st.apps.input.text.is_empty() && st.apps.input.sel_anchor.is_none());
        assert_eq!((st.apps.input.cursor, st.apps.selected, st.apps.scroll), (0, 0, 0));
        assert!(st.apps.input.undo());
        assert_eq!(st.apps.input.text, "편집기");
    }

    #[test]
    fn plugin_list_and_skill_palette_follow_the_active_backend() {
        use crate::services::ai_backend::AiCatalog;
        use crate::state::ai_state::AiSelector::Plugins;
        let mut st = mock_domain();
        st.drawer.active_tab = TabId::Ai;
        st.ai.cli_backend = "codex".into();
        st.ai.input.insert_text("보존할 초안");
        let open = AppCommand::Click(ClickAction::AiToggleSelector(Plugins));
        assert!(reduce(&mut st, open).contains(&SideEffect::LoadAiCatalog));
        let request = st.ai.begin_catalog_load().unwrap();
        assert!(st.ai.begin_catalog_load().is_none());
        let catalog = AiCatalog {
            plugins: (0..16).map(|i| format!("plugin-{i}")).collect(),
            skills: vec!["editor:check".into()],
        };
        assert!(st.ai.finish_catalog_load(request, catalog.clone()));
        let page = |st: &mut DomainState, delta| {
            reduce(st, AppCommand::Click(ClickAction::AiPluginsPage(delta)));
            st.ai.plugins_page
        };
        assert_eq!(page(&mut st, -1), 0);
        assert_eq!(page(&mut st, 1), 1);
        assert_eq!(page(&mut st, 10), 2);
        reduce(&mut st, AppCommand::Click(ClickAction::ModalCard));
        assert_eq!(st.ai.selector, Some(Plugins));
        let late = st.ai.begin_catalog_load().unwrap();
        let effects = reduce(&mut st, AppCommand::Click(ClickAction::AiSelectBackend(1)));
        assert!(effects.contains(&SideEffect::LoadAiCatalog));
        assert_eq!(st.ai.plugins_page, 0);
        assert_eq!(st.ai.catalog, AiCatalog::default());
        let current = st.ai.begin_catalog_load().unwrap();
        assert!(!st.ai.finish_catalog_load(late, catalog));
        assert!(st.ai.finish_catalog_load(current, AiCatalog::default()));
        assert_eq!(st.ai.input.text, "보존할 초안");
    }

    #[test]
    fn editing_a_slash_search_resets_paging_and_outside_click_keeps_the_draft() {
        let mut st = mock_domain();
        st.drawer.active_tab = TabId::Ai;
        st.ai.catalog.skills = (0..20).map(|n| format!("editor:check-{n}")).collect();
        st.ai.input.insert_text("/");
        st.ai.refresh_slash_query();
        st.ai.page_palette(2);
        assert_ne!(st.ai.cmd_palette_selected, 0);
        st.ai.input.insert_text("check");
        st.ai.refresh_slash_query();
        assert_eq!(st.ai.selected_palette_action(), Some(ClickAction::AiInsertSkill(0)));
        reduce(&mut st, AppCommand::DismissOverlays);
        assert!(!st.ai.is_cmd_palette_visible());
        assert_eq!(st.ai.input.text, "/check");
        st.ai.input.text = "/검토".into();
        st.ai.input.cursor = st.ai.input.text.len();
        st.ai.refresh_slash_query();
        assert_eq!(st.ai.selected_palette_action(), Some(ClickAction::AiQuickPrompt(1)));
        reduce(&mut st, AppCommand::Click(ClickAction::OpenDashboard));
        assert!(!st.ai.is_cmd_palette_visible());
        reduce(&mut st, AppCommand::Click(ClickAction::CloseDashboard));
        assert!(!st.ai.is_cmd_palette_visible());
        assert_eq!(st.ai.input.text, "/검토");
    }

    #[test]
    fn palette_filters_pages_and_inserts_skills_without_sending() {
        use crate::state::ai_state::{AiAttachment, AiState, AttachmentKind};
        let mut st = mock_domain();
        st.drawer.active_tab = TabId::Ai;
        st.ai.cli_backend = "codex".into();
        st.ai.catalog.skills = (0..17).map(|n| format!("test:check-{n}")).collect();
        st.ai.input.insert_text("/review 한글 초안");
        st.ai.push_attachment(AiAttachment {
            kind: AttachmentKind::FullText, label: "text".into(), content: "body".into(),
        });
        let open = AppCommand::Click(ClickAction::AiToggleCmdPalette);
        assert!(reduce(&mut st, open).contains(&SideEffect::LoadAiCatalog));
        assert_eq!(st.ai.selected_palette_action(), Some(ClickAction::AiQuickPrompt(0)));
        reduce(&mut st, AppCommand::Click(ClickAction::AiPalettePage(1)));
        assert_eq!(st.ai.cmd_palette_selected, AiState::AI_PAGE_SIZE);
        st.ai.move_in_palette(-1);
        let action = st.ai.selected_palette_action().unwrap();
        assert_eq!(action, ClickAction::AiInsertSkill(2));
        let effects = reduce(&mut st, AppCommand::Click(action));
        assert_eq!(st.ai.input.text, "/review $test:check-2 한글 초안");
        assert!(!st.ai.is_cmd_palette_visible() && st.ai.messages.is_empty());
        assert_eq!(st.ai.attachments.len(), 1);
        assert!(!effects.iter().any(|fx| matches!(fx, SideEffect::SpawnAiChat { .. })));
        assert!(st.ai.input.undo());
        assert_eq!(st.ai.input.text, "/review 한글 초안");
        st.ai.input.text = "/CHECK-16".into();
        assert!(st.ai.is_cmd_palette_visible());
        let action = st.ai.selected_palette_action().unwrap();
        assert_eq!(action, ClickAction::AiInsertSkill(16));
        reduce(&mut st, AppCommand::Click(action));
        assert_eq!(st.ai.input.text, "$test:check-16 ");
        assert_eq!(st.ai.input.cursor, st.ai.input.text.len());
        assert_eq!(st.ai.attachments.len(), 1);
    }

    #[test]
    fn command_palette_dismisses_without_deleting_and_preserves_prompt_body() {
        let mut st = mock_domain();
        st.drawer.sidebar_open = true;
        st.ai.input.text = "/rev".into();
        st.ai.input.cursor = 4;
        assert_eq!(st.tab_escape_action(), Some(ClickAction::AiToggleCmdPalette));
        reduce(&mut st, AppCommand::Click(ClickAction::AiToggleCmdPalette));
        assert!(!st.ai.is_cmd_palette_visible());
        assert_eq!((&*st.ai.input.text, st.ai.input.cursor), ("/rev", 4));
        st.ai.input.insert_text("i");
        st.ai.refresh_slash_query();
        assert!(st.ai.is_cmd_palette_visible());
        reduce(&mut st, AppCommand::Click(ClickAction::AiQuickPrompt(1)));
        assert_eq!(st.ai.input.text, "/review ");
        st.ai.input.insert_text("첫 문장\n두 번째 문장");
        for _ in 0..2 {
            reduce(&mut st, AppCommand::Click(ClickAction::AiToggleCmdPalette));
        }
        assert_eq!(st.ai.input.text, "/review 첫 문장\n두 번째 문장");
        reduce(&mut st, AppCommand::Click(ClickAction::AiQuickPrompt(0)));
        assert_eq!(st.ai.input.text, "/summary 첫 문장\n두 번째 문장");
        assert!(st.ai.input.undo());
        assert_eq!(st.ai.input.text, "/review 첫 문장\n두 번째 문장");
        st.ai.input.text = "일반 초안".into();
        st.ai.input.cursor = st.ai.input.text.len();
        reduce(&mut st, AppCommand::Click(ClickAction::AiQuickPrompt(1)));
        assert_eq!(st.ai.input.text, "/review 일반 초안");
    }

    #[test]
    fn escape_targets_the_visible_tool_before_the_sidebar() {
        let mut st = mock_domain();
        st.drawer.sidebar_open = true;
        st.translate.settings_open = true;
        st.kbd.term_search_open = true;
        st.ai.history_open = true;
        st.kbd.kbd_menu_open = true;
        for (tab, expected) in [
            (TabId::System, ClickAction::ToggleKbdMenu),
            (TabId::Translate, ClickAction::TranslateToggleSettings),
            (TabId::Term, ClickAction::TermToggleSearch),
            (TabId::Ai, ClickAction::AiToggleHistory),
        ] {
            st.drawer.active_tab = tab;
            assert_eq!(st.tab_escape_action(), Some(expected));
            reduce(&mut st, AppCommand::Click(expected));
            assert_eq!(st.tab_escape_action(), None);
            assert!(st.drawer.sidebar_open);
        }
    }

    #[test]
    fn cycling_tabs_matches_clicks_and_preserves_drafts() {
        for start in TabId::ALL {
            for reverse in [false, true] {
                let mut st = mock_domain();
                st.drawer.active_tab = start;
                st.ai.input.text = "draft".into();
                st.ai.selector = Some(crate::state::ai_state::AiSelector::Model);
                let target = if reverse { start.prev() } else { start.next() };
                let effects = reduce(&mut st, AppCommand::CycleTab { reverse });
                assert_eq!(st.drawer.active_tab, target);
                assert!(st.ai.selector.is_none());
                assert_eq!(st.ai.input.text, "draft");
                assert_eq!(effects.contains(&SideEffect::EnsureTermPty), target == TabId::Term);
                assert!(effects.contains(&SideEffect::ResetImeInput));
            }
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
    fn translation_owns_source_until_history_replaces_it() {
        let mut st = mock_domain();
        st.drawer.active_tab = TabId::Translate;
        st.translate.input.text = "original".into();
        let initial = reduce(&mut st, AppCommand::SubmitActiveInput);
        assert!(
            !initial
                .iter()
                .any(|effect| matches!(effect, SideEffect::SpawnTranslate { .. }))
        );
        assert!(st.ai.panel.is_some());
        let submit = reduce(
            &mut st,
            AppCommand::Click(ClickAction::Request(crate::state::request::Action::Once)),
        );
        assert!(
            submit
                .iter()
                .any(|effect| matches!(effect, SideEffect::SpawnTranslate { .. }))
        );
        assert!(st.translate.setup.consent.is_none());
        let id = st.translate.gen_id;
        st.translate.input.text = "edited".into();
        assert_eq!(st.translate.pending_source.as_deref(), Some("original"));
        st.translate.history.push(("a".into(), "b".into(), "ko".into()));
        let effects = reduce(&mut st, AppCommand::Click(ClickAction::TranslateHistoryPick(0)));
        assert!(effects.contains(&SideEffect::KillTranslateProcess));
        assert_ne!(st.translate.gen_id, id);
        assert!(st.translate.pending_source.is_none());
        assert_eq!(st.translate.result, "b");
    }

    #[test]
    fn delayed_paste_requires_original_editor_and_terminal() {
        use crate::app::{clipboard::Destination, ClipboardRequestKind::PasteIntoActiveInput};
        let mut st = mock_domain();
        st.drawer.active_tab = TabId::Ai;
        st.drawer.surface_mode = SurfaceMode::Drawer;
        st.drawer.drawer_focused = true;
        let capture = |s: &DomainState, id| Destination::capture(s, PasteIntoActiveInput, Some(id));
        let target = capture(&st, 1);
        assert!(target.is_some());
        st.ai.input.text.push('a');
        assert!(capture(&st, 1) != target);
        st.drawer.active_tab = TabId::Term;
        assert!(capture(&st, 1) != target);
        assert!(capture(&st, 1) != capture(&st, 2));
        st.kbd.term_search_open = true;
        assert!(capture(&st, 1).is_none());
    }

    #[test]
    fn primary_selection_never_replaces_a_translation_draft() {
        use crate::app::{clipboard::Destination, ClipboardRequestKind::AutoloadPrimaryTranslate};
        let mut st = mock_domain();
        st.drawer.active_tab = TabId::Translate;
        assert!(Destination::capture(&st, AutoloadPrimaryTranslate, None).is_some());
        st.translate.input.text = "작성 중".into();
        assert!(Destination::capture(&st, AutoloadPrimaryTranslate, None).is_none());
    }

    #[test]
    fn history_has_no_hidden_send_target() {
        let mut st = mock_domain();
        st.drawer.active_tab = TabId::Ai;
        st.ai.input.text = "draft".into();
        st.ai.history_open = true;
        assert!(st.active_input().is_none());
        assert!(reduce(&mut st, AppCommand::SubmitActiveInput).is_empty());
        assert_eq!(st.ai.input.text, "draft");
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
            SideEffect::SpawnAiChat { prompt, selection, .. }
            if prompt.ends_with("Explain Wayland")
                && selection.provider == "gemini"
                && selection.model.is_none()
        )));

        // Calling submit while generating cancels streaming
        st.ai.streaming = "Partial answer".into();
        let cancel_effs = reduce(&mut st, AppCommand::Click(ClickAction::AiSendOrStop));
        assert!(!st.ai.generating);
        assert_eq!(
            cancel_effs,
            vec![
                SideEffect::Redraw,
                SideEffect::KillAiProcess,
                SideEffect::SaveAiSessions
            ]
        );
        assert_eq!(st.ai.sessions[0].messages, st.ai.messages);
        assert!(
            st.ai
                .messages
                .iter()
                .all(|m| m.meta.as_ref().unwrap().incomplete)
        );
        assert_eq!(st.ai.messages.len(), 2);
        assert!(st.ai.messages[1].content.contains("[중단됨]"));
    }

    #[test]
    fn agy_does_not_send_unlisted_models_or_discard_the_draft() {
        let mut st = mock_domain();
        st.drawer.active_tab = TabId::Ai;
        st.ai.input.text = "draft".into();
        let effects = reduce(&mut st, AppCommand::Click(ClickAction::AiSelectBackend(1)));
        assert!(effects.contains(&SideEffect::LoadAgyModels));
        st.ai.profile.agy_id = "removed".into();
        st.ai.agy_models = crate::services::ai_backend::parse_agy_models("only\tOnly");
        let effects = reduce(&mut st, AppCommand::SubmitActiveInput);
        assert!(!effects.iter().any(|e| matches!(e, SideEffect::SpawnAiChat { .. })));
        assert_eq!(st.ai.input.text, "draft");
        reduce(&mut st, AppCommand::Click(ClickAction::AiSelectModel(0)));
        let effects = reduce(&mut st, AppCommand::SubmitActiveInput);
        assert!(effects.iter().any(|e| matches!(e, SideEffect::SpawnAiChat { selection, .. } if selection.model.as_deref()==Some("only"))));
    }

    #[test]
    fn selecting_ai_backend_persists_and_routes_chat_to_codex() {
        let mut st = mock_domain();
        let select_effects = reduce(&mut st, AppCommand::Click(ClickAction::AiSelectBackend(3)));
        assert_eq!(st.ai.cli_backend, "codex");
        assert!(select_effects.contains(&SideEffect::SaveChatConfig));

        use crate::services::ai_backend::CodexSandbox;
        assert_eq!(st.ai.sandbox, CodexSandbox::ReadOnly);
        reduce(
            &mut st,
            AppCommand::Click(ClickAction::AiSelectSandbox(CodexSandbox::WorkspaceWrite)),
        );
        assert_eq!(st.ai.resolved_model_id(), None);
        st.ai.codex_models = crate::services::ai_backend::parse_codex_catalog(
            br#"{"models":[{"slug":"test-model","visibility":"list"}]}"#,
        );
        st.ai.input.text = "Explain this project".into();
        let effects = reduce(&mut st, AppCommand::Click(ClickAction::AiSelectModel(1)));
        assert!(effects.contains(&SideEffect::SaveChatConfig));
        assert_eq!(st.ai.input.text, "Explain this project");
        st.ai.input.cursor = st.ai.input.text.len();
        let send_effects = reduce(&mut st, AppCommand::SubmitActiveInput);
        assert!(send_effects.iter().any(|effect| matches!(
            effect,
            SideEffect::SpawnAiChat { selection, sandbox: CodexSandbox::WorkspaceWrite, .. }
                if selection.provider == "codex" && selection.model.as_deref() == Some("test-model")
        )));

        reduce(&mut st, AppCommand::Click(ClickAction::AiSelectModel(0)));
        assert_eq!(st.ai.resolved_model_id(), None);
        let id = st.ai.gen_id;
        st.ai.push_chunk(id, "answer");
        st.ai.finish_stream(id, true, None);
        assert_eq!(st.ai.messages[1].model.as_deref(), Some("test-model"));
        reduce(&mut st, AppCommand::Click(ClickAction::AiSelectBackend(1)));
        assert_eq!(st.ai.sandbox, CodexSandbox::ReadOnly);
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

        st.translate.setup.consent = Some(crate::state::translate_state::routing::Consent::pair(
            "gemini",
            &Default::default(),
        ));
        let swap_effs = reduce(&mut st, AppCommand::Click(ClickAction::TranslateSwap));
        assert_eq!(st.translate.input.text, "드로어");
        assert_eq!(st.translate.force_target, TargetLang::En);
        assert!(swap_effs.iter().any(|e| matches!(
            e,
            SideEffect::SpawnTranslate { req, .. } if req.target_lang == "en" && req.mode == "fast" && req.glossary.is_empty()
        )));
    }

    #[test]
    fn delayed_clipboard_paste_belongs_to_its_original_memo() {
        use crate::app::{clipboard::Destination, ClipboardRequestKind::PasteIntoActiveInput};
        let mut state = mock_domain();
        state.drawer.surface_mode = SurfaceMode::Drawer;
        state.drawer.drawer_focused = true;
        state.drawer.active_tab = TabId::Memo;
        state.memo.prefs = Default::default();
        let destination = |state: &DomainState| Destination::capture(state, PasteIntoActiveInput, None);
        let search = destination(&state);
        assert!(state.memo.new_note());
        let first = destination(&state);
        assert!(first.is_some() && first != search);
        state.memo.prefs.mode = crate::state::memo::Mode::Preview;
        assert!(state.active_input().is_none());
        assert!(state.active_input_mut().is_none());
        assert!(destination(&state).is_none());
        state.memo.prefs.mode = crate::state::memo::Mode::Edit;
        assert!(state.memo.new_note());
        assert!(destination(&state) != first);
    }

    #[test]
    fn files_sources_keep_queries_and_clipboard_ownership_in_both_directions() {
        use crate::app::{clipboard::Destination, ClipboardRequestKind::PasteIntoActiveInput};
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;
        st.drawer.drawer_focused = true;
        st.drawer.active_tab = TabId::Files;
        let capture = |s: &DomainState| Destination::capture(s, PasteIntoActiveInput, None);
        let switch = |s: &mut DomainState, mode| reduce(s, AppCommand::Click(ClickAction::AppsSetViewMode(mode)));
        let cycle = |s: &mut DomainState, reverse| reduce(s, AppCommand::CycleFileSource { reverse });

        let app = capture(&st);
        assert!(app.is_some());
        switch(&mut st, AppsViewMode::Grid);
        assert!(app == capture(&st));
        switch(&mut st, AppsViewMode::Files);
        reduce(&mut st, AppCommand::Click(ClickAction::ShowApps));
        assert_eq!(st.apps.view_mode, AppsViewMode::Grid);
        cycle(&mut st, false);
        assert!(st.files_active() && st.files.page.local());
        assert!(app != capture(&st));
        assert!(st.preserve_drawer_preedit("문서"));
        cycle(&mut st, false);
        assert!(st.files_active() && !st.files.page.local());
        st.active_input_mut().unwrap().insert_text("저장소");
        cycle(&mut st, false);
        assert!(st.apps_active());
        assert_eq!(st.apps.view_mode, AppsViewMode::Grid);
        st.active_input_mut().unwrap().insert_text("브라우저");
        for expected in ["저장소", "문서", "브라우저"] {
            cycle(&mut st, true);
            assert_eq!(st.active_input().unwrap().text, expected);
        }
        switch(&mut st, AppsViewMode::List);
        assert_eq!(st.active_input().unwrap().text, "브라우저");
        reduce(&mut st, AppCommand::OpenTab(TabId::Files));
        assert!(st.files_active() && st.files.page.local());
        assert_eq!(st.active_input().unwrap().text, "문서");
        st.files.editing = Some(FileAction::NewFolder);
        st.files.name.insert_text("미완성");
        assert!(cycle(&mut st, false).is_empty());
        assert_eq!(st.active_input().unwrap().text, "미완성");
        reduce(&mut st, AppCommand::Click(ClickAction::Files(FileAction::Cancel)));
        reduce(&mut st, AppCommand::OpenApps);
        assert_eq!(st.apps.view_mode, AppsViewMode::List);
        assert_eq!(st.active_input().unwrap().text, "브라우저");
    }

    #[test]
    fn files_settings_keep_queries_dormant_and_restore_them_without_loading_in_system() {
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;
        st.drawer.active_tab = TabId::System;
        st.kbd.system_tab = SystemSubTab::Files;
        st.apps.all_apps.push(crate::apps::AppEntry { name: "Music".into(), ..Default::default() });
        st.apps.input.insert_text("not-a-match");
        st.files.page.input.insert_text("report");
        st.files.sync_filter("");
        assert!(st.apps.filtered("", true).is_empty());
        assert!(st.files.searching());
        let toggle = |s: &mut DomainState, pref| {
            let fx = reduce(s, AppCommand::Click(ClickAction::SettingsFiles(pref)));
            assert!(fx.contains(&SideEffect::SaveAppConfig));
        };
        for pref in Preference::ALL {
            toggle(&mut st, pref);
        }
        assert!(!st.files.show_search && st.files.preview.enabled && st.files.show_hidden);
        assert!(!st.files.searching() && st.files.page.filter_current(false));
        assert_eq!(st.apps.filtered("한", st.files.show_search).len(), 1);
        let fx = reduce(&mut st, AppCommand::Click(ClickAction::AppsSetViewMode(AppsViewMode::Files)));
        assert_eq!(st.drawer.active_tab, TabId::System);
        assert!(!fx.iter().any(|e| matches!(e, SideEffect::FileRequest(_))));
        let fx = reduce(&mut st, AppCommand::Click(ClickAction::SelectTab(TabId::Files.index())));
        assert!(fx.iter().any(|e| matches!(e, SideEffect::FileRequest(_))));
        assert!(st.files_active());
        assert!(st.active_input().is_none() && st.active_input_mut().is_none());
        assert!(!st.preserve_drawer_preedit("한"));
        reduce(&mut st, AppCommand::OpenApps);
        assert!(st.active_input().is_none() && st.active_input_mut().is_none());
        assert!(!st.preserve_drawer_preedit("한"));
        reduce(&mut st, AppCommand::OpenTab(TabId::System));
        toggle(&mut st, Preference::Search);
        assert!(st.files.show_search && st.files.page.filter_current(true));
        assert_eq!(st.files.page.input.text, "report");
        assert_eq!(st.apps.input.text, "not-a-match");
        assert!(st.apps.filtered("", st.files.show_search).is_empty());
    }

    #[test]
    fn files_ignore_late_results_and_scope_clipboard_reads_to_one_editor() {
        use crate::app::{clipboard::Destination, ClipboardRequestKind::PasteIntoActiveInput};
        use crate::services::files::{Reply, ResultData};
        use crate::state::files::{Action, Busy, Location, Notice};
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;
        st.drawer.drawer_focused = true;
        let capture = |s: &DomainState| Destination::capture(s, PasteIntoActiveInput, None);
        reduce(&mut st, AppCommand::OpenTab(TabId::Files));
        let editor = capture(&st);
        let first = st.files.serial;
        reduce(&mut st, AppCommand::Click(ClickAction::Files(Action::Store)));
        assert!(editor.is_some() && editor != capture(&st));
        assert!(st.finish_files(Reply { serial: first, result: Err(Notice::InvalidPath) }).is_empty());
        assert_eq!(st.files.busy, Some(Busy::Reading));
        assert_eq!(st.files.page.location, Location::Spaces);
        assert!(st.files.notice.is_none());
        st.finish_files(Reply { serial: st.files.serial, result: Ok(ResultData::Listing(None, vec![])) });
        assert!(st.files.busy.is_none());
        assert!(!st.files.allowed(Action::NewFolder));
        assert!(!st.files.allowed(Action::Trash));
        reduce(&mut st, AppCommand::Click(ClickAction::Files(Action::Local)));
        assert!(editor != capture(&st));
    }

    #[test]
    fn files_keep_the_list_capacity_when_a_parent_reply_beats_the_first_frame() {
        use crate::services::{files::{Reply, ResultData}, store_client::LocusSpace};
        use crate::state::files::{Action, Location, Page, Row};
        let mut st = mock_domain();
        st.drawer.active_tab = TabId::Files;
        st.apps.set_view_mode(AppsViewMode::Files);
        st.files.page = Page::new(Location::Objects("Work".into()));
        st.files.page.set_capacity(11);
        reduce(&mut st, AppCommand::Click(ClickAction::Files(Action::Up)));
        let rows = (0..20).map(|id| Row::Space(LocusSpace {
            id, name: if id == 1 { "Work".into() } else { format!("Project {id}") },
            intent: String::new(), created_at: 0,
        })).collect();
        st.finish_files(Reply { serial: st.files.serial, result: Ok(ResultData::Listing(None, rows)) });
        let page = &mut st.files.page;
        assert_eq!(page.selected, 1);
        assert_eq!(page.scroll, 0);
        assert!(page.visible(0) && page.visible(1));
        page.move_by(7);
        page.set_capacity(4);
        assert!(page.visible(8));
        page.scroll_to(15);
        page.set_capacity(5);
        assert_eq!(page.scroll, 15);
    }

    #[test]
    fn an_attachment_cannot_switch_to_another_chat_or_steal_focus() {
        use crate::services::files::{Reply, ResultData};
        use crate::state::ai_state::{AiAttachment, AttachmentKind};
        use crate::state::files::Busy;
        for (focused, session, generation) in [(false, None, 1), (true, Some("new"), 1), (true, None, 2), (true, None, 1)] {
            let mut st = mock_domain();
            st.drawer.surface_mode = SurfaceMode::Drawer;
            st.drawer.active_tab = TabId::Files;
            st.apps.set_view_mode(AppsViewMode::Files);
            st.drawer.drawer_focused = focused;
            st.files.busy = Some(Busy::Attaching);
            st.ai.active_session_id = session.map(str::to_owned);
            st.ai.gen_id = generation;
            st.ai.input.insert_text("draft");
            let item = AiAttachment {
                kind: AttachmentKind::FullText,
                label: "file".into(),
                content: "sample".into(),
            };
            st.finish_files(Reply {
                serial: st.files.serial,
                result: Ok(ResultData::Attachment(item, 1, None)),
            });
            let accepted = focused && session.is_none() && generation == 1;
            assert_eq!(st.ai.attachments.len(), usize::from(accepted));
            assert_eq!(st.drawer.active_tab == TabId::Ai, accepted);
            assert_eq!(st.ai.input.text, "draft");
        }
    }

    #[test]
    fn scrollbar_routes_by_surface_and_preserves_selection() {
        use crate::state::scrollbar::{ScrollBar, ScrollTarget};
        use crate::ui::{HitBox, UiFrame};
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;
        st.kbd.term_max_scroll = 320.5;
        st.kbd.system_tab = SystemSubTab::Keyboard;
        st.translate.input_scroll_max = 425.;
        st.translate.input.text = "selected text".into();
        st.translate.input.cursor = 8;
        st.translate.input.sel_anchor = Some(0);
        st.files.page.filtered = (0..40).collect();
        st.files.page.capacity = 8;
        for (tab, target) in [
            (TabId::Ai, ScrollTarget::AiFeed),
            (TabId::Translate, ScrollTarget::TranslateSource),
            (TabId::Translate, ScrollTarget::TranslateResult),
            (TabId::System, ScrollTarget::System(SystemSubTab::Keyboard)),
            (TabId::Files, ScrollTarget::Apps(4)),
            (TabId::Files, ScrollTarget::Files),
            (TabId::Memo, ScrollTarget::MemoList),
        ] {
            st.drawer.active_tab = tab;
            if target == ScrollTarget::Files {
                st.apps.set_view_mode(AppsViewMode::Files);
            }
            let mut f = UiFrame::new(2., &st.theme.theme, None);
            f.scroll_indicator(800., 100., 600., ScrollBar::new(target, 32, 8, 0));
            st.drawer.hitboxes = f.hitboxes;
            assert!(!st.press_scrollbar(365., 180.));
            assert!(st.press_scrollbar(392., 180.));
            assert!(st.drag_scrollbar(600.));
            match tab {
                TabId::Ai => {
                    assert_eq!(st.ai.scroll, 0);
                    st.drag_scrollbar(0.);
                    assert_eq!(st.ai.scroll, 32);
                    assert_eq!(st.drawer.anim_ai_scroll_px,
                        st.drawer.ai_scroll_pixels(32, st.theme.ui_config.output_font_size));
                    st.drag_scrollbar(600.);
                    assert_eq!(st.drawer.anim_ai_scroll_px, 0.0);
                }
                TabId::Translate if target == ScrollTarget::TranslateSource => {
                    assert_eq!(st.translate.input_scroll, 425.);
                    assert!(st.translate.manual_scroll);
                    assert_eq!(st.translate.input.selection_range(), Some((0, 8)));
                    assert_eq!(st.translate.scroll, 0);
                }
                TabId::Translate => assert_eq!(st.translate.scroll, 32),
                TabId::System => assert_eq!(st.kbd.term_scroll, 320.5),
                TabId::Files if st.apps_active() => {
                    assert_eq!(st.apps.scroll, 128);
                    assert!(!st.apps.follow_selected);
                }
                TabId::Files => {
                    assert_eq!(st.files.page.scroll, 32);
                    assert_eq!(st.files.page.selected, 0);
                }
                TabId::Memo => {
                    assert_eq!(st.memo.list_offset, 32);
                    assert_eq!(st.memo.highlight, 32);
                }
                TabId::Term => unreachable!(),
            }
            st.drawer.info_modal_open = true;
            assert!(st.drag_scrollbar(0.));
            assert!(st.drawer.scroll_drag.is_none());
            assert!(!st.press_scrollbar(392., 180.));
            st.drawer.info_modal_open = false;
            st.drawer.hitboxes.push(HitBox {
                x: 380., y: 160., w: 20., h: 40., action: ClickAction::ModalCard,
            });
            assert!(!st.press_scrollbar(392., 180.));
        }
    }

    #[test]
    fn scrolling_an_editor_track_keeps_the_reader_and_draft_independent() {
        use crate::state::scrollbar::{ScrollBar, ScrollTarget};
        use crate::ui::UiFrame;
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;
        st.drawer.active_input_box = Some((20., 100., 340., 120., 14.));
        st.ai.input.text = "draft".into();
        st.ai.input.cursor = 3;
        st.ai.input_scroll_max = 252.5;
        st.ai.scroll = 9;
        st.translate.input_scroll_max = 242.;
        st.translate.scroll = 5;
        for (tab, target) in [
            (TabId::Ai, ScrollTarget::AiInput { preedit_len: 3 }),
            (TabId::Translate, ScrollTarget::TranslateSource),
        ] {
            st.drawer.active_tab = tab;
            let mut f = UiFrame::new(1., &st.theme.theme, None);
            f.scroll_indicator(378., 100., 120., ScrollBar::new(target, 253, 120, 0));
            st.drawer.hitboxes = f.hitboxes;
            assert!(st.press_scrollbar(370., 213.));
            st.drawer.scroll_drag = None;
            let before = if tab == TabId::Ai { st.ai.input_scroll } else { st.translate.input_scroll };
            assert!(before > 240.);
            assert!(st.route_editor_wheel(370., 150., -1, 3));
            if tab == TabId::Ai {
                assert_eq!(st.ai.manual_scroll_at, Some((3, 5, 3)));
                assert_eq!(st.ai.input_scroll, before - 35.);
            } else {
                assert_eq!(st.translate.input_scroll, before - 35.);
            }
            assert_eq!(st.ai.scroll, 9);
            assert_eq!(st.translate.scroll, 5);
            assert_eq!(st.ai.input.text, "draft");
            assert!(!st.route_editor_wheel(370., 90., 1, 3));
        }
    }

    #[test]
    fn width_zoom_emits_expected_effects() {
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;
        st.drawer.drawer_focused = false;
        assert_eq!(reduce_smart_width_cycle(&mut st), (false, vec![]));
        assert_eq!(st.drawer.width_preset, 0);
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
        assert_eq!(st.drawer.drawer_width, 940);
        reduce_smart_width_adjust(&mut st, i32::MAX);
        assert_eq!(st.drawer.drawer_width, 1400);
        reduce_smart_width_adjust(&mut st, i32::MIN);
        assert_eq!(st.drawer.drawer_width, 360);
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

        let to_grid = reduce(&mut st, AppCommand::Click(ClickAction::AppsSetViewMode(AppsViewMode::Grid)));
        assert_eq!(
            st.apps.view_mode,
            crate::state::apps_state::AppsViewMode::Grid
        );
        assert!(to_grid.contains(&SideEffect::SaveAppConfig));

        let to_list = reduce(&mut st, AppCommand::Click(ClickAction::AppsSetViewMode(AppsViewMode::List)));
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
        st.drawer.active_tab = TabId::Files;
        st.apps.set_view_mode(AppsViewMode::Grid);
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

        st.ai.cli_backend = "agy".into();
        st.ai.agy_models = crate::services::ai_backend::parse_agy_models(
            "foo-medium\tFoo (Medium)\nfoo-high\tFoo (High)",
        );
        let _ = reduce(&mut st, AppCommand::Click(ClickAction::AiToggleSelector(crate::state::ai_state::AiSelector::Model)));
        assert!(st.ai.selector.is_some());
        assert!(!st.ai.effort_menu_open);
        let _ = reduce(&mut st, AppCommand::Click(ClickAction::AiSelectModel(0)));
        assert_eq!(st.ai.model_label(), "Foo");
        assert!(st.ai.selector.is_none());

        let _ = reduce(&mut st, AppCommand::Click(ClickAction::AiToggleEffortMenu));
        assert!(st.ai.effort_menu_open);
        let _ = reduce(&mut st, AppCommand::Click(ClickAction::AiSelectEffort(3)));
        assert!(!st.ai.effort_menu_open);
        assert_eq!(st.ai.resolved_model_id().as_deref(), Some("foo-medium"));
        reduce(&mut st, AppCommand::Click(ClickAction::AiSelectEffort(2)));
        assert_eq!(st.ai.resolved_model_id().as_deref(), Some("foo-high"));
    }

    #[test]
    fn copy_code_block_and_slash_palette_filtering_work() {
        let mut st = mock_domain();
        st.ai.messages.push(ChatMessage {
            meta: None,
            model: None,
            is_user: false,
            content: "Here is code:\n\n```rust\nlet x = 42;\n```".into(),
        });
        st.ai.sync_md_cache();

        let effs = reduce(&mut st, AppCommand::Click(ClickAction::CopyCodeBlock(0, 1)));
        assert_eq!(effs, vec![SideEffect::CopyToClipboard("let x = 42;".into())]);
        assert_eq!(st.drawer.copied_code_block, Some((0, 1)));

        st.ai.input.text = "/rev".into();
        let filtered = st.ai.palette_actions().collect::<Vec<_>>();
        assert_eq!(filtered, vec![ClickAction::AiQuickPrompt(1)]);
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
    fn keyhub_personal_metadata_is_scoped_to_the_selected_tab() {
        use crate::state::keyhub::{Action, Section};
        use neuzot_shell_common::keyhub::credentials::Status;
        let mut st = mock_domain();
        st.hub.stores.personal = Status::Ready(vec![]);
        let select = |section| AppCommand::Click(ClickAction::KeyHub(Action::Section(section)));
        assert_eq!(reduce(&mut st, select(Section::Personal)),
            vec![SideEffect::KeyHub(Action::Refresh, String::new()), SideEffect::Redraw]);
        assert!(!st.hub.available(Action::AddPassword));
        st.hub.pending = None;
        st.hub.stores.details = crate::state::keyhub::Details::Personal(vec![
            neuzot_shell_common::keyhub::credentials::PersonalSummary {
                entry: neuzot_shell_common::keyhub::credentials::Entry {
                    id: 31, revision: 1, kind: "token".into(), name: "Example".into(),
                    account: String::new(), site: String::new(),
                },
                previous: vec![],
            },
        ]);
        assert!(st.hub.available(Action::EditItem(31)));
        assert!(!st.hub.available(Action::DeleteItem(32)));
        reduce(&mut st, select(Section::Browsers));
        assert!(st.hub.stores.personal_items().is_none());
        assert!(!st.hub.available(Action::EditItem(31)));
    }

    #[test]
    fn keyhub_releases_keyboard_before_opening_a_secret_prompt() {
        use crate::state::keyhub::Action;
        use neuzot_shell_common::keyhub::{Provider, credentials::Status};
        let mut st = mock_domain();
        st.hub.section = crate::state::keyhub::Section::Providers;
        st.hub.snapshot.providers.push(Provider { id: "codex".into(), ..Provider::default() });
        st.hub.stores.personal = Status::Ready(vec![]);
        let command = AppCommand::Click(ClickAction::KeyHub(Action::AddKey(0)));
        let effects = reduce(&mut st, command);
        assert_eq!(effects, vec![SideEffect::SetDrawerFocus(false),
            SideEffect::KeyHub(Action::AddKey(0), "codex".into()), SideEffect::Redraw]);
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
    fn cheatsheet_toggle_uses_the_keyboard_tab_and_keeps_the_draft() {
        let mut st = mock_domain();
        st.drawer.surface_mode = SurfaceMode::Drawer;
        st.drawer.active_tab = TabId::Ai;
        st.drawer.menu_open = true;
        st.ai.input.text = "초안".into();
        let effects = reduce(&mut st, AppCommand::CheatsheetToggle);
        assert!(!effects.contains(&SideEffect::CloseDrawer));
        assert!(!st.drawer.menu_open);
        assert_eq!(st.drawer.active_tab, TabId::System);
        assert_eq!(st.kbd.system_tab, SystemSubTab::Keyboard);
        assert_eq!(st.ai.input.text, "초안");
        assert_eq!(reduce(&mut st, AppCommand::CheatsheetToggle), [SideEffect::CloseDrawer]);
        st.drawer.surface_mode = SurfaceMode::None;
        let effects = reduce(&mut st, AppCommand::CheatsheetToggle);
        assert!(effects.contains(&SideEffect::OpenDrawer(Some(TabId::System))));
    }

    #[test]
    fn dismiss_overlays_and_click_auto_close_menus() {
        let mut st = mock_domain();
        st.drawer.menu_open = true;
        st.drawer.info_modal_open = true;
        st.ai.selector = Some(crate::state::ai_state::AiSelector::Model);
        st.ai.effort_menu_open = true;

        let effs = reduce(&mut st, AppCommand::DismissOverlays);
        assert_eq!(effs, vec![SideEffect::Redraw]);
        assert!(!st.drawer.menu_open);
        assert!(!st.drawer.info_modal_open);
        assert!(st.ai.selector.is_none());
        assert!(!st.ai.effort_menu_open);

        // No-op when all overlays are already closed
        assert!(reduce(&mut st, AppCommand::DismissOverlays).is_empty());

        // Clicking an unrelated action closes open menus, while keeping matching menu open
        st.drawer.menu_open = true;
        st.ai.selector = Some(crate::state::ai_state::AiSelector::Model);
        let effs_click = reduce(&mut st, AppCommand::Click(ClickAction::AiToggleSelector(crate::state::ai_state::AiSelector::Model)));
        assert!(effs_click.contains(&SideEffect::Redraw));
        assert!(!st.drawer.menu_open);
        assert!(st.ai.selector.is_none());

        st.drawer.menu_open = true;
        st.ai.effort_menu_open = true;
        let _ = reduce(&mut st, AppCommand::Click(ClickAction::AiToggleEffortMenu));
        assert!(!st.drawer.menu_open);
    }
}
