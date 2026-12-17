//! Serialize audio and brightness keys away from the Wayland loop. Never retry a mutation.
use crate::osd::{LevelAction, OsdKind, VolumeInfo};
use smithay_client_toolkit::reexports::calloop::channel;
use std::process::{Command, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

pub struct Update {
    pub id: u64,
    pub info: VolumeInfo,
}

type Request = (u64, LevelAction, Instant);

const MAX_REPEATS: usize = 8;

pub struct Worker {
    tx: mpsc::SyncSender<Request>,
    pending_repeats: Arc<AtomicUsize>,
}

impl Worker {
    fn channel() -> (Self, mpsc::Receiver<Request>) {
        // Leave space for discrete output and microphone mute keys even
        // when a held volume key saturates the adjustment queue.
        let (tx, rx) = mpsc::sync_channel(MAX_REPEATS + 8);
        (
            Self {
                tx,
                pending_repeats: Arc::default(),
            },
            rx,
        )
    }

    pub fn spawn(events: channel::Sender<Update>) -> Self {
        let (worker, rx) = Self::channel();
        let pending = worker.pending_repeats.clone();
        std::thread::spawn(move || {
            while let Ok((id, action, queued)) = rx.recv() {
                if repeatable(action) {
                    pending.fetch_sub(1, Ordering::Relaxed);
                }
                let info = if expired(action, queued.elapsed()) {
                    unavailable(action)
                } else {
                    apply(action, capture).unwrap_or_else(|| unavailable(action))
                };
                if events.send(Update { id, info }).is_err() {
                    break;
                }
            }
        });
        worker
    }

    pub fn queue(&self, id: u64, action: LevelAction) -> Result<(), Update> {
        let failed = || Update {
            id,
            info: unavailable(action),
        };
        let saturated = repeatable(action)
            && self.pending_repeats.fetch_add(1, Ordering::Relaxed) >= MAX_REPEATS;
        if saturated || self.tx.try_send((id, action, Instant::now())).is_err() {
            if repeatable(action) {
                self.pending_repeats.fetch_sub(1, Ordering::Relaxed);
            }
            return Err(failed());
        }
        Ok(())
    }
}

fn repeatable(action: LevelAction) -> bool {
    !matches!(action, LevelAction::Mute | LevelAction::MicMute)
}

// Drop stale held-key repeats after a stall. A missed toggle would invert the
// meaning of the next mute key, so always attempt each accepted toggle once.
fn expired(action: LevelAction, age: Duration) -> bool {
    repeatable(action) && age > Duration::from_millis(750)
}

fn unavailable(action: LevelAction) -> VolumeInfo {
    VolumeInfo {
        kind: if matches!(
            action,
            LevelAction::BrightnessUp | LevelAction::BrightnessDown | LevelAction::BrightnessShow
        ) {
            OsdKind::Brightness
        } else if action == LevelAction::MicMute {
            OsdKind::Source
        } else {
            OsdKind::Sink
        },
        level: 0.0,
        muted: false,
        unavailable: true,
    }
}

pub(super) fn wpctl(args: &[&str]) -> Option<String> {
    capture("wpctl", args)
}

fn capture(program: &str, args: &[&str]) -> Option<String> {
    // The same coreutils timeout utility is used by the Bluetooth probes.
    let timeout = if program == "brightnessctl" {
        "1.5s"
    } else {
        "0.5s"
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

fn read_level(kind: OsdKind, line: &str) -> Option<VolumeInfo> {
    let mut parts = line.strip_prefix("Volume:")?.split_whitespace();
    let level = parts.next()?.parse::<f32>().ok()?;
    if !level.is_finite() || level < 0.0 {
        return None;
    }
    Some(VolumeInfo {
        kind,
        level: level.min(1.5),
        muted: parts.any(|field| field == "[MUTED]"),
        unavailable: false,
    })
}

pub fn standalone(action: LevelAction) {
    crate::osd::report(apply(action, capture).unwrap_or_else(|| unavailable(action)));
}

fn brightness_percent(raw: &str) -> Option<u8> {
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

fn apply(
    action: LevelAction,
    mut run: impl FnMut(&str, &[&str]) -> Option<String>,
) -> Option<VolumeInfo> {
    let kind = unavailable(action).kind;
    let target = if kind == OsdKind::Source {
        "@DEFAULT_AUDIO_SOURCE@"
    } else {
        "@DEFAULT_AUDIO_SINK@"
    };
    match action {
        LevelAction::VolumeUp => {
            // The control panel permits amplification. A capped increase must
            // neither lower an amplified output nor enable amplification itself.
            let current = read_level(kind, &run("wpctl", &["get-volume", target])?)?;
            if current.level >= 1.0 {
                return Some(current);
            }
            run("wpctl", &["set-volume", "-l", "1.0", target, "5%+"])?;
        }
        LevelAction::VolumeDown => {
            run("wpctl", &["set-volume", target, "5%-"])?;
        }
        LevelAction::Mute | LevelAction::MicMute => {
            run("wpctl", &["set-mute", target, "toggle"])?;
        }
        LevelAction::BrightnessUp | LevelAction::BrightnessDown | LevelAction::BrightnessShow => {
            if action != LevelAction::BrightnessShow {
                let step = if action == LevelAction::BrightnessUp {
                    "+5%"
                } else {
                    "5%-"
                };
                run("brightnessctl", &["-c", "backlight", "set", step])?;
            }
            let raw = run("brightnessctl", &["-c", "backlight", "-m", "info"])?;
            return Some(VolumeInfo {
                kind,
                level: f32::from(brightness_percent(&raw)?) / 100.0,
                muted: false,
                unavailable: false,
            });
        }
        LevelAction::VolumeShow => {}
    }
    read_level(kind, &run("wpctl", &["get-volume", target])?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_volume_key_leaves_room_for_discrete_mute_keys() {
        let (worker, rx) = Worker::channel();
        for i in 0..MAX_REPEATS {
            assert!(worker.queue(i as u64, LevelAction::VolumeUp).is_ok());
        }
        assert!(worker.queue(98, LevelAction::VolumeDown).is_err());
        assert!(worker.queue(99, LevelAction::MicMute).is_ok());
        assert!(worker.queue(100, LevelAction::Mute).is_ok());
        let actions = rx
            .try_iter()
            .skip(MAX_REPEATS)
            .map(|v| v.1)
            .collect::<Vec<_>>();
        assert_eq!(actions, [LevelAction::MicMute, LevelAction::Mute]);
    }

    #[test]
    fn a_delayed_mute_is_not_a_held_volume_step() {
        let delay = Duration::from_secs(2);
        assert!(expired(LevelAction::VolumeUp, delay));
        assert!(expired(LevelAction::VolumeDown, delay));
        assert!(expired(LevelAction::BrightnessUp, delay));
        assert!(!expired(LevelAction::Mute, delay));
        assert!(!expired(LevelAction::MicMute, delay));
    }

    #[test]
    fn brightness_uses_backlight_percentage_and_never_repeats_a_step() {
        for (action, step) in [
            (LevelAction::BrightnessUp, Some("+5%")),
            (LevelAction::BrightnessDown, Some("5%-")),
            (LevelAction::BrightnessShow, None),
        ] {
            let mut expected = step;
            let info = apply(action, |program, args| {
                assert_eq!(program, "brightnessctl");
                if let Some(value) = expected.take() {
                    assert_eq!(args, ["-c", "backlight", "set", value]);
                    Some(String::new())
                } else {
                    assert_eq!(args, ["-c", "backlight", "-m", "info"]);
                    Some("intel,backlight,420,42%,1000".into())
                }
            })
            .unwrap();
            assert_eq!(info.kind, OsdKind::Brightness);
            assert_eq!(info.level, 0.42);
        }
        assert_eq!(brightness_percent("intel,backlight,420,101%,1000"), None);
        assert_eq!(brightness_percent("kbd,leds,1,50%,2"), None);
        let mut calls = 0;
        assert!(
            apply(LevelAction::BrightnessUp, |_, _| {
                calls += 1;
                None
            })
            .is_none()
        );
        assert_eq!(calls, 1);
    }

    #[test]
    fn no_mutation_on_amplified_or_invalid_output() {
        for sample in ["Volume: 1.10", "Volume: NaN", "Volume: -2", "error"] {
            let result = apply(LevelAction::VolumeUp, |program, args| {
                assert_eq!(program, "wpctl");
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
                assert_eq!(program, "wpctl");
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
            assert_eq!(program, "wpctl");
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
        assert_eq!(info.kind, OsdKind::Source);
        assert_eq!(info.level, 0.45);
    }
}
