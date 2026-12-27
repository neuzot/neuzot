//! Frozen input format for the one-time Mouse and PingDial import.

use serde::Deserialize;
use std::{fs, io};

#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Settings {
    #[serde(default = "enabled")]
    pub dial_enabled: bool,
    pub open_px: u16,
    pub hold_ms: u64,
    pub dead_px: u16,
    pub side_ms: u64,
    pub browser: [usize; 8],
}

fn enabled() -> bool {
    true
}

#[cfg(test)]
pub const DEFAULT: Settings = Settings {
    dial_enabled: true,
    open_px: 47,
    hold_ms: 150,
    dead_px: 35,
    side_ms: 200,
    browser: [0, 1, 2, 3, 4, 5, 6, 7],
};

/// Both destination schemas check ranges and command IDs before any write.
pub fn load_existing() -> io::Result<Option<Settings>> {
    // The old editor always used HOME, even with XDG_CONFIG_HOME set.
    let path = std::env::home_dir()
        .ok_or_else(|| io::Error::other("HOME unavailable"))?
        .join(".config/neuzot/mouse.json");
    match fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
