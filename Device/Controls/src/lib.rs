//! Blocking device operations. Call from a worker, off the UI and bus loops.
use neuzot_proto::desktop::Devices;
use std::process::{Command, Stdio};

pub mod audio;
pub mod bluetooth;
mod brightness;
pub mod display;
pub mod levels;
pub mod media;
pub mod network;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Wpctl,
    Brightnessctl,
    Ddcutil,
}

impl Tool {
    fn run(self, args: &[&str]) -> Option<String> {
        let (program, timeout) = match self {
            Self::Wpctl => ("wpctl", "0.5s"),
            Self::Brightnessctl => ("brightnessctl", "1.5s"),
            Self::Ddcutil => ("ddcutil", "3s"),
        };
        let output = Command::new("timeout")
            .args(["-k", "0.1s", timeout, program])
            .args(args)
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

fn run_capture(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new("timeout")
        .args(["-k", "0.2s", "2s", program])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        None
    }
}

/// Only sample the hardware. Run this off the UI and bus loops.
pub fn observe() -> Devices {
    observe_with(Tool::run)
}

fn observe_with(mut read: impl FnMut(Tool, &[&str]) -> Option<String>) -> Devices {
    let (sinks, sources) = audio::read_with(&mut read).unwrap_or_default();
    let brightness = brightness::read(&mut read);
    Devices {
        sinks,
        sources,
        brightness,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::brightness::{brightness_percent, ddcutil_brightness_percent};

    #[test]
    fn observations_only_read_and_keep_zero_distinct_from_missing() {
        let devices = observe_with(|program, args| match (program, args) {
            (Tool::Wpctl, ["status"]) => {
                Some("Audio\nSinks:\n* 1. Headphones [vol: 0.00 MUTED]".into())
            }
            (Tool::Brightnessctl, ["-c", "backlight", "-m", "info"]) => {
                Some("panel,backlight,0,0%,255".into())
            }
            _ => panic!("unexpected device command: {program:?} {args:?}"),
        });
        assert_eq!(devices.sinks[0].volume, Some(0.0));
        assert!(devices.sinks[0].muted);
        assert_eq!(devices.brightness, Some(0));
        assert_eq!(observe_with(|_, _| None), Devices::default());
    }

    #[test]
    fn unavailable_audio_does_not_hide_a_valid_backlight() {
        let devices = observe_with(|program, _| {
            (program == Tool::Brightnessctl).then(|| "panel,backlight,5,50%,10".into())
        });
        assert!(devices.sinks.is_empty() && devices.sources.is_empty());
        assert_eq!(devices.brightness, Some(50));
        assert_eq!(brightness_percent("kbd,leds,1,50%,2"), None);
        assert_eq!(brightness_percent("panel,backlight,12,120%,10"), None);
    }

    #[test]
    fn falls_back_to_ddcutil_when_backlight_is_absent() {
        let devices = observe_with(|program, args| match (program, args) {
            (Tool::Ddcutil, ["getvcp", "10", "--terse"]) => Some("VCP 10 C 75 100\n".into()),
            _ => None,
        });
        assert_eq!(devices.brightness, Some(75));
        assert_eq!(ddcutil_brightness_percent("VCP 10 C 0 100"), Some(0));
        assert_eq!(ddcutil_brightness_percent("VCP 10 C 50 200"), Some(25));
        assert_eq!(ddcutil_brightness_percent("VCP 10 C 120 100"), None);
        assert_eq!(ddcutil_brightness_percent("VCP 10 C 10 0"), None);
    }
}
