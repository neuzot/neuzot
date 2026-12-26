//! The deployed popup reads the old editor's complete mouse.json. Keep that
//! contract for the popup switch and the explicit import of mouse bindings.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use neuzot_shell_common::config::update_json;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "enabled")]
    pub dial_enabled: bool,
    #[serde(default = "enabled")]
    pub popup_enabled: bool,
    pub open_px: u16,
    pub hold_ms: u64,
    pub dead_px: u16,
    pub side_ms: u64,
    pub browser: [usize; 8],
}

fn enabled() -> bool {
    true
}

// Frozen compatibility values, not the defaults for new installations.
pub const DEFAULT: Settings = Settings {
    dial_enabled: true,
    popup_enabled: true,
    open_px: 47,
    hold_ms: 150,
    dead_px: 35,
    side_ms: 200,
    browser: [0, 1, 2, 3, 4, 5, 6, 7],
};

impl Settings {
    fn validate(self) -> io::Result<Self> {
        if (1..=80).contains(&self.open_px)
            && (50..=1000).contains(&self.hold_ms)
            && (5..=150).contains(&self.dead_px)
            && (100..=1200).contains(&self.side_ms)
            && self.browser.iter().all(|&id| id < 10)
        {
            Ok(self)
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "mouse.json settings out of range",
            ))
        }
    }
}

fn path() -> io::Result<PathBuf> {
    // The old editor always used HOME, even with XDG_CONFIG_HOME set.
    Ok(std::env::home_dir()
        .ok_or_else(|| io::Error::other("HOME unavailable"))?
        .join(".config/neuzot/mouse.json"))
}

fn read(path: &Path) -> io::Result<Settings> {
    serde_json::from_slice::<Settings>(&fs::read(path)?)?.validate()
}

pub fn load() -> io::Result<Settings> {
    Ok(load_existing()?.unwrap_or(DEFAULT))
}

pub fn load_existing() -> io::Result<Option<Settings>> {
    match read(&path()?) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        other => other.map(Some),
    }
}

/// An unrelated invalid mouse field must not override the user's popup switch.
pub fn popup_enabled() -> io::Result<bool> {
    #[derive(Deserialize)]
    struct Popup {
        #[serde(default = "enabled")]
        popup_enabled: bool,
    }
    match fs::read(path()?) {
        Ok(bytes) => Ok(serde_json::from_slice::<Popup>(&bytes)?.popup_enabled),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(DEFAULT.popup_enabled),
        Err(e) => Err(e),
    }
}

fn check_write_path(file: &Path) -> io::Result<()> {
    // Check the legacy file and both directory components under HOME.
    for part in file.ancestors().take(3) {
        match part.symlink_metadata() {
            Ok(metadata) if metadata.is_symlink() || (part == file && !metadata.is_file()) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{} [popup_enabled] unexpected file type", part.display()),
                ));
            }
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// Compare only the edited key. Other editors may have changed unrelated
/// fields, including extensions the old editor does not understand.
pub fn set_popup_enabled(previous: bool, enabled: bool) -> io::Result<()> {
    let file = path()?;
    check_write_path(&file)?;
    update_json(file.clone(), |raw| {
        check_write_path(&file)?;
        // update_json represents a missing file as {}. An existing {} is
        // instead a broken legacy file and must not be silently replaced.
        // Parse the original bytes too. A generic JSON object silently
        // collapses duplicate fields which the deployed reader rejects.
        let latest = match read(&file) {
            Ok(settings) => settings,
            Err(e) if e.kind() == io::ErrorKind::NotFound && raw == &serde_json::json!({}) => {
                *raw = serde_json::to_value(DEFAULT)?;
                DEFAULT
            }
            Err(e) => return Err(e),
        };
        if latest.popup_enabled != previous
            || latest != serde_json::from_value::<Settings>(raw.clone())?
        {
            return Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                format!(
                    "{} [popup_enabled] changed in another editor",
                    file.display()
                ),
            ));
        }
        raw["popup_enabled"] = enabled.into();
        Ok(())
    })?;

    // Do not claim success if the installed popup would reject the file.
    if read(&file)?.popup_enabled != enabled {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            format!("{} [popup_enabled] changed during save", file.display()),
        ));
    }
    Ok(())
}
