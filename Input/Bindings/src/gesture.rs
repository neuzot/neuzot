use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub open_px: u16,
    pub hold_ms: u64,
}

/// A single press. The input device owns the displacement from its origin.
pub struct Trigger {
    threshold_squared: f32,
    hold_at: Instant,
    opened: bool,
}

impl Trigger {
    pub fn begin(now: Instant, limits: Limits) -> Self {
        let distance = f32::from(limits.open_px);
        Self {
            threshold_squared: distance * distance,
            hold_at: now + Duration::from_millis(limits.hold_ms),
            opened: false,
        }
    }

    /// Returns true only on the first motion or tick that reaches either limit.
    pub fn advance(&mut self, now: Instant, total_dx: f32, total_dy: f32) -> bool {
        if self.opened {
            return false;
        }
        self.opened = total_dx * total_dx + total_dy * total_dy >= self.threshold_squared
            || !self.before_hold(now);
        self.opened
    }

    pub fn before_hold(&self, now: Instant) -> bool {
        now < self.hold_at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn displacement_uses_the_press_origin_and_fires_only_once() {
        let now = Instant::now();
        let mut trigger = Trigger::begin(
            now,
            Limits {
                open_px: 50,
                hold_ms: 150,
            },
        );
        assert!(!trigger.advance(now, -30., 39.));
        assert!(!trigger.advance(now, 0., 0.));
        assert!(trigger.advance(now, -30., 40.));
        assert!(!trigger.advance(now, 80., 0.));
        assert!(!trigger.advance(now + Duration::from_millis(150), 80., 0.));
    }

    #[test]
    fn stationary_hold_fires_once_at_the_deadline() {
        let now = Instant::now();
        let mut trigger = Trigger::begin(
            now,
            Limits {
                open_px: 47,
                hold_ms: 150,
            },
        );
        assert!(!trigger.advance(now + Duration::from_millis(149), 0., 0.));
        assert!(trigger.advance(now + Duration::from_millis(150), 0., 0.));
        assert!(!trigger.advance(now + Duration::from_millis(151), 0., 0.));
    }
}
