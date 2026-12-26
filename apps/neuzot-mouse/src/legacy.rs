//! Compatibility for the old editor and translation popup only.
//! The input daemon never reads or writes this file.

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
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

fn enabled() -> bool { true }

// Frozen compatibility format for the old editor. The daemon's defaults
// and ranges are owned by the Bindings and PingDial definition files.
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
    fn valid(self) -> bool {
        (1..=80).contains(&self.open_px)
            && (50..=1000).contains(&self.hold_ms)
            && (5..=150).contains(&self.dead_px)
            && (100..=1200).contains(&self.side_ms)
            && self.browser.iter().all(|&id| id < 10)
    }
}

fn path() -> std::io::Result<std::path::PathBuf> {
    Ok(std::env::home_dir()
        .ok_or_else(|| std::io::Error::other(neuzot_ui::UiLanguage::current().pick("홈 폴더 없음", "Home folder not found")))?
        .join(".config/neuzot/mouse.json"))
}

/// An unrelated invalid mouse field must not override the user's popup switch.
pub fn popup_enabled() -> std::io::Result<bool> {
    #[derive(serde::Deserialize)]
    struct Popup {
        #[serde(default = "enabled")]
        popup_enabled: bool,
    }

    match std::fs::read(path()?) {
        Ok(bytes) => Ok(serde_json::from_slice::<Popup>(&bytes)?.popup_enabled),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}

pub fn load() -> std::io::Result<Settings> {
    match std::fs::read(path()?) {
        Ok(bytes) => {
            let s: Settings = serde_json::from_slice(&bytes)?;
            if s.valid() {
                Ok(s)
            } else {
                Err(std::io::Error::other(neuzot_ui::UiLanguage::current().pick("설정 범위 오류", "Settings out of range")))
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(DEFAULT),
        Err(e) => Err(e),
    }
}

pub fn save(s: Settings) -> std::io::Result<()> {
    use std::io::Write;
    if !s.valid() {
        return Err(std::io::Error::other(neuzot_ui::UiLanguage::current().pick("설정 범위 오류", "Settings out of range")));
    }
    let file = path()?;
    std::fs::create_dir_all(file.parent().unwrap())?;
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    let mut out = std::fs::File::create_new(&tmp)?;
    let result = out
        .write_all(&serde_json::to_vec_pretty(&s)?)
        .and_then(|_| std::fs::rename(&tmp, file));
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_settings_enable_both_modules() {
        let mut v = serde_json::to_value(DEFAULT).unwrap();
        let obj = v.as_object_mut().unwrap();
        obj.remove("dial_enabled");
        obj.remove("popup_enabled");
        let legacy: Settings = serde_json::from_value(v).unwrap();
        assert!(legacy == DEFAULT);
        for (dial_enabled, popup_enabled) in [(true, false), (false, true), (false, false)] {
            let cfg = Settings { dial_enabled, popup_enabled, ..legacy };
            assert!(cfg.valid());
            assert!(serde_json::from_value::<Settings>(serde_json::to_value(cfg).unwrap()).unwrap() == cfg);
        }
    }
    #[test]
    fn validate_settings() {
        let mut edited = DEFAULT;
        edited.browser.swap(2, 6);
        edited.hold_ms = 440;
        let bytes = serde_json::to_vec_pretty(&edited).unwrap();
        assert!(serde_json::from_slice::<Settings>(&bytes).unwrap() == edited);
        assert!(DEFAULT.valid());
        assert!(Settings { browser: [9; 8], ..DEFAULT }.valid());
        assert!(
            !Settings {
                browser: [10; 8],
                ..DEFAULT
            }
            .valid()
        );
        assert!(
            !Settings {
                hold_ms: 0,
                ..DEFAULT
            }
            .valid()
        );
    }
}
