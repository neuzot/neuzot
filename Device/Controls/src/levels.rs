//! Default output, microphone and brightness key actions.
use crate::{Tool, brightness};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelKind {
    Sink,
    Source,
    Brightness,
}

#[derive(Debug, Clone, Copy)]
pub struct LevelInfo {
    pub kind: LevelKind,
    pub level: f32,
    pub muted: bool,
    pub unavailable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelAction {
    VolumeUp,
    VolumeDown,
    Mute,
    MicMute,
    VolumeShow,
    BrightnessUp,
    BrightnessDown,
    BrightnessShow,
}

pub fn execute(action: LevelAction) -> LevelInfo {
    apply(action, Tool::run).unwrap_or_else(|| unavailable(action))
}

pub fn unavailable(action: LevelAction) -> LevelInfo {
    LevelInfo {
        kind: if matches!(
            action,
            LevelAction::BrightnessUp | LevelAction::BrightnessDown | LevelAction::BrightnessShow
        ) {
            LevelKind::Brightness
        } else if action == LevelAction::MicMute {
            LevelKind::Source
        } else {
            LevelKind::Sink
        },
        level: 0.0,
        muted: false,
        unavailable: true,
    }
}

fn read_level(kind: LevelKind, line: &str) -> Option<LevelInfo> {
    let mut parts = line.strip_prefix("Volume:")?.split_whitespace();
    let level = parts.next()?.parse::<f32>().ok()?;
    if !level.is_finite() || level < 0.0 {
        return None;
    }
    Some(LevelInfo {
        kind,
        level: level.min(1.5),
        muted: parts.any(|field| field == "[MUTED]"),
        unavailable: false,
    })
}

fn apply(
    action: LevelAction,
    mut run: impl FnMut(Tool, &[&str]) -> Option<String>,
) -> Option<LevelInfo> {
    let kind = unavailable(action).kind;
    let target = if kind == LevelKind::Source {
        "@DEFAULT_AUDIO_SOURCE@"
    } else {
        "@DEFAULT_AUDIO_SINK@"
    };
    match action {
        LevelAction::VolumeUp => {
            // The control panel permits amplification. A capped increase must
            // neither lower an amplified output nor enable amplification itself.
            let current = read_level(kind, &run(Tool::Wpctl, &["get-volume", target])?)?;
            if current.level >= 1.0 {
                return Some(current);
            }
            run(Tool::Wpctl, &["set-volume", "-l", "1.0", target, "5%+"])?;
        }
        LevelAction::VolumeDown => {
            run(Tool::Wpctl, &["set-volume", target, "5%-"])?;
        }
        LevelAction::Mute | LevelAction::MicMute => {
            run(Tool::Wpctl, &["set-mute", target, "toggle"])?;
        }
        LevelAction::BrightnessUp | LevelAction::BrightnessDown | LevelAction::BrightnessShow => {
            let pct = brightness::apply(action, &mut run)?;
            return Some(LevelInfo {
                kind,
                level: f32::from(pct) / 100.0,
                muted: false,
                unavailable: false,
            });
        }
        LevelAction::VolumeShow => {}
    }
    read_level(kind, &run(Tool::Wpctl, &["get-volume", target])?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brightness_uses_backlight_percentage_and_never_repeats_a_step() {
        for (action, step) in [
            (LevelAction::BrightnessUp, Some("+5%")),
            (LevelAction::BrightnessDown, Some("5%-")),
            (LevelAction::BrightnessShow, None),
        ] {
            let mut expected = step;
            let info = apply(action, |program, args| {
                assert_eq!(program, Tool::Brightnessctl);
                if let Some(value) = expected.take() {
                    assert_eq!(args, ["-c", "backlight", "set", value]);
                    Some(String::new())
                } else {
                    assert_eq!(args, ["-c", "backlight", "-m", "info"]);
                    Some("intel,backlight,420,42%,1000".into())
                }
            })
            .unwrap();
            assert_eq!(info.kind, LevelKind::Brightness);
            assert_eq!(info.level, 0.42);
        }
        let mut calls = Vec::new();
        assert!(
            apply(LevelAction::BrightnessUp, |tool, _| {
                calls.push(tool);
                None
            })
            .is_none()
        );
        assert_eq!(calls, [Tool::Brightnessctl, Tool::Ddcutil]);
    }

    #[test]
    fn brightness_falls_back_to_ddcutil_for_external_monitors() {
        let mut set_value = None;
        let info = apply(LevelAction::BrightnessDown, |tool, args| {
            match (tool, args) {
                (Tool::Brightnessctl, _) => None,
                (Tool::Ddcutil, ["getvcp", "10", "--terse"]) => Some("VCP 10 C 80 100\n".into()),
                (Tool::Ddcutil, ["setvcp", "10", val]) => {
                    set_value = Some((*val).to_string());
                    Some(String::new())
                }
                _ => panic!("unexpected call: {tool:?} {args:?}"),
            }
        })
        .unwrap();
        assert_eq!(set_value.as_deref(), Some("75"));
        assert_eq!(info.kind, LevelKind::Brightness);
        assert_eq!(info.level, 0.75);
    }

    #[test]
    fn audio_commands_write_once_and_report_the_measured_result() {
        for (action, expected) in [
            (LevelAction::VolumeUp, Some("set-volume")),
            (LevelAction::VolumeDown, Some("set-volume")),
            (LevelAction::Mute, Some("set-mute")),
            (LevelAction::MicMute, Some("set-mute")),
            (LevelAction::VolumeShow, None),
        ] {
            let mut writes = Vec::new();
            let info = apply(action, |program, args| {
                assert_eq!(program, Tool::Wpctl);
                if args[0] == "get-volume" {
                    Some("Volume: 0.00 [MUTED]".into())
                } else {
                    writes.push(args[0].to_owned());
                    Some(String::new())
                }
            })
            .unwrap();
            assert_eq!(writes, expected.into_iter().collect::<Vec<_>>());
            assert_eq!(info.level, 0.);
            assert!(info.muted && !info.unavailable);
        }
    }

    #[test]
    fn a_failed_read_after_a_write_never_retries_the_change() {
        let mut writes = 0;
        let result = apply(LevelAction::Mute, |_, args| {
            if args[0] == "get-volume" {
                return None;
            }
            writes += 1;
            Some(String::new())
        });
        assert!(result.is_none());
        assert_eq!(writes, 1);
    }

    #[test]
    fn no_mutation_on_amplified_or_invalid_output() {
        for sample in ["Volume: 1.10", "Volume: NaN", "Volume: -2", "error"] {
            let result = apply(LevelAction::VolumeUp, |program, args| {
                assert_eq!(program, Tool::Wpctl);
                assert_eq!(args, ["get-volume", "@DEFAULT_AUDIO_SINK@"]);
                Some(sample.into())
            });
            assert_eq!(
                result.map(|v| v.level),
                (sample == "Volume: 1.10").then_some(1.1)
            );
        }
    }

    #[test]
    fn failed_mute_does_not_retry_or_report_the_previous_level() {
        let mut calls = 0;
        assert!(
            apply(LevelAction::Mute, |program, args| {
                assert_eq!(program, Tool::Wpctl);
                assert_eq!(args, ["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"]);
                calls += 1;
                None
            })
            .is_none()
        );
        assert_eq!(calls, 1);
    }

    #[test]
    fn mic_feedback_uses_source_and_confirmed_state() {
        let info = apply(LevelAction::MicMute, |program, args| {
            assert_eq!(program, Tool::Wpctl);
            assert_eq!(args[1], "@DEFAULT_AUDIO_SOURCE@");
            Some(
                if args[0] == "get-volume" {
                    "Volume: 0.45 [MUTED]"
                } else {
                    ""
                }
                .into(),
            )
        })
        .unwrap();
        assert!(info.muted && !info.unavailable);
        assert_eq!(info.kind, LevelKind::Source);
        assert_eq!(info.level, 0.45);
    }
}
