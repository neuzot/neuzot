//! Dispatch a browser action in one compositor turn. No global clipboard or
//! delayed input. Keys are fixed XKB codes (Linux evdev code + 8).
use crate::state::NeuzotCompState;
use neuzot_proto::browser::{is_browser, BrowserCommand};
use smithay::{
    backend::input::KeyState,
    input::keyboard::{FilterResult, Keycode},
    utils::{Clock, Monotonic, SERIAL_COUNTER},
};

const CTRL: u32 = 29 + 8;
const ALT: u32 = 56 + 8;
const SHIFT: u32 = 42 + 8;
const L: u32 = 38 + 8;
const ENTER: u32 = 28 + 8;

fn shortcuts(cmd: BrowserCommand) -> &'static [(u32, u32)] {
    match cmd {
        BrowserCommand::OpenTab => &[(CTRL, L), (ALT, ENTER)],
        BrowserCommand::OpenWindow => &[(CTRL, L), (SHIFT, ENTER)],
        BrowserCommand::Next => &[(CTRL, 109 + 8)],
        BrowserCommand::Previous => &[(CTRL, 104 + 8)],
        BrowserCommand::Close => &[(CTRL, 17 + 8)],
        BrowserCommand::Fullscreen => &[],
    }
}

impl NeuzotCompState {
    fn browser_target(&self, id: u64) -> bool {
        !self.locked
            && self.focused_entry().is_some_and(|entry| {
                entry.id == id && is_browser(&self.window_app_id_and_title(&entry.window).0)
            })
            && self.has_client_keyboard_focus()
            && !self.shortcuts_inhibited_for_focused()
    }

    pub fn browser_action(&mut self, target: Option<u64>, cmd: BrowserCommand) -> &'static str {
        let Some(id) = target.or_else(|| self.focused_entry().map(|e| e.id)) else {
            return "blocked";
        };
        if !self.browser_target(id) {
            return "blocked";
        }
        let Some(keyboard) = self.seat.get_keyboard() else {
            return "blocked";
        };
        if keyboard.is_grabbed() {
            return "blocked";
        }
        if !keyboard.pressed_keys().is_empty() {
            return "busy";
        }
        let mods = keyboard.modifier_state();
        if mods.ctrl || mods.alt || mods.shift || mods.logo {
            return "busy";
        }
        if cmd == BrowserCommand::Fullscreen {
            self.toggle_fullscreen();
            return "ok";
        }
        let clock = Clock::<Monotonic>::new();
        for &(modifier, key) in shortcuts(cmd) {
            if !self.browser_target(id) {
                return "blocked";
            }
            use KeyState::{Pressed, Released};
            for (code, state) in [
                (modifier, Pressed),
                (key, Pressed),
                (key, Released),
                (modifier, Released),
            ] {
                keyboard.input::<(), _>(
                    self,
                    Keycode::new(code),
                    state,
                    SERIAL_COUNTER.next_serial(),
                    clock.now().as_millis(),
                    |_, _, _| FilterResult::Forward,
                );
            }
        }
        "ok"
    }

    pub fn browser_binding(&mut self, cmd: BrowserCommand) {
        let Some(id) = self.focused_entry().map(|e| e.id) else {
            return;
        };
        if self.browser_action(Some(id), cmd) == "busy" {
            self.pending_browser = Some((id, cmd, std::time::Instant::now()));
        }
    }

    pub fn finish_browser_binding(&mut self, state: KeyState) {
        let Some((id, cmd, start)) = self.pending_browser.take() else {
            return;
        };
        if state == KeyState::Released
            && start.elapsed() < std::time::Duration::from_secs(2)
            && self.browser_action(Some(id), cmd) == "busy"
        {
            self.pending_browser = Some((id, cmd, start));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn address_actions_never_paste_or_send_plain_enter() {
        for cmd in BrowserCommand::ALL {
            for &(modifier, key) in shortcuts(cmd) {
                assert_ne!(key, 47 + 8);
                if key == ENTER {
                    assert!(matches!(modifier, ALT | SHIFT));
                }
            }
        }
        assert_eq!(
            shortcuts(BrowserCommand::OpenTab),
            &[(CTRL, L), (ALT, ENTER)]
        );
        assert_eq!(
            shortcuts(BrowserCommand::OpenWindow),
            &[(CTRL, L), (SHIFT, ENTER)]
        );
    }
}
