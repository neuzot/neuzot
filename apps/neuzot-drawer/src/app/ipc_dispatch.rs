use crate::AppState;
use crate::app::{AppCommand, reducer};
use crate::ipc::IpcCommand;
use crate::osd::VolumeAction;
use crate::services::wm_adapter::{
    AutoWmAdapter, DrawerFocusState, SmartFocusAction, WmAdapter, plan_smart_focus,
};
use crate::theme::ThemeMode;

/// Routes incoming Unix-socket IPC commands into pure reducer queries/commands and effects.
pub(crate) fn dispatch_ipc(state: &mut AppState, cmd: IpcCommand) {
    match cmd {
        IpcCommand::GestureTarget(at, reply_tx) => {
            let mode = reducer::query_drawer_state(&state.domain);
            let target = state.runtime.wl.drawer_pointer.target(at, mode);
            let _ = reply_tx.send(target);
        }
        IpcCommand::LocusState(reply_tx) => {
            let surface = &state.runtime.locus_surface;
            let status = if !state.domain.locus.is_open || surface.pending_close {
                "closed"
            } else if surface.configured && !surface.hitboxes.is_empty() {
                "open"
            } else {
                "opening"
            };
            let _ = reply_tx.send(status);
        }
        IpcCommand::TextPty(read, reply) => {
            use smithay_client_toolkit::{shell::WaylandSurface, reexports::client::Proxy};
            let result = if !state.is_term_cli_active() || state.domain.locus.is_open {
                serde_json::Value::Null
            } else if let Some((a,b)) = state.domain.kbd.normalized_term_sel()
                && let Some(layer) = &state.runtime.wl.layer_surface
                && let Some(epoch) = state.runtime.term_pty.input_epoch()
            {
                let id = layer.wl_surface().id().protocol_id();
                serde_json::json!({
                    "window":id, "epoch":epoch, "serial":state.domain.kbd.term_revision,
                    "text":read.then(||state.domain.kbd.term_snapshot.extract_selection(a,b))
                })
            } else {
                serde_json::Value::Bool(false)
            };
            let _ = reply.send(result.to_string());
        }
        IpcCommand::DrawerState(reply_tx) => {
            let status = reducer::query_drawer_state(&state.domain);
            let _ = reply_tx.send(status);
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
                    state.dispatch(AppCommand::DrawerSetFocus(false));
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
        // Releasing keyboard exclusivity restores the compositor's selected client.
        IpcCommand::DrawerSmartToggle => state.dispatch(AppCommand::DrawerSmartToggle),
        IpcCommand::DrawerOpen => state.dispatch(AppCommand::DrawerOpen),
        IpcCommand::DrawerClose => state.dispatch(AppCommand::DrawerClose),
        IpcCommand::DrawerUnfocus => {
            state.dispatch(AppCommand::DrawerSetFocus(false));
        }
        IpcCommand::DrawerFocus => state.dispatch(AppCommand::DrawerSetFocus(true)),
        IpcCommand::OpenTab(tab) => state.dispatch(AppCommand::OpenTab(tab)),
        IpcCommand::OpenDashboard => {
            if state.domain.drawer.surface_mode != crate::state::drawer::SurfaceMode::Drawer {
                state.dispatch(AppCommand::DrawerOpen);
            }
            state.dispatch(AppCommand::Click(crate::ui::ClickAction::OpenDashboard));
        }
        IpcCommand::OpenApps => state.dispatch(AppCommand::OpenApps),
        IpcCommand::OpenSystemKeyboard => state.dispatch(AppCommand::OpenSystemKeyboard),
        IpcCommand::CycleTab { reverse } => state.dispatch(AppCommand::CycleTab { reverse }),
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
        IpcCommand::Quit(reply) => {
            state.dispatch(AppCommand::Quit);
            let _ = reply.send(state.domain.drawer.should_quit);
        }
    }
}
