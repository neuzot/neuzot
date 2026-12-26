use std::time::Instant;

use neuzot_bindings::gesture::Limits;

use crate::math::resolve_slot;
use crate::right_press::RightPress;
use crate::settings::Settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GestureEvent {
    None,
    OpenDial { active_idx: i32 },
    SelectionChanged { active_idx: i32 },
    PassThroughRightClick,
    ExecuteAndClose { active_idx: i32 },
    CancelAndClose,
}

#[derive(Default)]
pub struct GestureMachine {
    press: Option<RightPress>,
    dead_px: u16,
    // None until the dial opens. A visible dial can have no selection (-1).
    active_idx: Option<i32>,
    selected_once: bool,
}

impl GestureMachine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn on_rbutton_down(&mut self, now: Instant) {
        self.begin(now, &crate::settings::current());
    }

    pub(crate) fn begin(&mut self, now: Instant, settings: &Settings) {
        let limits = Limits {
            open_px: settings.open_px,
            hold_ms: settings.hold_ms,
        };
        *self = Self {
            press: Some(RightPress::begin(now, limits)),
            dead_px: settings.dead_px,
            ..Self::default()
        };
    }

    pub fn on_rel_move(&mut self, dx: f32, dy: f32, now: Instant) -> GestureEvent {
        let Some(press) = &mut self.press else {
            return GestureEvent::None;
        };
        let opening = press.advance(now, dx, dy);
        if !opening && self.active_idx.is_none() {
            return GestureEvent::None;
        }

        let active_idx = resolve_slot(press.total_dx, press.total_dy, self.dead_px);
        self.selected_once |= active_idx >= 0;
        match self.active_idx.replace(active_idx) {
            None => GestureEvent::OpenDial { active_idx },
            Some(previous) if previous != active_idx => {
                GestureEvent::SelectionChanged { active_idx }
            }
            _ => GestureEvent::None,
        }
    }

    pub fn on_tick(&mut self, now: Instant) -> GestureEvent {
        if self.is_pending() {
            self.on_rel_move(0., 0., now)
        } else {
            GestureEvent::None
        }
    }

    pub fn on_rbutton_up(&mut self, now: Instant) -> GestureEvent {
        let Some(press) = self.press.take() else {
            return GestureEvent::None;
        };
        match self.active_idx.take() {
            None => GestureEvent::PassThroughRightClick,
            Some(active_idx) if active_idx >= 0 => GestureEvent::ExecuteAndClose { active_idx },
            Some(_) if !self.selected_once && press.before_hold(now) => {
                GestureEvent::PassThroughRightClick
            }
            Some(_) => GestureEvent::CancelAndClose,
        }
    }

    pub fn is_open(&self) -> bool {
        self.active_idx.is_some()
    }

    pub fn is_pending(&self) -> bool {
        self.press.is_some() && !self.is_open()
    }

    pub fn active_idx(&self) -> i32 {
        self.active_idx.unwrap_or(-1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn default_distance_opens_once_at_47() {
        let mut m = GestureMachine::new();
        let now = Instant::now();
        m.on_rbutton_down(now);
        assert_eq!(m.on_rel_move(46., 0., now), GestureEvent::None);
        assert_eq!(
            m.on_rel_move(1., 0., now),
            GestureEvent::OpenDial { active_idx: 2 }
        );
        assert_eq!(
            m.on_tick(now + Duration::from_millis(150)),
            GestureEvent::None
        );
        assert_eq!(
            m.on_rel_move(-47., 0., now + Duration::from_millis(151)),
            GestureEvent::SelectionChanged { active_idx: -1 }
        );
        assert_eq!(
            m.on_rbutton_up(now + Duration::from_millis(152)),
            GestureEvent::CancelAndClose
        );
    }

    #[test]
    fn hold_opens_with_pending_motion_at_deadzone_edge() {
        let mut m = GestureMachine::new();
        let now = Instant::now();
        m.on_rbutton_down(now);
        assert_eq!(m.on_rel_move(0., -35., now), GestureEvent::None);
        assert_eq!(
            m.on_tick(now + Duration::from_millis(149)),
            GestureEvent::None
        );
        assert_eq!(
            m.on_tick(now + Duration::from_millis(150)),
            GestureEvent::OpenDial { active_idx: 0 }
        );
        assert_eq!(
            m.on_rbutton_up(now + Duration::from_millis(151)),
            GestureEvent::ExecuteAndClose { active_idx: 0 }
        );
    }

    #[test]
    fn short_click_passes_through() {
        let mut m = GestureMachine::new();
        let t0 = Instant::now();
        m.on_rbutton_down(t0);
        let ev = m.on_rbutton_up(t0 + Duration::from_millis(20));
        assert_eq!(ev, GestureEvent::PassThroughRightClick);
        assert!(!m.is_open());
    }

    #[test]
    fn first_motion_opens_without_hold_or_selection() {
        for (dx, dy) in [(1., 0.), (-1., 0.), (0., 1.), (0., -1.)] {
            let mut m = GestureMachine::new();
            let now = Instant::now();
            m.begin(
                now,
                &crate::settings::Settings {
                    open_px: 1,
                    ..crate::settings::DEFAULT
                },
            );
            assert_eq!(m.on_rel_move(0., 0., now), GestureEvent::None);
            assert_eq!(
                m.on_rel_move(dx, dy, now),
                GestureEvent::OpenDial { active_idx: -1 }
            );
            assert_eq!(m.on_rbutton_up(now), GestureEvent::PassThroughRightClick);
        }
    }

    #[test]
    fn returning_to_center_after_selection_is_a_cancel_even_on_a_fast_flick() {
        let mut m = GestureMachine::new();
        let now = Instant::now();
        m.on_rbutton_down(now);
        m.on_rel_move(1., 0., now);
        m.on_rel_move(50., 0., now);
        m.on_rel_move(-51., 0., now);
        assert_eq!(m.on_rbutton_up(now), GestureEvent::CancelAndClose);
    }

    #[test]
    fn distance_threshold_opens_dial() {
        let mut m = GestureMachine::new();
        let t0 = Instant::now();
        m.begin(
            t0,
            &crate::settings::Settings {
                open_px: 1,
                ..crate::settings::DEFAULT
            },
        );
        let ev = m.on_rel_move(0.0, -20.0, t0 + Duration::from_millis(10));
        match ev {
            GestureEvent::OpenDial { active_idx } => assert_eq!(active_idx, -1),
            other => panic!("expected OpenDial, got {other:?}"),
        }
        assert!(m.is_open());
        assert_eq!(m.active_idx(), -1);
        let ev2 = m.on_rel_move(0.0, -20.0, t0 + Duration::from_millis(20));
        assert_eq!(ev2, GestureEvent::SelectionChanged { active_idx: 0 });
        assert_eq!(m.active_idx(), 0);
    }

    #[test]
    fn press_keeps_its_thresholds_until_release() {
        let mut m = GestureMachine::new();
        let now = Instant::now();
        let mut settings = crate::settings::DEFAULT;
        m.begin(now, &settings);
        settings.open_px = 1;
        settings.hold_ms = 300;
        settings.dead_px = 60;
        assert_eq!(m.on_rel_move(35., 0., now), GestureEvent::None);
        assert_eq!(
            m.on_tick(now + Duration::from_millis(150)),
            GestureEvent::OpenDial { active_idx: 2 }
        );
        assert_eq!(
            m.on_rel_move(2., 0., now + Duration::from_millis(155)),
            GestureEvent::None
        );
        assert_eq!(
            m.on_rbutton_up(now + Duration::from_millis(160)),
            GestureEvent::ExecuteAndClose { active_idx: 2 }
        );

        let next = now + Duration::from_secs(1);
        m.begin(next, &settings);
        assert_eq!(
            m.on_tick(next + Duration::from_millis(150)),
            GestureEvent::None
        );
        assert_eq!(
            m.on_rel_move(47., 0., next + Duration::from_millis(160)),
            GestureEvent::OpenDial { active_idx: -1 }
        );
        assert_eq!(
            m.on_rbutton_up(next + Duration::from_millis(170)),
            GestureEvent::PassThroughRightClick
        );
    }

    #[test]
    fn hold_threshold_opens_dial() {
        let mut m = GestureMachine::new();
        let t0 = Instant::now();
        m.on_rbutton_down(t0);
        let ev = m.on_tick(t0 + Duration::from_millis(149));
        assert_eq!(ev, GestureEvent::None);
        let ev = m.on_tick(t0 + Duration::from_millis(150));
        match ev {
            GestureEvent::OpenDial { active_idx } => assert_eq!(active_idx, -1),
            other => panic!("expected OpenDial on hold, got {other:?}"),
        }
        assert!(m.is_open());
    }

    #[test]
    fn selection_change_deduplication() {
        let mut m = GestureMachine::new();
        let t0 = Instant::now();
        m.on_rbutton_down(t0);
        let ev = m.on_rel_move(100.0, 0.0, t0 + Duration::from_millis(10));
        assert!(matches!(ev, GestureEvent::OpenDial { active_idx: 2 }));
        // Small move but still in same slot (right)
        let ev = m.on_rel_move(1.0, 0.0, t0 + Duration::from_millis(20));
        assert_eq!(ev, GestureEvent::None);
        // Move to down
        let ev = m.on_rel_move(-100.0, 100.0, t0 + Duration::from_millis(30));
        match ev {
            GestureEvent::SelectionChanged { active_idx } => assert_eq!(active_idx, 4),
            other => panic!("expected SelectionChanged, got {other:?}"),
        }
    }

    #[test]
    fn cancel_in_deadzone() {
        let mut m = GestureMachine::new();
        let t0 = Instant::now();
        m.on_rbutton_down(t0);
        // Hold opens in deadzone
        let ev = m.on_tick(t0 + Duration::from_millis(200));
        assert!(matches!(ev, GestureEvent::OpenDial { active_idx: -1 }));
        let ev = m.on_rbutton_up(t0 + Duration::from_millis(220));
        assert_eq!(ev, GestureEvent::CancelAndClose);
        assert!(!m.is_open());
    }

    #[test]
    fn execute_on_release() {
        let mut m = GestureMachine::new();
        let t0 = Instant::now();
        m.on_rbutton_down(t0);
        let _ = m.on_rel_move(-100.0, 0.0, t0 + Duration::from_millis(10)); // left
        let ev = m.on_rbutton_up(t0 + Duration::from_millis(20));
        assert_eq!(ev, GestureEvent::ExecuteAndClose { active_idx: 6 });
    }
}
