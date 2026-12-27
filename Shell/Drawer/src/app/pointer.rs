use super::SideEffect;
use crate::state::{
    DomainState,
    pointer::{Action, Editor},
};
use neuzot_proto::{CompSettings, PointerCapabilities, PointerSettings};
use std::process::Command;

pub(super) fn editor_command(editor: Editor) -> Command {
    match editor {
        Editor::MouseButtons => Command::new("/usr/bin/neuzot-mouse-settings"),
        Editor::PingDial => {
            let mut command = Command::new("/usr/bin/neuzot-pingdial");
            command.arg("--settings");
            command
        }
    }
}

pub(super) enum Input {
    Refresh,
    Capabilities(PointerCapabilities),
    Control(Action),
}

pub(super) fn reduce(state: &mut DomainState, input: Input, effects: &mut Vec<SideEffect>) {
    match input {
        Input::Refresh | Input::Control(Action::Refresh) => {
            if !state.kbd.pointer_refreshing {
                state.kbd.pointer_refreshing = true;
                effects.extend([SideEffect::RefreshPointerCapabilities, SideEffect::Redraw]);
            }
        }
        Input::Capabilities(caps) => {
            state.kbd.pointer_caps = caps;
            state.kbd.pointer_refreshing = false;
            effects.push(SideEffect::Redraw);
        }
        Input::Control(action) => {
            if !state.kbd.pointer_refreshing {
                let mut next = state.theme.comp_settings.pointer;
                if action.apply(&mut next, state.kbd.pointer_caps) {
                    effects.push(SideEffect::SavePointerPreferences(next));
                }
            }
        }
    }
}

/// The persistence adapter controls success. Do not publish an uncommitted preference.
pub(super) fn persist<E>(
    current: &mut CompSettings,
    next: PointerSettings,
    save: impl FnOnce(&CompSettings) -> Result<(), E>,
) -> Result<(), E> {
    let mut candidate = current.clone();
    candidate.pointer = next;
    save(&candidate)?;
    current.pointer = next;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_editors_use_only_the_installed_settings_entry_points() {
        let mouse = editor_command(Editor::MouseButtons);
        assert_eq!(mouse.get_program(), "/usr/bin/neuzot-mouse-settings");
        assert_eq!(mouse.get_args().len(), 0);
        let dial = editor_command(Editor::PingDial);
        assert_eq!(dial.get_program(), "/usr/bin/neuzot-pingdial");
        assert!(dial.get_args().eq(["--settings"]));
    }

    #[test]
    fn rejected_write_leaves_drawer_and_fake_repository_at_old_settings() {
        let mut current = CompSettings {
            gap_inner: 11,
            ..CompSettings::default()
        };
        let mut stored = current.clone();
        let next = PointerSettings {
            touchpad_tap: Some(true),
            ..current.pointer
        };
        let error = persist(&mut current, next, |attempt| {
            assert_eq!(attempt.pointer, next);
            assert_eq!(attempt.gap_inner, 11);
            Err("read only")
        });
        assert_eq!(error, Err("read only"));
        assert_eq!(current.pointer, stored.pointer);
        assert_eq!(current.gap_inner, 11);
        assert_eq!(stored.pointer.touchpad_tap, None);

        persist(&mut current, next, |attempt| {
            stored = attempt.clone();
            Ok::<(), &'static str>(())
        })
        .unwrap();
        assert_eq!(current.pointer, next);
        assert_eq!(stored.pointer, next);
        assert_eq!(stored.gap_inner, 11);
    }
}
