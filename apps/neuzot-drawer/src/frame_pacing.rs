use std::time::{Duration, Instant};

/// Keep a single callback outstanding. Wayland attaches it to the next
/// commit, so a failed render must not make the retry wait for a frame.
#[derive(Default)]
pub(crate) enum FramePacing {
    #[default]
    Ready,
    Requested,
    Presented(Instant),
}

impl FramePacing {
    const TIMEOUT: Duration = Duration::from_millis(250);

    pub(crate) fn request(&mut self) -> bool {
        if matches!(self, Self::Ready) {
            *self = Self::Requested;
            true
        } else {
            false
        }
    }

    pub(crate) fn presented(&mut self, now: Instant) {
        // A hidden surface may not receive callbacks while locked. Keep
        // fallback redraws bounded even after its first missed callback.
        if !matches!(self, Self::Ready) {
            *self = Self::Presented(now);
        }
    }

    pub(crate) fn remaining(&self, now: Instant) -> Option<Duration> {
        match self {
            Self::Presented(at) if now.duration_since(*at) < Self::TIMEOUT => {
                Some(Self::TIMEOUT - now.duration_since(*at))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_frame_and_surface_retries_never_wait() {
        let now = Instant::now();
        let mut pacing = FramePacing::default();
        assert_eq!(pacing.remaining(now), None);
        assert!(pacing.request());
        assert!(!pacing.request());
        assert_eq!(pacing.remaining(now), None);
        pacing.presented(now);
        assert_eq!(pacing.remaining(now), Some(FramePacing::TIMEOUT));
    }

    #[test]
    fn missing_callback_falls_back_without_accumulating_requests() {
        let now = Instant::now();
        let mut pacing = FramePacing::default();
        assert!(pacing.request());
        pacing.presented(now);
        let deadline = now + FramePacing::TIMEOUT;
        assert_eq!(pacing.remaining(deadline), None);
        assert!(!pacing.request());
        pacing.presented(deadline);
        assert_eq!(pacing.remaining(deadline), Some(FramePacing::TIMEOUT));
        assert!(!pacing.request());
        assert_eq!(pacing.remaining(deadline + FramePacing::TIMEOUT), None);
    }
}
