use std::time::{Duration, Instant};

use evdev::Key;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChordAction {
    /// Emit a single key press (`value = 1`) or release (`value = 0`).
    KeyEvent(Key, i32),
    /// Emit a tap (press + release) of a single key/button.
    TapKey(Key),
    /// Emit a key chord (press in order, release in reverse).
    KeyCombo(Vec<Key>),
}

/// Pure state machine for mouse side buttons (`BTN_SIDE` / `BTN_EXTRA`):
///
/// - `BTN_SIDE` (Back) + `BTN_RIGHT` -> Copy (`Ctrl+C`)
/// - `BTN_SIDE` (Back) + `BTN_LEFT`  -> Paste (`Ctrl+V`)
/// - `BTN_SIDE` (Back) + wheel / hold (>=300ms) -> `Super_L` held
/// - `BTN_SIDE` (Back) alone tap (<300ms) -> `BTN_SIDE` tap
/// - `BTN_EXTRA` (Forward) + `BTN_LEFT`  -> `Enter`
/// - `BTN_EXTRA` (Forward) + `BTN_RIGHT` -> `Esc`
/// - `BTN_EXTRA` (Forward) alone tap -> `BTN_EXTRA` tap
#[derive(Debug, Default)]
pub struct SideChordMachine {
    side_down_at: Option<Instant>,
    side_super_active: bool,
    side_chord_used: bool,

    extra_down: bool,
    extra_chord_used: bool,

    swallow_left_up: bool,
    swallow_right_up: bool,
}

