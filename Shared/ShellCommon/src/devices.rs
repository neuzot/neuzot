//! Device command timeouts and read-only hardware observations.
use neuzot_proto::desktop::{AudioNode, Devices};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Wpctl,
    Brightnessctl,
    Ddcutil,
}

impl Tool {
    pub fn run(self, args: &[&str]) -> Option<String> {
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

/// Only sample the hardware. Run this off the UI and bus loops.
pub fn observe() -> Devices {
    observe_with(Tool::run)
}

fn observe_with(mut read: impl FnMut(Tool, &[&str]) -> Option<String>) -> Devices {
    let (sinks, sources) = read(Tool::Wpctl, &["status"])
        .map(|raw| parse_wpctl_status(&raw))
        .unwrap_or_default();
    let brightness = read(Tool::Brightnessctl, &["-c", "backlight", "-m", "info"])
        .and_then(|raw| brightness_percent(&raw))
        .or_else(|| {
            read(Tool::Ddcutil, &["getvcp", "10", "--terse"])
                .and_then(|raw| ddcutil_brightness_percent(&raw))
        });
    Devices {
        sinks,
        sources,
        brightness,
    }
}

pub fn ddcutil_brightness_percent(raw: &str) -> Option<u8> {
    for line in raw.lines() {
        let mut parts = line.split_whitespace();
        if parts.next() != Some("VCP") || parts.next() != Some("10") || parts.next() != Some("C") {
            continue;
        }
        let cur: u32 = parts.next()?.parse().ok()?;
        let max: u32 = parts.next()?.parse().ok()?;
        if max == 0 || cur > max {
            return None;
        }
        let pct = ((cur * 100) + (max / 2)) / max;
        return u8::try_from(pct).ok().filter(|v| *v <= 100);
    }
    None
}

pub fn brightness_percent(raw: &str) -> Option<u8> {
    let mut fields = raw.lines().next()?.split(',');
    if fields.nth(1)? != "backlight" {
        return None;
    }
    fields
        .nth(1)?
        .strip_suffix('%')?
        .parse()
        .ok()
        .filter(|v| *v <= 100)
}

pub fn parse_wpctl_status(raw: &str) -> (Vec<AudioNode>, Vec<AudioNode>) {
    let mut sinks = Vec::new();
    let mut sources = Vec::new();
    let mut in_audio = false;
    let mut section = 0u8; // 1 = sinks, 2 = sources

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed == "Audio" {
            in_audio = true;
            section = 0;
            continue;
        }
        if in_audio && (trimmed == "Video" || trimmed == "Settings") {
            break;
        }
        if !in_audio {
            continue;
        }
        if trimmed.contains("Sinks:") {
            section = 1;
            continue;
        }
        if trimmed.contains("Sources:") {
            section = 2;
            continue;
        }
        if trimmed.contains("Filters:")
            || trimmed.contains("Streams:")
            || trimmed.contains("Devices:")
        {
            section = 0;
            continue;
        }
        if section == 0 {
            continue;
        }

        // Strip tree drawing characters (`│`, `├`, `└`, `─`)
        let clean = trimmed.trim_start_matches(['│', '├', '└', '─', ' ']).trim();
        if clean.is_empty() {
            continue;
        }
        let (is_default, rest) = if let Some(r) = clean.strip_prefix('*') {
            (true, r.trim_start())
        } else {
            (false, clean)
        };

        let Some((id_str, after_dot)) = rest.split_once('.') else {
            continue;
        };
        let Ok(id) = id_str.trim().parse::<u32>() else {
            continue;
        };

        let mut name_part = after_dot.trim();
        let mut volume = None;
        let mut muted = false;

        if let Some(vol_idx) = name_part.rfind("[vol:") {
            let meta = &name_part[vol_idx..];
            name_part = name_part[..vol_idx].trim();
            muted = meta.contains("MUTED");
            if let Some(after_vol) = meta.strip_prefix("[vol:") {
                let num_str = after_vol
                    .trim_start()
                    .split(|c: char| c.is_whitespace() || c == ']')
                    .next()
                    .unwrap_or_default();
                if let Ok(v) = num_str.parse::<f32>()
                    && v.is_finite()
                    && v >= 0.0
                {
                    volume = Some(v.min(1.5));
                }
            }
        }

        let node = AudioNode {
            id,
            name: name_part.split_whitespace().collect::<Vec<_>>().join(" "),
            volume,
            muted,
            is_default,
        };
        if section == 1 {
            sinks.push(node);
        } else if section == 2 {
            sources.push(node);
        }
    }

    (sinks, sources)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_or_invalid_audio_samples_are_not_confirmed_levels() {
        let (sinks, sources) = parse_wpctl_status(
            "Audio\nSinks:\n1. No data\n2. Bad [vol: NaN]\nSources:\n3. Mic [vol: 0.50 MUTED]",
        );
        assert_eq!(sinks.len(), 2);
        assert!(sinks.iter().all(|node| node.volume.is_none()));
        assert!(sources[0].volume == Some(0.50) && sources[0].muted);
    }

    #[test]
    fn parses_real_wpctl_status_output() {
        let sample = r#"
Audio
 ├─ Sinks:
 │      53. TU102 High Definition Audio Controller (HDMI) [vol: 0.40]
 │  *   54. 내장 오디오  아날로그 스테레오  [vol: 0.45 MUTED]
 │
 ├─ Sources:
 │  *   55. 내장 오디오  아날로그 스테레오  [vol: 1.00]
 │
 └─ Streams:
Video
"#;
        let (sinks, sources) = parse_wpctl_status(sample);
        assert_eq!(sinks.len(), 2);
        assert_eq!(sinks[0].id, 53);
        assert!(!sinks[0].is_default);
        assert_eq!(sinks[0].volume, Some(0.40));
        assert_eq!(sinks[1].id, 54);
        assert!(sinks[1].is_default);
        assert!(sinks[1].muted);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].id, 55);
    }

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
