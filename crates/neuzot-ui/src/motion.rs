//! Deterministic, frame-rate independent spring & easing primitives for Neuzot 0S.
//!
//! Designed to match Raycast-grade 120–220ms ease-out / critically-damped motion
//! across `neuzot-shell`, `neuzot-portal`, and `neuzot-polkit`.

/// Critically-damped spring parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringConfig {
    pub stiffness: f32,
    pub damping: f32,
    pub epsilon: f32,
}

impl SpringConfig {
    /// Crisp Raycast popover / tab indicator transition (~220–270ms settle, zero overshoot).
    pub const RAYCAST_SNAPPY: Self = Self {
        stiffness: 1400.0,
        damping: 74.8,
        epsilon: 0.002,
    };

    /// Smooth drawer / sheet transition (~300–360ms settle, zero overshoot).
    pub const RAYCAST_GENTLE: Self = Self {
        stiffness: 650.0,
        damping: 51.0,
        epsilon: 0.002,
    };

    /// Fast keyboard row highlight glide (~170–210ms settle, zero overshoot).
    pub const RAYCAST_LIST_FOCUS: Self = Self {
        stiffness: 1800.0,
        damping: 84.9,
        epsilon: 0.002,
    };
}

/// 1D scalar spring state with sub-stepped semi-implicit Euler integration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    pub config: SpringConfig,
}

impl Spring {
    pub const fn new(initial: f32, config: SpringConfig) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target: initial,
            config,
        }
    }

    #[inline]
    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    #[inline]
    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    #[inline]
    pub fn is_settled(&self) -> bool {
        (self.target - self.value).abs() <= self.config.epsilon
            && self.velocity.abs() <= self.config.epsilon * 10.0
    }

    /// Advances the spring by `dt` seconds (clamped to 50ms max to stay stable on frame drops).
    /// Returns `true` if still in motion (caller should request another frame).
    pub fn step(&mut self, dt: f32) -> bool {
        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }
        let clamped_dt = dt.clamp(0.0005, 0.05);
        // Sub-step at <= 4ms for deterministic high-stiffness stability
        let steps = ((clamped_dt / 0.004).ceil() as u32).max(1);
        let h = clamped_dt / (steps as f32);
        for _ in 0..steps {
            let force = (self.target - self.value) * self.config.stiffness
                - self.velocity * self.config.damping;
            self.velocity += force * h;
            self.value += self.velocity * h;
        }
        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }
}

/// Frame-rate independent exponential decay toward `target`.
/// `half_life_secs` is the time to close half the remaining distance.
#[inline]
pub fn exp_decay(current: f32, target: f32, half_life_secs: f32, dt: f32) -> f32 {
    if half_life_secs <= 0.0 || dt <= 0.0 {
        return target;
    }
    let factor = 1.0 - 0.5_f32.powf(dt / half_life_secs);
    current + (target - current) * factor
}

/// Standard cubic ease-out curve (`t` in `0.0..=1.0`).
#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

/// Crisp exponential ease-out curve (`t` in `0.0..=1.0`).
#[inline]
pub fn ease_out_expo(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    if x >= 1.0 {
        1.0
    } else {
        1.0 - 2.0_f32.powf(-10.0 * x)
    }
}

/// Time to cover 95% of the remaining distance, independent of refresh rate.
pub enum ShellTransition {
    Hover,
    Focus,
    Menu,
}

impl ShellTransition {
    pub fn alpha(self, dt: f32) -> f32 {
        let seconds = match self {
            Self::Hover => 0.125,
            Self::Focus => 0.165,
            Self::Menu => 0.135,
        };
        1.0 - (-3.0 * dt.max(0.0) / seconds).exp()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_transition_uses_elapsed_time() {
        let one = ShellTransition::Hover.alpha(0.125);
        let half = ShellTransition::Hover.alpha(0.0625);
        assert!((one - 0.95).abs() < 0.001);
        assert!((one - (half + (1.0 - half) * half)).abs() < 1e-6);
        assert_eq!(ShellTransition::Focus.alpha(0.0), 0.0);
    }

    #[test]
    fn raycast_snappy_spring_settles_without_overshoot_in_target_window() {
        let mut s = Spring::new(0.0, SpringConfig::RAYCAST_SNAPPY);
        s.set_target(1.0);
        let dt = 1.0 / 120.0; // 120 Hz
        let mut elapsed = 0.0;
        let mut max_val = 0.0_f32;
        while s.step(dt) && elapsed < 1.0 {
            elapsed += dt;
            max_val = max_val.max(s.value);
        }
        assert!(s.is_settled(), "spring should settle within 1s");
        assert!(
            (0.18..=0.30).contains(&elapsed),
            "snappy spring settled in {elapsed:.3}s (expected 0.18..=0.30s)"
        );
        assert!(
            max_val <= 1.005,
            "critically-damped spring should not overshoot (max={max_val})"
        );
        assert_eq!(s.value, 1.0);
    }

    #[test]
    fn exp_decay_is_framerate_independent() {
        let one_step = exp_decay(0.0, 1.0, 0.05, 0.016);
        let mut four_steps = 0.0;
        for _ in 0..4 {
            four_steps = exp_decay(four_steps, 1.0, 0.05, 0.004);
        }
        assert!(
            (one_step - four_steps).abs() < 1e-5,
            "exp_decay must be frame-rate invariant: {one_step} vs {four_steps}"
        );
    }

    #[test]
    fn easing_curves_are_monotonic_and_bounded() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert_eq!(ease_out_expo(0.0), 0.0);
        assert_eq!(ease_out_expo(1.0), 1.0);
        let mut prev_c = -1.0;
        let mut prev_e = -1.0;
        for i in 0..=20 {
            let t = i as f32 / 20.0;
            let c = ease_out_cubic(t);
            let e = ease_out_expo(t);
            assert!(c >= prev_c && e >= prev_e);
            prev_c = c;
            prev_e = e;
        }
    }
}
