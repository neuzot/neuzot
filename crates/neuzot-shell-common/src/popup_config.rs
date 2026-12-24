use std::path::PathBuf;
use serde::{Deserialize, Serialize};
pub const POPUP_WIDTH: u32 = 640;
pub const POPUP_HEIGHT: u32 = 320;

#[derive(Debug, Clone, Serialize, Deserialize)]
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

impl PopupTranslateConfig {
    pub fn path() -> PathBuf {
        crate::paths::rice_config_file("translate_popup.json")
    }

    pub fn load() -> Self {
        let path = Self::path();
        if let Ok(raw) = std::fs::read_to_string(&path) {
            return match serde_json::from_str::<Self>(&raw) {
                Ok(cfg) => cfg,
                Err(e) => {
                    eprintln!("[config] invalid {}: {e}; using defaults", path.display());
                    Self::default()
                }
            };
        }
        if !path.exists() {
            let def = Self::default();
            def.save();
            return def;
        }
        Self::default()
    }

    pub fn save(&self) {
        crate::paths::atomic_write_json(&Self::path(), self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
