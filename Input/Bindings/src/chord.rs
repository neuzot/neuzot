use std::time::{Duration, Instant};

use evdev::Key;

use crate::settings::{
    EXTRA_LEFT, EXTRA_RIGHT, EXTRA_TAP, Mapping, SIDE_HOLD, SIDE_LEFT, SIDE_RIGHT, SIDE_TAP,
    SIDE_WHEEL,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChordAction {
    /// Emit a single key press (`value = 1`) or release (`value = 0`).
    KeyEvent(Key, i32),
    /// Emit a tap (press + release) of a single key/button.
    TapKey(Key),
    /// Emit a key chord (press in order, release in reverse).
    KeyCombo(Vec<Key>),
}

#[derive(Debug)]
struct Press {
    mapping: Mapping,
    used: bool,
}

impl Press {
    fn begin(mapping: &Mapping, key: Key, out: &mut Vec<ChordAction>) -> Self {
        if mapping.passthrough() {
            out.push(ChordAction::KeyEvent(key, 1));
        }
        Self {
            mapping: mapping.clone(),
            used: false,
        }
    }

    fn tap(&self, action: &str, out: &mut Vec<ChordAction>) {
        match self.mapping.applied(action) {
            [] => {}
            [key] => out.push(ChordAction::TapKey(*key)),
            keys => out.push(ChordAction::KeyCombo(keys.to_vec())),
        }
    }

    fn end(self, key: Key, tap: Option<&str>, out: &mut Vec<ChordAction>) {
        if self.mapping.passthrough() {
            out.push(ChordAction::KeyEvent(key, 0));
        } else if !self.used
            && let Some(action) = tap
        {
            self.tap(action, out);
        }
    }
}

/// Each physical button keeps the mapping that was active when pressed.
#[derive(Debug, Default)]
pub struct SideChordMachine {
    side: Option<Press>,
    side_deadline: Option<Instant>,
    held: Vec<Key>,
    extra: Option<Press>,
    swallow_left_up: bool,
    swallow_right_up: bool,
}

impl SideChordMachine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_modifier_held(&self) -> bool {
        self.side
            .iter()
            .chain(&self.extra)
            .any(|press| !press.mapping.passthrough())
    }

    pub fn on_side_down(
        &mut self,
        now: Instant,
        hold_ms: u64,
        mapping: &Mapping,
    ) -> Vec<ChordAction> {
        let mut out = Vec::new();
        if self.side.is_none() {
            self.side = Some(Press::begin(mapping, Key::BTN_SIDE, &mut out));
            self.side_deadline = Some(now + Duration::from_millis(hold_ms));
        }
        out
    }

    pub fn on_side_up(&mut self, now: Instant) -> Vec<ChordAction> {
        let mut out = self.release_modifiers();
        if let Some(side) = self.side.take() {
            let short = self
                .side_deadline
                .take()
                .is_some_and(|deadline| now < deadline);
            side.end(Key::BTN_SIDE, short.then_some(SIDE_TAP), &mut out);
        }
        out
    }

    pub fn on_extra_button(&mut self, value: i32, mapping: &Mapping) -> Vec<ChordAction> {
        let mut out = Vec::new();
        if value == 1 && self.extra.is_none() {
            self.extra = Some(Press::begin(mapping, Key::BTN_EXTRA, &mut out));
        } else if value == 0
            && let Some(extra) = self.extra.take()
        {
            extra.end(Key::BTN_EXTRA, Some(EXTRA_TAP), &mut out);
        }
        out
    }

    pub fn on_left_button(&mut self, value: i32) -> Option<Vec<ChordAction>> {
        self.click(Key::BTN_LEFT, value)
    }

    pub fn on_right_button(&mut self, value: i32) -> Option<Vec<ChordAction>> {
        self.click(Key::BTN_RIGHT, value)
    }

    /// Consume a matched button through release, even if its modifier is lifted first.
    fn click(&mut self, button: Key, value: i32) -> Option<Vec<ChordAction>> {
        let modified = self.is_modifier_held();
        let (consumed, side_action, extra_action) = if button == Key::BTN_LEFT {
            (&mut self.swallow_left_up, SIDE_LEFT, EXTRA_LEFT)
        } else {
            (&mut self.swallow_right_up, SIDE_RIGHT, EXTRA_RIGHT)
        };
        if *consumed {
            if value == 0 {
                *consumed = false;
            }
            return Some(Vec::new());
        }
        if value == 2 && modified {
            return Some(Vec::new());
        }
        if value != 1 || !modified {
            return None;
        }
        *consumed = true;
        let mut out = self.release_modifiers();
        if let Some(side) = self
            .side
            .as_mut()
            .filter(|press| !press.mapping.passthrough())
        {
            side.used = true;
            side.tap(side_action, &mut out);
        } else if let Some(extra) = self.extra.as_mut() {
            extra.used = true;
            extra.tap(extra_action, &mut out);
        }
        Some(out)
    }

    fn engage(&mut self, action: &str) -> Vec<ChordAction> {
        let Some(side) = self.side.as_mut() else {
            return Vec::new();
        };
        if side.used || side.mapping.passthrough() {
            return Vec::new();
        }
        side.used = true;
        self.held = side.mapping.applied(action).to_vec();
        self.held
            .iter()
            .map(|&key| ChordAction::KeyEvent(key, 1))
            .collect()
    }

    /// Emit modifier downs before Mouse forwards the first scroll event.
    pub fn on_wheel(&mut self) -> Vec<ChordAction> {
        self.engage(SIDE_WHEEL)
    }

    pub fn on_tick(&mut self, now: Instant) -> Vec<ChordAction> {
        if self.side_deadline.is_some_and(|deadline| now >= deadline) {
            self.engage(SIDE_HOLD)
        } else {
            Vec::new()
        }
    }

    fn release_modifiers(&mut self) -> Vec<ChordAction> {
        self.held
            .drain(..)
            .rev()
            .map(|key| ChordAction::KeyEvent(key, 0))
            .collect()
    }

    pub fn release_all(&mut self) -> Vec<ChordAction> {
        let mut out = self.release_modifiers();
        if let Some(side) = self.side.take() {
            side.end(Key::BTN_SIDE, None, &mut out);
        }
        if let Some(extra) = self.extra.take() {
            extra.end(Key::BTN_EXTRA, None, &mut out);
        }
        *self = Self::default();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_modifier_is_released_using_the_original_mapping() {
        let old = crate::settings::test_settings(None).mapping;
        let new = crate::settings::test_settings(Some(r#"{"side.hold":"Ctrl+Shift"}"#)).mapping;
        let mut m = SideChordMachine::new();
        let now = Instant::now();
        m.on_side_down(now, 200, &old);
        m.on_side_down(now, 200, &new);
        let later = now + Duration::from_millis(200);
        assert_eq!(
            m.on_tick(later),
            vec![ChordAction::KeyEvent(Key::KEY_LEFTMETA, 1)]
        );
        assert_eq!(
            m.on_side_up(later),
            vec![ChordAction::KeyEvent(Key::KEY_LEFTMETA, 0)]
        );
        m.on_side_down(later, 200, &new);
        assert_eq!(
            m.on_tick(later + Duration::from_millis(200)),
            vec![
                ChordAction::KeyEvent(Key::KEY_LEFTCTRL, 1),
                ChordAction::KeyEvent(Key::KEY_LEFTSHIFT, 1)
            ]
        );
        assert_eq!(
            m.release_all(),
            vec![
                ChordAction::KeyEvent(Key::KEY_LEFTSHIFT, 0),
                ChordAction::KeyEvent(Key::KEY_LEFTCTRL, 0)
            ]
        );
        assert!(m.release_all().is_empty());
    }

    #[test]
    fn missing_definition_keeps_native_side_buttons_paired() {
        let disabled = Mapping::default();
        let active = crate::settings::test_settings(None).mapping;
        let mut m = SideChordMachine::new();
        assert_eq!(
            m.on_side_down(Instant::now(), 0, &disabled),
            vec![ChordAction::KeyEvent(Key::BTN_SIDE, 1)]
        );
        assert_eq!(
            m.on_extra_button(1, &disabled),
            vec![ChordAction::KeyEvent(Key::BTN_EXTRA, 1)]
        );
        assert_eq!(m.on_right_button(1), None);
        assert_eq!(
            m.on_extra_button(0, &active),
            vec![ChordAction::KeyEvent(Key::BTN_EXTRA, 0)]
        );
        assert_eq!(
            m.release_all(),
            vec![ChordAction::KeyEvent(Key::BTN_SIDE, 0)]
        );
    }

    #[test]
    fn side_hold_uses_the_first_down_until_release() {
        let mapping = crate::settings::test_settings(None).mapping;
        let mut m = SideChordMachine::new();
        let now = Instant::now();
        assert!(m.on_side_down(now, 300, &mapping).is_empty());
        assert!(
            m.on_side_down(now + Duration::from_millis(10), 100, &mapping)
                .is_empty()
        );
        assert!(m.on_tick(now + Duration::from_millis(200)).is_empty());
        assert_eq!(
            m.on_side_up(now + Duration::from_millis(250)),
            vec![ChordAction::TapKey(Key::BTN_SIDE)]
        );
        let next = now + Duration::from_secs(1);
        assert!(m.on_side_down(next, 100, &mapping).is_empty());
        assert_eq!(
            m.on_tick(next + Duration::from_millis(100)),
            vec![ChordAction::KeyEvent(Key::KEY_LEFTMETA, 1)]
        );
        assert_eq!(
            m.on_side_up(next + Duration::from_millis(105)),
            vec![ChordAction::KeyEvent(Key::KEY_LEFTMETA, 0)]
        );
    }

    #[test]
    fn side_release_without_a_tick_never_taps_at_the_deadline() {
        let mapping = crate::settings::test_settings(None).mapping;
        let mut m = SideChordMachine::new();
        let now = Instant::now();
        assert!(m.on_side_down(now, 200, &mapping).is_empty());
        assert_eq!(
            m.on_side_up(now + Duration::from_millis(199)),
            vec![ChordAction::TapKey(Key::BTN_SIDE)]
        );
        let next = now + Duration::from_secs(1);
        assert!(m.on_side_down(next, 200, &mapping).is_empty());
        assert!(m.on_side_up(next + Duration::from_millis(200)).is_empty());
        assert!(m.on_tick(next + Duration::from_millis(201)).is_empty());
    }

    #[test]
    fn side_plus_right_copies_and_swallows_releases() {
        let mapping = crate::settings::test_settings(None).mapping;
        let mut m = SideChordMachine::new();
        let t0 = Instant::now();
        assert!(m.on_side_down(t0, 300, &mapping).is_empty());

        let actions = m.on_right_button(1).expect("right down consumed");
        assert_eq!(
            actions,
            vec![ChordAction::KeyCombo(vec![Key::KEY_LEFTCTRL, Key::KEY_C])]
        );

        // Side released before right: no BTN_SIDE tap, and right up still swallowed.
        assert!(m.on_side_up(t0 + Duration::from_millis(50)).is_empty());
        assert_eq!(m.on_right_button(0), Some(Vec::new()));
        // Subsequent normal right click passes through.
        assert_eq!(m.on_right_button(1), None);
    }

    #[test]
    fn side_plus_left_pastes_even_after_super_hold_engaged() {
        let mapping = crate::settings::test_settings(None).mapping;
        let mut m = SideChordMachine::new();
        let t0 = Instant::now();
        assert!(m.on_side_down(t0, 300, &mapping).is_empty());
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
        assert!(m.on_side_up(t0 + Duration::from_millis(400)).is_empty());
    }

    #[test]
    fn side_alone_tap_emits_btn_side_and_hold_emits_super() {
        let mapping = crate::settings::test_settings(None).mapping;
        let mut m = SideChordMachine::new();
        let t0 = Instant::now();
        assert!(m.on_side_down(t0, 300, &mapping).is_empty());
        assert_eq!(
            m.on_side_up(t0 + Duration::from_millis(120)),
            vec![ChordAction::TapKey(Key::BTN_SIDE)]
        );

        let t1 = t0 + Duration::from_secs(1);
        assert!(m.on_side_down(t1, 300, &mapping).is_empty());
        assert_eq!(
            m.on_tick(t1 + Duration::from_millis(310)),
            vec![ChordAction::KeyEvent(Key::KEY_LEFTMETA, 1)]
        );
        assert_eq!(
            m.on_side_up(t1 + Duration::from_millis(500)),
            vec![ChordAction::KeyEvent(Key::KEY_LEFTMETA, 0)]
        );
    }

    #[test]
    fn extra_plus_left_enter_and_extra_plus_right_esc_and_alone_tap() {
        let mapping = crate::settings::test_settings(None).mapping;
        let mut m = SideChordMachine::new();
        assert!(m.on_extra_button(1, &mapping).is_empty());
        assert_eq!(
            m.on_left_button(1),
            Some(vec![ChordAction::TapKey(Key::KEY_ENTER)])
        );
        assert_eq!(m.on_left_button(0), Some(Vec::new()));
        assert!(m.on_extra_button(0, &mapping).is_empty());

        assert!(m.on_extra_button(1, &mapping).is_empty());
        assert_eq!(
            m.on_right_button(1),
            Some(vec![ChordAction::TapKey(Key::KEY_ESC)])
        );
        assert_eq!(m.on_right_button(0), Some(Vec::new()));
        assert!(m.on_extra_button(0, &mapping).is_empty());

        // Alone tap
        assert!(m.on_extra_button(1, &mapping).is_empty());
        assert_eq!(
            m.on_extra_button(0, &mapping),
            vec![ChordAction::TapKey(Key::BTN_EXTRA)]
        );
    }

    #[test]
    fn side_plus_wheel_engages_super_immediately() {
        let mapping = crate::settings::test_settings(None).mapping;
        let mut m = SideChordMachine::new();
        let t0 = Instant::now();
        assert!(m.on_side_down(t0, 300, &mapping).is_empty());
        assert_eq!(
            m.on_wheel(),
            vec![ChordAction::KeyEvent(Key::KEY_LEFTMETA, 1)]
        );
        assert_eq!(
            m.on_side_up(t0 + Duration::from_millis(80)),
            vec![ChordAction::KeyEvent(Key::KEY_LEFTMETA, 0)]
        );
    }
}
