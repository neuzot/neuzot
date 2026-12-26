use std::time::{Instant, SystemTime, UNIX_EPOCH};

use neuzot_bindings::gesture::{Limits, Trigger};

pub fn now() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

/// Relative motion always stays in device units from the initial button down.
pub(crate) struct RightPress {
    pub(crate) total_dx: f32,
    pub(crate) total_dy: f32,
    trigger: Trigger,
}

impl RightPress {
    pub(crate) fn begin(now: Instant, limits: Limits) -> Self {
        Self {
            total_dx: 0.,
            total_dy: 0.,
            trigger: Trigger::begin(now, limits),
        }
    }

    pub(crate) fn advance(&mut self, now: Instant, dx: f32, dy: f32) -> bool {
        self.total_dx += dx;
        self.total_dy += dy;
        self.trigger.advance(now, self.total_dx, self.total_dy)
    }

    pub(crate) fn before_hold(&self, now: Instant) -> bool {
        self.trigger.before_hold(now)
    }
}

// Compositor hit testing is asynchronous. A delayed reply must never press
// the right button for the next gesture, or replay an already emitted tap.
#[derive(Default)]
pub(crate) struct NativeClick {
    id: Option<u128>,
    pub(crate) forwarded: bool,
    released: bool,
}

#[derive(Debug, PartialEq)]
pub(crate) enum NativeButton {
    Down,
    Up,
    Tap,
}

impl NativeClick {
    pub(crate) fn begin(&mut self, id: u128) {
        *self = Self {
            id: Some(id),
            ..Self::default()
        };
    }

    pub(crate) fn native_target(&mut self, id: u128) -> Option<NativeButton> {
        if self.id != Some(id) || self.forwarded {
            return None;
        }
        if self.released {
            self.id = None;
            return Some(NativeButton::Tap);
        }
        self.forwarded = true;
        Some(NativeButton::Down)
    }

    pub(crate) fn release(&mut self, tap: bool) -> Option<NativeButton> {
        self.id?;
        if self.forwarded {
            *self = Self::default();
            Some(NativeButton::Up)
        } else if tap {
            *self = Self::default();
            Some(NativeButton::Tap)
        } else {
            self.released = true;
            None
        }
    }
}

#[test]
fn native_click_and_late_hit_test_are_delivered_once() {
    use NativeButton::*;
    let mut press = NativeClick::default();
    press.begin(1);
    assert_eq!(press.release(true), Some(Tap));
    assert_eq!(press.native_target(1), None);
    press.begin(2);
    assert_eq!(press.native_target(1), None);
    assert_eq!(press.native_target(2), Some(Down));
    assert_eq!(press.release(false), Some(Up));
    press.begin(3);
    assert_eq!(press.release(false), None);
    assert_eq!(press.native_target(3), Some(Tap));
    assert_eq!(press.native_target(3), None);
}
