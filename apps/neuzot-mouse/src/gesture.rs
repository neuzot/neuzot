use std::time::Instant;

use crate::math::resolve_slot;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GestureState {
    Idle,
    Pending {
        dx: f32,
        dy: f32,
        started_at: Instant,
    },
    DialOpen {
        dx: f32,
        dy: f32,
        active_idx: i32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GestureEvent {
    None,
    OpenDial { active_idx: i32 },
    SelectionChanged { active_idx: i32 },
    PassThroughRightClick,
    ExecuteAndClose { active_idx: i32 },
    CancelAndClose,
}

pub struct GestureMachine {
    state: GestureState,
    tap_deadline: Option<Instant>,
}

impl GestureMachine {
    pub fn new() -> Self {
        Self {
            state: GestureState::Idle,
            tap_deadline: None,
        }
    }

    pub fn on_rbutton_down(&mut self, now: Instant) {
        self.tap_deadline =
            Some(now + std::time::Duration::from_millis(crate::settings::current().hold_ms));
        self.state = GestureState::Pending {
            dx: 0.0,
            dy: 0.0,
            started_at: now,
        };
    }

    pub fn on_rel_move(&mut self, dx: f32, dy: f32, now: Instant) -> GestureEvent {
        match self.state {
            GestureState::Pending {
                dx: acc_dx,
                dy: acc_dy,
                started_at,
            } => {
                let ndx = acc_dx + dx;
                let ndy = acc_dy + dy;
                let settings = crate::settings::current();
                let threshold = f32::from(settings.open_px);
                if ndx * ndx + ndy * ndy >= threshold * threshold
                    || now.duration_since(started_at).as_millis() >= u128::from(settings.hold_ms)
                {
                    let active_idx = resolve_slot(ndx, ndy);
                    if active_idx >= 0 {
                        self.tap_deadline = None;
                    }
                    self.state = GestureState::DialOpen {
                        dx: ndx,
                        dy: ndy,
                        active_idx,
                    };
                    GestureEvent::OpenDial { active_idx }
                } else {
                    self.state = GestureState::Pending {
                        dx: ndx,
                        dy: ndy,
                        started_at,
                    };
                    GestureEvent::None
                }
            }
            GestureState::DialOpen {
                dx: acc_dx,
                dy: acc_dy,
                active_idx,
            } => {
                let ndx = acc_dx + dx;
                let ndy = acc_dy + dy;
                let next_idx = resolve_slot(ndx, ndy);
                if next_idx >= 0 {
                    self.tap_deadline = None;
                }
                self.state = GestureState::DialOpen {
                    dx: ndx,
                    dy: ndy,
                    active_idx: next_idx,
                };
                if next_idx != active_idx {
                    GestureEvent::SelectionChanged {
                        active_idx: next_idx,
                    }
                } else {
                    GestureEvent::None
                }
            }
            GestureState::Idle => GestureEvent::None,
        }
    }

    pub fn on_tick(&mut self, now: Instant) -> GestureEvent {
        match self.state {
            GestureState::Pending { dx, dy, started_at } => {
                if now.duration_since(started_at).as_millis() as u64
                    >= crate::settings::current().hold_ms
                {
                    let active_idx = resolve_slot(dx, dy);
                    self.state = GestureState::DialOpen { dx, dy, active_idx };
                    GestureEvent::OpenDial { active_idx }
                } else {
                    GestureEvent::None
                }
            }
            _ => GestureEvent::None,
        }
    }

    pub fn on_rbutton_up(&mut self, now: Instant) -> GestureEvent {
        match self.state {
            GestureState::DialOpen { active_idx, .. } => {
                self.state = GestureState::Idle;
                if active_idx >= 0 {
                    GestureEvent::ExecuteAndClose { active_idx }
                } else if self.tap_deadline.is_some_and(|deadline| now < deadline) {
                    GestureEvent::PassThroughRightClick
                } else {
                    GestureEvent::CancelAndClose
                }
            }
            GestureState::Pending { .. } => {
                self.state = GestureState::Idle;
                GestureEvent::PassThroughRightClick
            }
            GestureState::Idle => GestureEvent::None,
        }
    }

    pub fn is_open(&self) -> bool {
        matches!(self.state, GestureState::DialOpen { .. })
    }

    pub fn is_pending(&self) -> bool {
        matches!(self.state, GestureState::Pending { .. })
    }

    pub fn active_idx(&self) -> i32 {
        match self.state {
            GestureState::DialOpen { active_idx, .. } => active_idx,
            _ => -1,
        }
    }
}

impl Default for GestureMachine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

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
            m.on_rbutton_down(now);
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
        m.on_rbutton_down(t0);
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
