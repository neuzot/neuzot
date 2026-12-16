use neuzot_proto::{PointerCapabilities, PointerSettings};
use smithay::reexports::{
    input::{Device, DeviceCapability},
    udev,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Mouse,
    Touchpad,
}

fn class(device: &Device) -> Option<Class> {
    if !device.has_capability(DeviceCapability::Pointer) {
        return None;
    }
    let udev = udev::Device::from_subsystem_sysname("input".into(), device.sysname().into()).ok();
    let has_tag = |tag| udev.as_ref().and_then(|d| d.property_value(tag)) == Some("1".as_ref());
    if has_tag("ID_INPUT_TOUCHPAD") || device.config_tap_finger_count() > 0 {
        Some(Class::Touchpad)
    } else if has_tag("ID_INPUT_MOUSE") {
        Some(Class::Mouse)
    } else {
        None
    }
}

struct Entry {
    device: Device,
    class: Class,
    speed: bool,
    tap: bool,
    natural: bool,
}

#[derive(Debug, Default, PartialEq)]
struct Update {
    speed: Option<f64>,
    tap: Option<bool>,
    natural: Option<bool>,
}

/// No ioctl is needed to test how config transitions map to supported setters.
fn update(
    class: Class,
    previous: PointerSettings,
    current: PointerSettings,
    support: (bool, bool, bool),
    defaults: (f64, bool, bool),
) -> Update {
    let speed = |settings: PointerSettings| match class {
        Class::Mouse => settings.mouse_speed,
        Class::Touchpad => settings.touchpad_speed,
    };
    let before = speed(previous);
    let after = speed(current);
    let touchpad = class == Class::Touchpad;
    Update {
        speed: (support.0 && before != after).then(|| after.map_or(defaults.0, |s| s.normalized())),
        tap: (touchpad && support.1 && previous.touchpad_tap != current.touchpad_tap)
            .then(|| current.touchpad_tap.unwrap_or(defaults.1)),
        natural: (touchpad
            && support.2
            && previous.touchpad_natural_scroll != current.touchpad_natural_scroll)
            .then(|| current.touchpad_natural_scroll.unwrap_or(defaults.2)),
    }
}

impl Entry {
    fn apply(&mut self, previous: PointerSettings, current: PointerSettings) {
        let d = &mut self.device;
        let values = update(
            self.class,
            previous,
            current,
            (self.speed, self.tap, self.natural),
            (
                d.config_accel_default_speed(),
                d.config_tap_default_enabled(),
                d.config_scroll_default_natural_scroll_enabled(),
            ),
        );
        if let Some(speed) = values.speed {
            if let Err(err) = d.config_accel_set_speed(speed) {
                tracing::warn!(?err, "Could not set pointer speed");
            }
        }
        if let Some(tap) = values.tap {
            if let Err(err) = d.config_tap_set_enabled(tap) {
                tracing::warn!(?err, "Could not set touchpad tapping");
            }
        }
        if let Some(natural) = values.natural {
            if let Err(err) = d.config_scroll_set_natural_scroll_enabled(natural) {
                tracing::warn!(?err, "Could not set touchpad natural scrolling");
            }
        }
    }
}

#[derive(Default)]
pub(super) struct PointerDevices {
    entries: Vec<Entry>,
    current: PointerSettings,
}

impl PointerDevices {
    pub(super) fn add(&mut self, device: Device) {
        self.remove(&device);
        let Some(class) = class(&device) else { return };
        let mut entry = Entry {
            class,
            speed: device.config_accel_is_available(),
            tap: class == Class::Touchpad && device.config_tap_finger_count() > 0,
            natural: class == Class::Touchpad && device.config_scroll_has_natural_scroll(),
            device,
        };
        entry.apply(PointerSettings::default(), self.current);
        self.entries.push(entry);
    }

    pub(super) fn remove(&mut self, device: &Device) {
        self.entries
            .retain(|p| p.device.sysname() != device.sysname());
    }

    pub(super) fn set(&mut self, settings: PointerSettings) {
        if self.current == settings {
            return;
        }
        for entry in &mut self.entries {
            entry.apply(self.current, settings);
        }
        self.current = settings;
    }

    pub(super) fn capabilities(&self) -> PointerCapabilities {
        let mut caps = PointerCapabilities {
            native: true,
            ..PointerCapabilities::default()
        };
        for entry in &self.entries {
            match entry.class {
                Class::Mouse => caps.mouse_speed |= entry.speed,
                Class::Touchpad => {
                    caps.touchpad_speed |= entry.speed;
                    caps.touchpad_tap |= entry.tap;
                    caps.touchpad_natural_scroll |= entry.natural;
                }
            }
        }
        caps
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_override_at_start_and_only_supported_choices_are_changed() {
        let initial = PointerSettings::default();
        let tuned = PointerSettings {
            mouse_speed: Some((-40).try_into().unwrap()),
            touchpad_speed: Some(70.try_into().unwrap()),
            touchpad_tap: Some(true),
            touchpad_natural_scroll: Some(false),
        };
        let defaults = (0.17, false, true);
        let all = (true, true, true);
        assert_eq!(
            update(Class::Touchpad, initial, initial, all, defaults),
            Update::default()
        );
        assert_eq!(
            update(Class::Mouse, initial, tuned, all, defaults),
            Update {
                speed: Some(-0.4),
                ..Update::default()
            }
        );
        assert_eq!(
            update(
                Class::Touchpad,
                initial,
                tuned,
                (true, false, true),
                defaults
            ),
            Update {
                speed: Some(0.7),
                tap: None,
                natural: Some(false)
            }
        );
        assert_eq!(
            update(Class::Touchpad, tuned, initial, all, defaults),
            Update {
                speed: Some(0.17),
                tap: Some(false),
                natural: Some(true)
            }
        );
        assert_eq!(
            update(
                Class::Touchpad,
                tuned,
                initial,
                (false, false, false),
                defaults
            ),
            Update::default()
        );
        let no_devices = PointerDevices::default().capabilities();
        assert!(no_devices.native);
        assert!(!no_devices.touchpad_tap && !no_devices.mouse_speed);
    }
}
