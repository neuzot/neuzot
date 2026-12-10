use crate::AppState;
use crate::app::{AppCommand, reducer};
use crate::ipc::IpcCommand;
use crate::osd::VolumeAction;
use crate::services::wm_adapter::{
    AutoWmAdapter, DrawerFocusState, SmartFocusAction, WmAdapter, plan_smart_focus,
};
use crate::state::TabId;
use crate::theme::ThemeMode;

/// Routes incoming Unix-socket IPC commands into pure reducer queries/commands and effects.
pub(crate) fn dispatch_ipc(state: &mut AppState, cmd: IpcCommand) {
    match cmd {
        IpcCommand::DrawerState(reply_tx) => {
            let _ = reply_tx.send(reducer::query_drawer_state(&state.domain));
        }
        IpcCommand::DrawerSide(reply_tx) => {
            let _ = reply_tx.send(state.domain.drawer.side.as_str());
        }
        IpcCommand::SmartFocus(dir, reply_tx) => {
            let wm = AutoWmAdapter;
            let drawer_state = DrawerFocusState::from_drawer(
                state.domain.drawer.surface_mode,
                state.domain.drawer.drawer_focused,
            );
            match plan_smart_focus(&wm, drawer_state, state.domain.drawer.side, dir) {
                SmartFocusAction::NoOp => {}
                SmartFocusAction::FocusDrawer => {
                    state.dispatch(AppCommand::DrawerSetFocus(true));
                }
                SmartFocusAction::UnfocusDrawerAndFocusClient(client_id) => {
                    if !state.runtime.tr_popup.is_open() {
                        state.dispatch(AppCommand::DrawerSetFocus(false));
                    }
                    if let Some(id) = client_id {
                        wm.focus_client(id);
                    }
                }
                SmartFocusAction::FocusDir(d) => wm.focus_dir(d),
            }
            let _ = reply_tx.send(());
        }
        IpcCommand::DrawerToggleSide => state.dispatch(AppCommand::DrawerToggleSide),
        IpcCommand::DrawerSetSide(side) => state.dispatch(AppCommand::DrawerSetSide(side)),
        IpcCommand::SmartClose(reply_tx) => {
            let (handled, effects) = reducer::reduce_smart_close(&mut state.domain);
            state.execute_effects(effects);
            let _ = reply_tx.send(handled);
        }
        IpcCommand::SmartWidthCycle(reply_tx) => {
            let (handled, effects) = reducer::reduce_smart_width_cycle(&mut state.domain);
            state.execute_effects(effects);
            let _ = reply_tx.send(handled);
        }
        IpcCommand::SmartWidthAdjust(delta, reply_tx) => {
            let (handled, effects) = reducer::reduce_smart_width_adjust(&mut state.domain, delta);
            state.execute_effects(effects);
            let _ = reply_tx.send(handled);
        }
        IpcCommand::DrawerToggle => state.dispatch(AppCommand::DrawerToggle),
        IpcCommand::DrawerSmartToggle => state.dispatch(AppCommand::DrawerSmartToggle),
        IpcCommand::DrawerOpen => state.dispatch(AppCommand::DrawerOpen),
        IpcCommand::DrawerClose => state.dispatch(AppCommand::DrawerClose),
        IpcCommand::DrawerUnfocus => {
            if !state.runtime.tr_popup.is_open() {
                state.dispatch(AppCommand::DrawerSetFocus(false));
            }
        }
        IpcCommand::DrawerFocus => state.dispatch(AppCommand::DrawerSetFocus(true)),
        IpcCommand::OpenTab(idx) => state.dispatch(AppCommand::OpenTab(TabId::from_index(idx))),
        IpcCommand::OpenSystemKeyboard => state.dispatch(AppCommand::OpenSystemKeyboard),
        IpcCommand::CycleTab { reverse } => state.dispatch(AppCommand::CycleTab { reverse }),
        IpcCommand::TranslatePopup => state.dispatch(AppCommand::TranslatePopupTrigger),
        IpcCommand::TranslatePopupClose => state.dispatch(AppCommand::TranslatePopupClose),
        IpcCommand::CheatsheetToggle => state.dispatch(AppCommand::CheatsheetToggle),
        IpcCommand::LocusToggle => state.dispatch(AppCommand::LocusToggle),
        IpcCommand::LocusOpen => state.dispatch(AppCommand::LocusOpen),
        IpcCommand::LocusClose => state.dispatch(AppCommand::LocusClose),
        IpcCommand::ControlToggle(sec) => state.dispatch(AppCommand::ControlToggle(sec)),
        IpcCommand::ControlOpen(sec) => state.dispatch(AppCommand::ControlOpen(sec)),
        IpcCommand::ControlClose => state.dispatch(AppCommand::ControlClose),
        IpcCommand::ZoomIn => state.dispatch(AppCommand::ZoomDelta(1.0)),
        IpcCommand::ZoomOut => state.dispatch(AppCommand::ZoomDelta(-1.0)),
        IpcCommand::ZoomReset => state.dispatch(AppCommand::ZoomReset),
        IpcCommand::WideToggle => state.dispatch(AppCommand::CycleWidthPreset),
        IpcCommand::ThemeToggle => state.dispatch(AppCommand::ToggleThemeMode),
        IpcCommand::ThemeDefault => state.dispatch(AppCommand::SetThemeMode(ThemeMode::Default)),
        IpcCommand::ThemeDark => state.dispatch(AppCommand::SetThemeMode(ThemeMode::Dark)),
        IpcCommand::ThemeLight => state.dispatch(AppCommand::SetThemeMode(ThemeMode::Light)),
        IpcCommand::VolumeUp => state.dispatch(AppCommand::Volume(VolumeAction::Up)),
        IpcCommand::VolumeDown => state.dispatch(AppCommand::Volume(VolumeAction::Down)),
        IpcCommand::VolumeMute => state.dispatch(AppCommand::Volume(VolumeAction::Mute)),
        IpcCommand::VolumeMicMute => state.dispatch(AppCommand::Volume(VolumeAction::MicMute)),
        IpcCommand::VolumeShow => state.dispatch(AppCommand::Volume(VolumeAction::Show)),
        IpcCommand::Toast(msg) => state.dispatch(AppCommand::Toast(msg)),
        IpcCommand::Quit => state.dispatch(AppCommand::Quit),
    }
}
