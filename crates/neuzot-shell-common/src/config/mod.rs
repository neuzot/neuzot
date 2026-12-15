mod schema;
mod ui_config;

pub use schema::{AiConfig, AppConfig, AppsConfig, AppsViewModeConfig, APP_CONFIG_SCHEMA};
pub use ui_config::{
    UI_CONFIG_SCHEMA, UiColorField, UiColors, UiConfig, UiLanguage, UiNumField, load_ui_config,
    save_ui_config, ui_config_path,
};

use std::fs;

use crate::paths;

pub fn config_path() -> std::path::PathBuf {
    paths::rice_config_file("config.json")
}

pub fn load_app_config() -> AppConfig {
    let path = config_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return AppConfig::default();
    };
    match serde_json::from_str::<AppConfig>(&raw) {
        Ok(cfg) => cfg.normalize(),
        Err(e) => {
            eprintln!("[config] invalid {}: {e}; using defaults", path.display());
            AppConfig::default()
        }
    }
}

pub fn save_app_config(cfg: &AppConfig) {
    let mut cfg = cfg.clone().normalize();
    cfg.schema_version = APP_CONFIG_SCHEMA;
    // Keep legacy keys for backward compatibility with older builds/tools.
    cfg.ai_backend_legacy = Some(cfg.ai.backend.clone());
    cfg.agy_model_legacy = Some(cfg.ai.agy_model.clone());
    paths::atomic_write_json(&config_path(), &cfg);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_keys_are_accepted() {
        let raw = r#"{"cliBackend":"agy","agyModel":"gemini-4-neon-low"}"#;
        let cfg: AppConfig = serde_json::from_str(raw).unwrap();
        let cfg = cfg.normalize();
        assert_eq!(cfg.ai.backend, "agy");
        assert_eq!(cfg.ai.agy_model, "gemini-4-neon-low");
    }

    #[test]
    fn files_preferences_keep_legacy_app_settings() {
        let mut cfg: AppConfig = serde_json::from_str(r#"{"apps":{"view_mode":"grid"}}"#).unwrap();
        assert_eq!(cfg.apps.view_mode, AppsViewModeConfig::Grid);
        assert!(cfg.apps.show_search);
        assert!(!cfg.apps.show_hidden && !cfg.apps.preview);
        cfg.apps.view_mode = AppsViewModeConfig::Files;
        cfg.apps.show_search = false;
        cfg.apps.show_hidden = true;
        cfg.apps.preview = true;
        let saved = serde_json::to_string(&cfg).unwrap();
        let loaded: AppConfig = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded.apps.view_mode.as_str(), "files");
        assert!(!loaded.apps.show_search && loaded.apps.show_hidden && loaded.apps.preview);
    }

    #[test]
    fn v2_round_trip_shape() {
        let mut cfg = AppConfig::default();
        cfg.apps.view_mode = AppsViewModeConfig::Grid;
        cfg.ai.backend = "codex".into();
        let json = serde_json::to_string(&cfg).unwrap();
        let loaded: AppConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.normalize().apps.view_mode, AppsViewModeConfig::Grid);
    }
}