impl SideChordMachine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_modifier_held(&self) -> bool {
        self.side_down_at.is_some() || self.extra_down
    }

    pub fn on_side_button(&mut self, value: i32, now: Instant) -> Vec<ChordAction> {
        let mut out = Vec::new();
        if value == 1 {
            if self.side_down_at.is_none() {
                self.side_down_at = Some(now);
                self.side_super_active = false;
                self.side_chord_used = false;
            }
        } else if value == 0 && self.side_down_at.is_some() {
            let down_at = self.side_down_at.take().unwrap();
            if self.side_super_active {
                self.side_super_active = false;
                out.push(ChordAction::KeyEvent(Key::KEY_LEFTMETA, 0));
            } else if !self.side_chord_used
                && now.duration_since(down_at)
                    < Duration::from_millis(crate::settings::current().side_ms)
            {
                out.push(ChordAction::TapKey(Key::BTN_SIDE));
            }
            self.side_chord_used = false;
        }
        out
    }

    pub fn on_extra_button(&mut self, value: i32) -> Vec<ChordAction> {
        let mut out = Vec::new();
        if value == 1 {
            if !self.extra_down {
                self.extra_down = true;
                self.extra_chord_used = false;
            }
        } else if value == 0 && self.extra_down {
            self.extra_down = false;
            if !self.extra_chord_used {
                out.push(ChordAction::TapKey(Key::BTN_EXTRA));
            }
            self.extra_chord_used = false;
        }
        out
    }

    /// Returns `Some(actions)` if the left button event was consumed by a chord
    /// (including matching release), or `None` if it should pass through normally.
    pub fn on_left_button(&mut self, value: i32) -> Option<Vec<ChordAction>> {
        if value == 0 && self.swallow_left_up {
            self.swallow_left_up = false;
            return Some(Vec::new());
        }
        if value == 1 {
            if self.side_down_at.is_some() {
                let mut out = Vec::new();
                if self.side_super_active {
                    self.side_super_active = false;
                    out.push(ChordAction::KeyEvent(Key::KEY_LEFTMETA, 0));
                }
                self.side_chord_used = true;
                self.swallow_left_up = true;
                out.push(ChordAction::KeyCombo(vec![Key::KEY_LEFTCTRL, Key::KEY_V]));
                return Some(out);
            }
            if self.extra_down {
                self.extra_chord_used = true;
                self.swallow_left_up = true;
                return Some(vec![ChordAction::TapKey(Key::KEY_ENTER)]);
            }
        } else if value == 2 && (self.swallow_left_up || self.is_modifier_held()) {
            return Some(Vec::new());
        }
        None
    }

    /// Returns `Some(actions)` if the right button event was consumed by a chord
    /// (including matching release), or `None` if it should continue to GestureMachine.
    pub fn on_right_button(&mut self, value: i32) -> Option<Vec<ChordAction>> {
        if value == 0 && self.swallow_right_up {
            self.swallow_right_up = false;
            return Some(Vec::new());
        }
        if value == 1 {
            if self.side_down_at.is_some() {
                let mut out = Vec::new();
                if self.side_super_active {
                    self.side_super_active = false;
                    out.push(ChordAction::KeyEvent(Key::KEY_LEFTMETA, 0));
                }
                self.side_chord_used = true;
                self.swallow_right_up = true;
                out.push(ChordAction::KeyCombo(vec![Key::KEY_LEFTCTRL, Key::KEY_C]));
                return Some(out);
            }
            if self.extra_down {
                self.extra_chord_used = true;
                self.swallow_right_up = true;
                return Some(vec![ChordAction::TapKey(Key::KEY_ESC)]);
            }
        } else if value == 2 && (self.swallow_right_up || self.is_modifier_held()) {
            return Some(Vec::new());
        }
        None
    }

    /// Wheel scroll while holding `BTN_SIDE` immediately engages `Super_L` so
    /// MangoWC `axisbind=SUPER,UP/DOWN` workspace switching works with zero delay.
    pub fn on_wheel(&mut self) -> Vec<ChordAction> {
        let mut out = Vec::new();
        if self.side_down_at.is_some() && !self.side_super_active && !self.side_chord_used {
            self.side_super_active = true;
            out.push(ChordAction::KeyEvent(Key::KEY_LEFTMETA, 1));
        }
        out
    }

    /// Periodic tick to promote a held `BTN_SIDE` into `Super_L` after threshold.
    pub fn on_tick(&mut self, now: Instant) -> Vec<ChordAction> {
        let mut out = Vec::new();
        if let Some(down_at) = self.side_down_at
            && !self.side_super_active
            && !self.side_chord_used
            && now.duration_since(down_at)
                >= Duration::from_millis(crate::settings::current().side_ms)
        {
            self.side_super_active = true;
            out.push(ChordAction::KeyEvent(Key::KEY_LEFTMETA, 1));
        }
        out
    }

    /// Release any held virtual modifier cleanly on shutdown.
    pub fn release_all(&mut self) -> Vec<ChordAction> {
        let mut out = Vec::new();
        if self.side_super_active {
            self.side_super_active = false;
            out.push(ChordAction::KeyEvent(Key::KEY_LEFTMETA, 0));
        }
        self.side_down_at = None;
        self.side_chord_used = false;
        self.extra_down = false;
        self.extra_chord_used = false;
        self.swallow_left_up = false;
        self.swallow_right_up = false;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_plus_right_copies_and_swallows_releases() {
        let mut m = SideChordMachine::new();
        let t0 = Instant::now();
        assert!(m.on_side_button(1, t0).is_empty());

        let actions = m.on_right_button(1).expect("right down consumed");
        assert_eq!(
            actions,
            vec![ChordAction::KeyCombo(vec![Key::KEY_LEFTCTRL, Key::KEY_C])]
        );

        // Side released before right: no BTN_SIDE tap, and right up still swallowed.
        assert!(
            m.on_side_button(0, t0 + Duration::from_millis(50))
                .is_empty()
        );
        assert_eq!(m.on_right_button(0), Some(Vec::new()));
        // Subsequent normal right click passes through.
        assert_eq!(m.on_right_button(1), None);
    }

    #[test]
    fn side_plus_left_pastes_even_after_super_hold_engaged() {
        let mut m = SideChordMachine::new();
        let t0 = Instant::now();
        assert!(m.on_side_button(1, t0).is_empty());
        assert_eq!(
            m.on_tick(t0 + Duration::from_millis(350)),
            vec![ChordAction::KeyEvent(Key::KEY_LEFTMETA, 1)]
        );

        let actions = m.on_left_button(1).expect("left down consumed");
        assert_eq!(
            actions,
            vec![
                ChordAction::KeyEvent(Key::KEY_LEFTMETA, 0),
                ChordAction::KeyCombo(vec![Key::KEY_LEFTCTRL, Key::KEY_V]),
            ]
        );
        assert_eq!(m.on_left_button(0), Some(Vec::new()));
        assert!(
            m.on_side_button(0, t0 + Duration::from_millis(400))
                .is_empty()
        );
    }

    #[test]
    fn side_alone_tap_emits_btn_side_and_hold_emits_super() {
        let mut m = SideChordMachine::new();
        let t0 = Instant::now();
        assert!(m.on_side_button(1, t0).is_empty());
        assert_eq!(
            m.on_side_button(0, t0 + Duration::from_millis(120)),
            vec![ChordAction::TapKey(Key::BTN_SIDE)]
        );

        let t1 = t0 + Duration::from_secs(1);
        assert!(m.on_side_button(1, t1).is_empty());
        assert_eq!(
            m.on_tick(t1 + Duration::from_millis(310)),
            vec![ChordAction::KeyEvent(Key::KEY_LEFTMETA, 1)]
        );
        assert_eq!(
            m.on_side_button(0, t1 + Duration::from_millis(500)),
            vec![ChordAction::KeyEvent(Key::KEY_LEFTMETA, 0)]
        );
    }

    #[test]
    fn extra_plus_left_enter_and_extra_plus_right_esc_and_alone_tap() {
        let mut m = SideChordMachine::new();
        assert!(m.on_extra_button(1).is_empty());
        assert_eq!(
            m.on_left_button(1),
            Some(vec![ChordAction::TapKey(Key::KEY_ENTER)])
        );
        assert_eq!(m.on_left_button(0), Some(Vec::new()));
        assert!(m.on_extra_button(0).is_empty());

        assert!(m.on_extra_button(1).is_empty());
        assert_eq!(
            m.on_right_button(1),
            Some(vec![ChordAction::TapKey(Key::KEY_ESC)])
        );
        assert_eq!(m.on_right_button(0), Some(Vec::new()));
        assert!(m.on_extra_button(0).is_empty());

        // Alone tap
        assert!(m.on_extra_button(1).is_empty());
        assert_eq!(
            m.on_extra_button(0),
            vec![ChordAction::TapKey(Key::BTN_EXTRA)]
        );
    }

    #[test]
    fn side_plus_wheel_engages_super_immediately() {
        let mut m = SideChordMachine::new();
        let t0 = Instant::now();
        assert!(m.on_side_button(1, t0).is_empty());
        assert_eq!(
            m.on_wheel(),
            vec![ChordAction::KeyEvent(Key::KEY_LEFTMETA, 1)]
        );
        assert_eq!(
            m.on_side_button(0, t0 + Duration::from_millis(80)),
            vec![ChordAction::KeyEvent(Key::KEY_LEFTMETA, 0)]
        );
    }
}
