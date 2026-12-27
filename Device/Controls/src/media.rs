//! Player status and transport controls via playerctl.
use crate::run_capture;
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaSnapshot {
    pub status: String,
    pub player: String,
    pub title: String,
    pub artist: String,
}

pub fn probe() -> Option<MediaSnapshot> {
    let raw = run_capture(
        "playerctl",
        &[
            "metadata",
            "--format",
            "{{status}}\t{{playerName}}\t{{title}}\t{{artist}}",
        ],
    )?;
    let line = raw.lines().next()?.trim();
    if line.is_empty() {
        return None;
    }
    let parts: Vec<&str> = line.split('\t').collect();
    if parts.len() < 3 {
        return None;
    }
    Some(MediaSnapshot {
        status: parts[0].trim().to_string(),
        player: parts[1].trim().to_string(),
        title: parts[2].trim().to_string(),
        artist: parts.get(3).map(|s| s.trim()).unwrap_or("").to_string(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaAction {
    Previous,
    PlayPause,
    Next,
}

pub fn command(action: MediaAction) -> bool {
    let arg = match action {
        MediaAction::Previous => "previous",
        MediaAction::PlayPause => "play-pause",
        MediaAction::Next => "next",
    };
    Command::new("playerctl")
        .arg(arg)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}
