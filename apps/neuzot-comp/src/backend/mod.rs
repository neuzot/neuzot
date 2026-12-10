pub mod drm;
pub mod winit;

use smithay::{
    backend::input::{Axis, AxisSource, InputBackend, KeyState, PointerAxisEvent},
    input::{
        keyboard::{FilterResult, Keysym, KeysymHandle, ModifiersState},
        pointer::{AxisFrame, PointerHandle},
    },
};

use crate::{layout::LayoutMode, state::NeuzotCompState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    Auto,
    Winit,
    Drm,
}

impl BackendKind {
    pub fn from_arg(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Self::Auto),
            "winit" | "nested" => Some(Self::Winit),
            "drm" | "kms" | "tty" => Some(Self::Drm),
            _ => None,
        }
    }

    /// Resolves `Auto` to `Winit` when inside an existing Wayland/X11 session,
    /// or `Drm` on a bare-metal TTY / `greetd` / QEMU VM console.
    pub fn resolve(self) -> Self {
        match self {
            Self::Auto => {
                let has_wayland = std::env::var_os("WAYLAND_DISPLAY")
                    .is_some_and(|v| !v.is_empty());
                let has_x11 = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
                if has_wayland || has_x11 {
                    Self::Winit
                } else {
                    Self::Drm
                }
            }
            other => other,
        }
    }
}

pub struct RunOptions {
    pub backend: BackendKind,
    pub spawn_kitty: bool,
    pub layout: Option<LayoutMode>,
}

#[derive(Debug, Clone, Copy)]
pub enum CompAction {
    SpawnTerminal,
    CloseFocused,
    CycleLayout,
    FocusPrev,
    FocusNext,
    SwitchWorkspace(usize),
    MoveToWorkspace(usize),
    ReloadConfig,
    SwitchVt(i32),
    Exit,
}

/// Shared keyboard shortcut filter for both `winit` (nested) and `drm` (bare-metal).
pub fn filter_key_action(
    locked: bool,
    key_state: KeyState,
    modifiers: &ModifiersState,
    handle: &KeysymHandle<'_>,
) -> FilterResult<CompAction> {
    if locked || key_state != KeyState::Pressed {
        return FilterResult::Forward;
    }

    let sym = handle.modified_sym();

    // Bare-metal VT switching: Ctrl + Alt + F1..F12
    if modifiers.ctrl && modifiers.alt {
        let vt = match sym {
            Keysym::XF86_Switch_VT_1 | Keysym::F1 => Some(1),
            Keysym::XF86_Switch_VT_2 | Keysym::F2 => Some(2),
            Keysym::XF86_Switch_VT_3 | Keysym::F3 => Some(3),
            Keysym::XF86_Switch_VT_4 | Keysym::F4 => Some(4),
            Keysym::XF86_Switch_VT_5 | Keysym::F5 => Some(5),
            Keysym::XF86_Switch_VT_6 | Keysym::F6 => Some(6),
            Keysym::XF86_Switch_VT_7 | Keysym::F7 => Some(7),
            Keysym::XF86_Switch_VT_8 | Keysym::F8 => Some(8),
            Keysym::XF86_Switch_VT_9 | Keysym::F9 => Some(9),
            Keysym::XF86_Switch_VT_10 | Keysym::F10 => Some(10),
            Keysym::XF86_Switch_VT_11 | Keysym::F11 => Some(11),
            Keysym::XF86_Switch_VT_12 | Keysym::F12 => Some(12),
            _ => None,
        };
        if let Some(vt_num) = vt {
            return FilterResult::Intercept(CompAction::SwitchVt(vt_num));
        }
    }

    if modifiers.logo {
        match sym {
            Keysym::t | Keysym::T | Keysym::Return => {
                return FilterResult::Intercept(CompAction::SpawnTerminal);
            }
            Keysym::q | Keysym::Q => {
                return FilterResult::Intercept(CompAction::CloseFocused);
            }
            Keysym::space => {
                return FilterResult::Intercept(CompAction::CycleLayout);
            }
            Keysym::j | Keysym::J => {
                return FilterResult::Intercept(CompAction::FocusPrev);
            }
            Keysym::l | Keysym::L | Keysym::Tab => {
                return FilterResult::Intercept(CompAction::FocusNext);
            }
            Keysym::r | Keysym::R => {
                return FilterResult::Intercept(CompAction::ReloadConfig);
            }
            Keysym::E if modifiers.shift => {
                return FilterResult::Intercept(CompAction::Exit);
            }
            other => {
                let ws_idx = match other {
                    Keysym::_1 | Keysym::exclam => Some(0),
                    Keysym::_2 | Keysym::at => Some(1),
                    Keysym::_3 | Keysym::numbersign => Some(2),
                    Keysym::_4 | Keysym::dollar => Some(3),
                    Keysym::_5 | Keysym::percent => Some(4),
                    Keysym::_6 | Keysym::asciicircum => Some(5),
                    Keysym::_7 | Keysym::ampersand => Some(6),
                    Keysym::_8 | Keysym::asterisk => Some(7),
                    Keysym::_9 | Keysym::parenleft => Some(8),
                    _ => None,
                };
                if let Some(ws) = ws_idx {
                    if modifiers.shift {
                        return FilterResult::Intercept(CompAction::MoveToWorkspace(ws));
                    } else {
                        return FilterResult::Intercept(CompAction::SwitchWorkspace(ws));
                    }
                }
            }
        }
    }

    FilterResult::Forward
}

