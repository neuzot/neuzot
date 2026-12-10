pub mod drm;
pub mod winit;

use smithay::{
    backend::input::{Axis, AxisSource, ButtonState, InputBackend, KeyState, PointerAxisEvent},
    input::{
        keyboard::{FilterResult, Keysym, KeysymHandle, ModifiersState},
        pointer::{AxisFrame, PointerHandle},
    },
    utils::Serial,
};

use crate::{
    config::KeyBinding,
    ipc::{execute_ipc_command, IpcCommand},
    layout::{FocusDirection, LayoutMode},
    state::{NeuzotCompState, ResizeEdges},
};

pub const BTN_LEFT: u32 = 0x110;
pub const BTN_RIGHT: u32 = 0x111;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompAction {
    Ipc(IpcCommand),
    SwitchVt(i32),
}

fn keysym_matches(binding_key: Keysym, handle: &KeysymHandle<'_>) -> bool {
    let mod_sym = handle.modified_sym();
    if mod_sym == binding_key {
        return true;
    }
    if handle.raw_syms().contains(&binding_key) {
        return true;
    }
    // Case-insensitive ASCII letter fallback (e.g. Shift+e -> E vs e).
    let raw_b = binding_key.raw();
    let raw_m = mod_sym.raw();
    if (0x41..=0x5a).contains(&raw_b) && raw_b + 0x20 == raw_m {
        return true;
    }
    if (0x61..=0x7a).contains(&raw_b) && raw_b - 0x20 == raw_m {
        return true;
    }
    false
}

/// Shared keyboard shortcut filter for both `winit` (nested) and `drm` (bare-metal).
pub fn filter_key_action(
    locked: bool,
    shortcuts_inhibited: bool,
    key_state: KeyState,
    modifiers: &ModifiersState,
    handle: &KeysymHandle<'_>,
    user_bindings: &[KeyBinding],
) -> FilterResult<CompAction> {
    if locked || key_state != KeyState::Pressed {
        return FilterResult::Forward;
    }

    let sym = handle.modified_sym();

    // Bare-metal VT switching: Ctrl + Alt + F1..F12 (always allowed even when shortcuts are inhibited)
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

    // Respect zwp_keyboard_shortcuts_inhibit_v1 (e.g. QEMU/VM/remote desktop).
    if shortcuts_inhibited {
        return FilterResult::Forward;
    }

    // 1. Check user-configured bindings from ~/.config/neuzot/keybinds.json (SSOT).
    if !user_bindings.is_empty() {
        for binding in user_bindings {
            if binding.mods.matches(modifiers) && keysym_matches(binding.key, handle) {
                return FilterResult::Intercept(CompAction::Ipc(binding.action.clone()));
            }
        }
        // Emergency quit escape hatch even when keybinds.json is loaded.
        if modifiers.logo && modifiers.shift && matches!(sym, Keysym::e | Keysym::E) {
            return FilterResult::Intercept(CompAction::Ipc(IpcCommand::Quit));
        }
        return FilterResult::Forward;
    }

    // 2. Built-in fallback defaults (used ONLY when keybinds.json is missing/empty).
    if modifiers.logo {
        match sym {
            Keysym::t | Keysym::T | Keysym::Return => {
                return FilterResult::Intercept(CompAction::Ipc(IpcCommand::SpawnTerminal));
            }
            Keysym::q | Keysym::Q => {
                return FilterResult::Intercept(CompAction::Ipc(IpcCommand::CloseFocused));
            }
            Keysym::f | Keysym::F => {
                return FilterResult::Intercept(CompAction::Ipc(IpcCommand::ToggleFullscreen));
            }
            Keysym::space if modifiers.shift => {
                return FilterResult::Intercept(CompAction::Ipc(IpcCommand::ToggleFloating));
            }
            Keysym::space => {
                return FilterResult::Intercept(CompAction::Ipc(IpcCommand::CycleLayout));
            }
            Keysym::h | Keysym::H => {
                return FilterResult::Intercept(CompAction::Ipc(IpcCommand::FocusDir(
                    FocusDirection::Left,
                )));
            }
            Keysym::j | Keysym::J => {
                return FilterResult::Intercept(CompAction::Ipc(IpcCommand::FocusDir(
                    FocusDirection::Down,
                )));
            }
            Keysym::k | Keysym::K => {
                return FilterResult::Intercept(CompAction::Ipc(IpcCommand::FocusDir(
                    FocusDirection::Up,
                )));
            }
            Keysym::l | Keysym::L => {
                return FilterResult::Intercept(CompAction::Ipc(IpcCommand::FocusDir(
                    FocusDirection::Right,
                )));
            }
            Keysym::Tab => {
                let delta = if modifiers.shift { -1 } else { 1 };
                return FilterResult::Intercept(CompAction::Ipc(IpcCommand::FocusDelta(delta)));
            }
            Keysym::r | Keysym::R => {
                return FilterResult::Intercept(CompAction::Ipc(IpcCommand::Reload));
            }
            Keysym::e | Keysym::E if modifiers.shift => {
                return FilterResult::Intercept(CompAction::Ipc(IpcCommand::Quit));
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
                        return FilterResult::Intercept(CompAction::Ipc(
                            IpcCommand::MoveToWorkspace(ws),
                        ));
                    } else {
                        return FilterResult::Intercept(CompAction::Ipc(
                            IpcCommand::SwitchWorkspace(ws),
                        ));
                    }
                }
            }
        }
    }

    FilterResult::Forward
}

pub fn apply_comp_action(action: CompAction, state: &mut NeuzotCompState) {
    match action {
        CompAction::Ipc(cmd) => {
            let _ = execute_ipc_command(cmd, state);
        }
        CompAction::SwitchVt(_) => {} // handled directly by DRM backend
    }
}

/// Handles `Super + Left-click` (interactive move) and `Super + Right-click` (interactive resize),
/// plus ending an active grab on button release. Returns `true` if the button event was consumed.
pub fn handle_pointer_button_grab(
    state: &mut NeuzotCompState,
    button: u32,
    btn_state: ButtonState,
    super_pressed: bool,
    serial: Serial,
) -> bool {
    if btn_state == ButtonState::Released && state.active_grab.is_some() {
        return state.end_interactive_grab();
    }

    if state.locked || btn_state != ButtonState::Pressed || !super_pressed {
        return false;
    }

    if button != BTN_LEFT && button != BTN_RIGHT {
        return false;
    }

    let pos = state.pointer_location;
    state.focus_surface_at(pos, serial);
    let Some(win_id) = state.window_id_under(pos) else {
        return false;
    };

    if button == BTN_LEFT {
        state.begin_interactive_move(win_id);
        true
    } else {
        let edges = state
            .active_windows()
            .iter()
            .find(|e| e.id == win_id)
            .map(|e| {
                let geo = state
                    .space
                    .element_geometry(&e.window)
                    .unwrap_or(e.last_geo);
                let mid_x = geo.loc.x as f64 + geo.size.w as f64 / 2.0;
                let mid_y = geo.loc.y as f64 + geo.size.h as f64 / 2.0;
                ResizeEdges {
                    left: pos.x < mid_x,
                    right: pos.x >= mid_x,
                    top: pos.y < mid_y,
                    bottom: pos.y >= mid_y,
                }
            })
            .unwrap_or(ResizeEdges {
                right: true,
                bottom: true,
                ..Default::default()
            });
        state.begin_interactive_resize(win_id, edges);
        true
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
