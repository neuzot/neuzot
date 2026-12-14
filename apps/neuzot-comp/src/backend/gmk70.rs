use super::{CompAction, Keysym};
use crate::config::KeyBinding;

/// The stock GMK70 sends ordinary Super presses. Leave both edges visible
/// to clients and run the configured F15 action after the second release.
#[derive(Default)]
pub(super) struct DoubleTap {
    down: Option<u32>,
    released: Option<u32>,
}

impl DoubleTap {
    pub(super) fn cancel(&mut self) {
        *self = Self::default();
    }

    pub(super) fn update(&mut self, eligible: bool, pressed: bool, time: u32) -> bool {
        if !eligible {
            self.cancel();
            return false;
        }
        if pressed {
            if self.down.replace(time).is_some() {
                self.cancel();
            }
            return false;
        }
        if !self
            .down
            .take()
            .is_some_and(|start| time.wrapping_sub(start) < 200)
        {
            self.cancel();
            return false;
        }
        if self
            .released
            .take()
            .is_some_and(|last| time.wrapping_sub(last) < 300)
        {
            return true;
        }
        self.released = Some(time);
        false
    }
}

pub(super) fn action(bindings: &[KeyBinding]) -> Option<CompAction> {
    bindings
        .iter()
        .find(|b| {
            b.key == Keysym::XF86_Launch6 && b.wheel_down.is_none() && b.mods == Default::default()
        })
        .map(|b| CompAction::Ipc(b.action.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_pair_fires_once_even_across_clock_wrap() {
        let mut taps = DoubleTap::default();
        for (t, down, expected) in [
            (u32::MAX - 90, true, false),
            (u32::MAX - 20, false, false),
            (50, true, false),
            (100, false, true),
            (150, true, false),
            (190, false, false),
        ] {
            assert_eq!(taps.update(true, down, t), expected);
        }
    }

    #[test]
    fn ignores_chords_holds_and_slow_pairs() {
        for (end, interrupted, second) in [(200, false, 350), (60, true, 200), (60, false, 360)] {
            let mut taps = DoubleTap::default();
            taps.update(true, true, 0);
            taps.update(true, false, end);
            if interrupted {
                taps.update(false, true, 100);
            }
            taps.update(true, true, second - 40);
            assert!(!taps.update(true, false, second));
        }
    }

    #[test]
    fn honors_configured_popup_binding() {
        let bindings = crate::config::parse_keybinds_json(r#"{"bindings":[{"mods":[],"key":"XF86Launch6","action":"spawn neuzot-drawer ipc translate popup"}]}"#).unwrap();
        assert!(action(&bindings).is_some());
        assert!(action(&[]).is_none());
    }
}
