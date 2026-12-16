use crate::config::UiLanguage;
use neuzot_proto::{PointerCapabilities, PointerSettings, PointerSpeed};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    MouseSpeed(bool),
    TouchpadSpeed(bool),
    Tap,
    Natural,
    Reset,
    Refresh,
}

impl Action {
    pub fn label(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::MouseSpeed(false) => lang.pick("마우스 속도 줄이기", "Decrease mouse speed"),
            Self::MouseSpeed(true) => lang.pick("마우스 속도 높이기", "Increase mouse speed"),
            Self::TouchpadSpeed(false) => {
                lang.pick("터치패드 속도 줄이기", "Decrease touchpad speed")
            }
            Self::TouchpadSpeed(true) => {
                lang.pick("터치패드 속도 높이기", "Increase touchpad speed")
            }
            Self::Tap => lang.pick("탭하여 클릭 전환", "Toggle tap to click"),
            Self::Natural => lang.pick("자연 스크롤 전환", "Toggle natural scrolling"),
            Self::Reset => lang.pick("포인터 기본값 복원", "Restore pointer defaults"),
            Self::Refresh => lang.pick("장치 새로고침", "Refresh devices"),
        }
    }

    pub fn available(self, caps: PointerCapabilities) -> bool {
        if self == Self::Refresh {
            return true;
        }
        caps.native
            && match self {
                Self::MouseSpeed(_) => caps.mouse_speed,
                Self::TouchpadSpeed(_) => caps.touchpad_speed,
                Self::Tap => caps.touchpad_tap,
                Self::Natural => caps.touchpad_natural_scroll,
                Self::Reset => true,
                Self::Refresh => true,
            }
    }

    pub fn apply(self, settings: &mut PointerSettings, caps: PointerCapabilities) -> bool {
        if !self.available(caps) {
            return false;
        }
        let before = *settings;
        match self {
            Self::MouseSpeed(add) => {
                settings.mouse_speed = Some(PointerSpeed::step(settings.mouse_speed, add));
            }
            Self::TouchpadSpeed(add) => {
                settings.touchpad_speed = Some(PointerSpeed::step(settings.touchpad_speed, add));
            }
            Self::Tap => settings.touchpad_tap = Some(!settings.touchpad_tap.unwrap_or(false)),
            Self::Natural => {
                settings.touchpad_natural_scroll =
                    Some(!settings.touchpad_natural_scroll.unwrap_or(false));
            }
            Self::Reset => *settings = PointerSettings::default(),
            Self::Refresh => {}
        }
        before != *settings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_actions_never_overwrite_preferences_and_reset_is_explicit() {
        let mut preferences = PointerSettings::default();
        let unavailable = PointerCapabilities::default();
        assert!(!Action::Tap.apply(&mut preferences, unavailable));
        assert!(!Action::MouseSpeed(true).apply(&mut preferences, unavailable));
        assert_eq!(preferences, PointerSettings::default());

        let valid = PointerCapabilities {
            native: true,
            touchpad_tap: true,
            mouse_speed: true,
            ..PointerCapabilities::default()
        };
        assert!(Action::Tap.apply(&mut preferences, valid));
        assert!(Action::MouseSpeed(false).apply(&mut preferences, valid));
        assert!(!Action::Natural.apply(&mut preferences, valid));
        assert_eq!(preferences.touchpad_tap, Some(true));
        assert_eq!(preferences.mouse_speed.map(i8::from), Some(-10));
        assert!(Action::Reset.apply(&mut preferences, valid));
        assert_eq!(preferences, PointerSettings::default());
    }
}
