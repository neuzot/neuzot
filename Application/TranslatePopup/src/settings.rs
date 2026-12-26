use std::{io, path::PathBuf};

use neuzot_shell_common::{
    config::update_json,
    paths,
    translate_state::{TargetLang, TranslateMode, TranslateTone},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub const POPUP_WIDTH: u32 = 640;
pub const POPUP_HEIGHT: u32 = 320;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PopupTranslateConfig {
    pub mode: String,   // "auto" | "fast" | "papago" | "deep" | "wiki"
    pub target: String, // "auto" | "en" | "ko" | "ja"
    pub tone: String,   // "default" | "formal" | "tech" | "casual"
    pub alt_mode: bool,
    pub font_size: f32,
    pub large_chrome: bool,
    pub width: u32,
    pub height: u32,
    pub use_glossary: bool,
}

impl Default for PopupTranslateConfig {
    fn default() -> Self {
        Self {
            mode: "auto".to_string(),
            target: "auto".to_string(),
            tone: "default".to_string(),
            alt_mode: false,
            font_size: 26.0,
            large_chrome: false,
            width: POPUP_WIDTH,
            height: POPUP_HEIGHT,
            use_glossary: true,
        }
    }
}

/// An unrelated invalid mouse field must not override the user's popup switch.
pub fn popup_enabled() -> std::io::Result<bool> {
    #[derive(serde::Deserialize)]
    struct Popup {
        #[serde(default = "enabled")]
        popup_enabled: bool,
    }

    fn enabled() -> bool {
        true
    }

    // The old editor always writes under HOME, even with XDG_CONFIG_HOME set.
    let home = std::env::home_dir().ok_or_else(|| std::io::Error::other("HOME unavailable"))?;
    match std::fs::read(home.join(".config/neuzot/mouse.json")) {
        Ok(bytes) => Ok(serde_json::from_slice::<Popup>(&bytes)?.popup_enabled),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}

impl PopupTranslateConfig {
    pub fn path() -> PathBuf {
        paths::config_path("translate_popup.json")
    }

    pub fn load() -> Self {
        let path = Self::path();
        match std::fs::read(&path).and_then(|raw| Ok(serde_json::from_slice(&raw)?)) {
            Ok(cfg) => cfg,
            Err(e) => {
                if e.kind() != io::ErrorKind::NotFound {
                    eprintln!("[translate-popup] cannot read {}: {e}", path.display());
                }
                Self::default()
            }
        }
    }

    /// Apply only this edit to the locked, latest file, including unknown fields.
    /// Return the merged configuration so both editors see concurrent changes.
    pub fn save_changes(&self, previous: &Self) -> io::Result<Self> {
        let mut merged = None;
        update_json(Self::path(), |raw| {
            merged = Some(self.merge_changes(previous, raw)?);
            Ok(())
        })?;
        merged.ok_or_else(|| io::Error::other("popup settings update did not run"))
    }

    fn merge_changes(&self, previous: &Self, raw: &mut Value) -> io::Result<Self> {
        // Compare typed values so omitted defaults and legacy integer font sizes
        // compare equal to their in-memory counterparts.
        let latest: Self = serde_json::from_value(raw.clone())?;
        let latest = serde_json::to_value(latest)?;
        let before = serde_json::to_value(previous)?;
        let edited = serde_json::to_value(self)?;
        let fields = edited.as_object().ok_or(io::ErrorKind::InvalidData)?;
        for (key, value) in fields {
            if *value == before[key] {
                continue;
            }
            if latest[key] != before[key] {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    format!("translate_popup.json [{key}] changed in another editor"),
                ));
            }
            raw[key] = value.clone();
        }
        Ok(serde_json::from_value(raw.clone())?)
    }

    pub fn cycle_popup_mode(&mut self) {
        self.mode = TranslateMode::parse_or_default(&self.mode)
            .cycle()
            .as_str()
            .to_string();
    }

    pub fn cycle_popup_target(&mut self) {
        self.target = TargetLang::parse_or_default(&self.target)
            .cycle()
            .as_str()
            .to_string();
    }

    pub fn cycle_popup_tone(&mut self) {
        self.tone = TranslateTone::parse_or_default(&self.tone)
            .cycle()
            .as_str()
            .to_string();
    }

    pub fn cycle_popup_size(&mut self) {
        let nw = match self.width {
            w if w < 640 => 640,
            w if w < 800 => 800,
            w if w < 1000 => 1000,
            _ => 480,
        };
        self.width = nw;
    }

    pub fn toggle_alt(&mut self) {
        self.alt_mode = !self.alt_mode;
    }

    pub fn toggle_glossary(&mut self) {
        self.use_glossary = !self.use_glossary;
    }

    pub fn toggle_large_chrome(&mut self) {
        self.large_chrome = !self.large_chrome;
    }

    pub fn adjust_font(&mut self, increase: bool) {
        let step = if increase { 2.0 } else { -2.0 };
        self.font_size = (self.font_size + step).clamp(14.0, 44.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shares_the_neuzot_config_directory() {
        assert_eq!(
            PopupTranslateConfig::path(),
            paths::config_home().join("neuzot/translate_popup.json")
        );
    }

    #[test]
    fn edit_preserves_concurrent_and_unknown_fields() {
        let previous = PopupTranslateConfig::default();
        let mut edited = previous.clone();
        edited.cycle_popup_mode();
        let mut latest = json!({"target":"ja", "font_size":26, "extension":{"v":1}});
        let merged = edited.merge_changes(&previous, &mut latest).unwrap();
        assert_eq!(merged.target, "ja");
        assert_eq!(
            latest,
            json!({"target":"ja", "font_size":26, "extension":{"v":1}, "mode":"fast"})
        );
    }

    #[test]
    fn same_key_changed_by_an_older_editor_is_rejected() {
        let previous = PopupTranslateConfig::default();
        let mut edited = previous.clone();
        edited.cycle_popup_mode();
        let mut old_drawer = previous.clone();
        old_drawer.mode = "deep".into();
        let mut latest = serde_json::to_value(old_drawer).unwrap();
        let err = edited.merge_changes(&previous, &mut latest).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        assert_eq!(latest["mode"], "deep");
    }

    #[test]
    fn large_chrome_is_opt_in_and_retains_existing_font_sizes() {
        let mut cfg: PopupTranslateConfig = serde_json::from_str(r#"{"font_size": 32}"#).unwrap();
        assert_eq!(cfg.font_size, 32.0);
        assert!(!cfg.large_chrome);
        cfg.large_chrome = true;
        let cfg: PopupTranslateConfig =
            serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert!(cfg.large_chrome);
        assert_eq!(cfg.font_size, 32.0);
    }
}