pub fn apply_comp_action(action: CompAction, state: &mut NeuzotCompState) {
    match action {
        CompAction::SpawnTerminal => state.spawn_terminal(),
        CompAction::CloseFocused => state.close_focused(),
        CompAction::CycleLayout => state.cycle_layout(),
        CompAction::FocusPrev => state.focus_delta(-1),
        CompAction::FocusNext => state.focus_delta(1),
        CompAction::SwitchWorkspace(ws) => state.switch_workspace(ws),
        CompAction::MoveToWorkspace(ws) => state.move_focused_to_workspace(ws),
        CompAction::ReloadConfig => state.reload_settings(),
        CompAction::SwitchVt(_) => {} // handled directly by DRM backend
        CompAction::Exit => state.should_exit = true,
    }
}

/// Forwards mouse wheel & touchpad scroll (`PointerAxis`) to the focused pointer surface.
pub fn handle_pointer_axis<B: InputBackend, E: PointerAxisEvent<B>>(
    pointer: &PointerHandle<NeuzotCompState>,
    state: &mut NeuzotCompState,
    event: &E,
) {
    let horizontal_amount = event
        .amount(Axis::Horizontal)
        .unwrap_or_else(|| event.amount_v120(Axis::Horizontal).unwrap_or(0.0) * 15.0 / 120.0);
    let vertical_amount = event
        .amount(Axis::Vertical)
        .unwrap_or_else(|| event.amount_v120(Axis::Vertical).unwrap_or(0.0) * 15.0 / 120.0);

    let horizontal_v120 = event.amount_v120(Axis::Horizontal);
    let vertical_v120 = event.amount_v120(Axis::Vertical);

    let mut frame = AxisFrame::new(event.time_msec()).source(event.source());
    if horizontal_amount != 0.0 {
        frame = frame
            .value(Axis::Horizontal, horizontal_amount)
            .relative_direction(Axis::Horizontal, event.relative_direction(Axis::Horizontal));
        if let Some(discrete) = horizontal_v120 {
            frame = frame.v120(Axis::Horizontal, discrete as i32);
        }
    } else if event.source() == AxisSource::Finger {
        frame = frame.stop(Axis::Horizontal);
    }

    if vertical_amount != 0.0 {
        frame = frame
            .value(Axis::Vertical, vertical_amount)
            .relative_direction(Axis::Vertical, event.relative_direction(Axis::Vertical));
        if let Some(discrete) = vertical_v120 {
            frame = frame.v120(Axis::Vertical, discrete as i32);
        }
    } else if event.source() == AxisSource::Finger {
        frame = frame.stop(Axis::Vertical);
    }

    pointer.axis(state, frame);
    pointer.frame(state);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_backend_args() {
        assert_eq!(BackendKind::from_arg("auto"), Some(BackendKind::Auto));
        assert_eq!(BackendKind::from_arg("winit"), Some(BackendKind::Winit));
        assert_eq!(BackendKind::from_arg("nested"), Some(BackendKind::Winit));
        assert_eq!(BackendKind::from_arg("drm"), Some(BackendKind::Drm));
        assert_eq!(BackendKind::from_arg("kms"), Some(BackendKind::Drm));
        assert_eq!(BackendKind::from_arg("unknown"), None);
    }
}
