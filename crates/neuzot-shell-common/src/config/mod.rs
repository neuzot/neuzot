mod schema;
mod ui_config;

pub use schema::{APP_CONFIG_SCHEMA, AiConfig, AppConfig, AppsConfig, AppsViewModeConfig};
pub use ui_config::{
    UI_CONFIG_SCHEMA, UiColorField, UiColors, UiConfig, UiLanguage, UiNumField, load_ui_config,
    save_ui_config, ui_config_path,
};

use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
};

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

/// Serialize the read/modify/rename sequence across the drawer, popup and
/// KeyHub. Lock a stable sibling: the JSON inode changes on every rename.
pub fn update_json(
    path: PathBuf,
    change: impl FnOnce(&mut Value) -> io::Result<()>,
) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path.with_extension("json.lock"))?;
    lock.lock()?;
    let mut data = match fs::read(&path) {
        Ok(b) => serde_json::from_slice::<Value>(&b)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e),
    };
    if !data.is_object() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    change(&mut data)?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::File::options()
        .create_new(true)
        .mode(0o600)
        .write(true)
        .open(&temp)?;
    let result = file
        .write_all(&serde_json::to_vec_pretty(&data)?)
        .and_then(|_| fs::rename(&temp, &path));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn merge_config(saved: &mut Value, patch: Value) {
    if let (Some(obj), Value::Object(fields)) = (saved.as_object_mut(), &patch) {
        for (k, v) in fields {
            merge_config(obj.entry(k).or_insert(Value::Null), v.clone());
        }
    } else {
        *saved = patch;
    }
}

/// Only modify the settings owned by this action. Preserve extension fields,
/// including nested ones, and leave an invalid user file untouched.
pub fn update_app_config(change: impl FnOnce(&mut AppConfig)) -> io::Result<()> {
    update_json(config_path(), |raw| {
        let mut cfg = serde_json::from_value::<AppConfig>(raw.clone())?.normalize();
        change(&mut cfg);
        cfg.schema_version = cfg.schema_version.max(APP_CONFIG_SCHEMA);
        cfg.ai_backend_legacy = Some(cfg.ai.backend.clone());
        cfg.agy_model_legacy = Some(cfg.ai.agy_model.clone());
        if let Some(fields) = raw.as_object_mut() {
            fields.remove("cliBackend");
            fields.remove("agyModel");
        }
        merge_config(raw, serde_json::to_value(cfg)?);
        Ok(())
    })
}

pub fn save_app_config(cfg: &AppConfig) {
    if let Err(e) = update_app_config(|c| *c = cfg.clone().normalize()) {
        eprintln!("[config] could not save settings: {e}");
    }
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
