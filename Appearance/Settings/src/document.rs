use crate::{UI_CONFIG_SCHEMA, UiColorField, UiConfig, UiNumField};
use neuzot_config::{language::UiLanguage, update_json};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use std::{fs, io};

fn merge_config(saved: &mut Value, patch: Value) {
    if let (Some(obj), Value::Object(fields)) = (saved.as_object_mut(), &patch) {
        for (k, v) in fields {
            merge_config(obj.entry(k).or_insert(Value::Null), v.clone());
        }
    } else {
        *saved = patch;
    }
}

pub fn ui_config_path() -> PathBuf {
    UiLanguage::config_path()
}

fn validate(raw: &Value) -> io::Result<UiConfig> {
    use serde::Deserialize;
    if !raw.is_object() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if let Some(language) = raw.get("language") {
        UiLanguage::deserialize_setting(language)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid UI setting: language"))?;
    }
    let mut cfg = UiConfig::deserialize(raw).map_err(|_| {
        // Report the key, never a rejected value or the rest of the document.
        let key = invalid_field(raw).unwrap_or_else(|| "ui.json".into());
        io::Error::new(io::ErrorKind::InvalidData, format!("invalid UI setting: {key}"))
    })?;
    if cfg.schema_version > UI_CONFIG_SCHEMA {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("unsupported UI schema v{}", cfg.schema_version),
        ));
    }
    if raw.get("appearance").is_none() {
        cfg.appearance = crate::AppearanceSettings::legacy()?;
    }
    Ok(cfg)
}

fn invalid_field(raw: &Value) -> Option<String> {
    for (key, value) in raw.as_object()? {
        if serde_json::from_value::<UiConfig>(json!({(key): value})).is_ok() {
            continue;
        }
        if let Some(group) = value.as_object() {
            for (field, item) in group {
                let one = json!({(key): {(field): item}});
                if serde_json::from_value::<UiConfig>(one).is_err() {
                    return Some(format!("{key}.{field}"));
                }
            }
        }
        return Some(key.clone());
    }
    None
}

fn read_document(path: &Path) -> io::Result<Value> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
            io::Error::new(io::ErrorKind::InvalidData,
                format!("ui.json ({}:{})", error.line(), error.column()))
        }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e),
    }
}

pub fn read_ui_config(path: &Path) -> io::Result<UiConfig> {
    UiConfig::read_checked(path)
}

/// A host keeps its last loaded snapshot alongside its editable copy.
/// Commit only that delta, returning the merged settings for the next edit.
pub fn save_ui_changes(before: &UiConfig, edited: &UiConfig) -> io::Result<UiConfig> {
    let user = UiLanguage::user_config_path();
    let mut merged = None;
    update_json(user.clone(), |raw| {
        if !user.try_exists()? {
            *raw = read_document(&UiLanguage::legacy_config_path())?;
        }
        let current = validate(raw)?;
        neuzot_config::merge_changes(raw, before, edited, &current)?;
        let updated = validate(raw)?;
        updated.validate_appearance()?;
        merged = Some(updated);
        Ok(())
    })?;
    merged.ok_or_else(|| io::ErrorKind::InvalidData.into())
}

fn edit_at(
    user: &Path,
    legacy: &Path,
    edit: impl FnOnce(&mut UiConfig) -> io::Result<()>,
) -> io::Result<UiConfig> {
    let mut committed = None;
    update_json(user.to_owned(), |raw| {
        // Import once under the destination lock. Even an empty object in the
        // new location supersedes the old settings. Preserve nested extensions.
        if !user.try_exists()? {
            *raw = read_document(legacy)?;
        }
        let mut cfg = validate(raw)?;
        edit(&mut cfg)?;
        cfg.validate_appearance()?;
        merge_config(raw, serde_json::to_value(&cfg)?);
        committed = Some(cfg);
        Ok(())
    })?;
    Ok(committed.expect("update_json applied the edit"))
}

/// Rebase an action on the locked document, including changes from wallpaper
/// and other open clients. The returned view exists only after the rename.
pub fn update_ui_config(edit: impl FnOnce(&mut UiConfig) -> io::Result<()>) -> io::Result<UiConfig> {
    edit_at(&UiLanguage::user_config_path(), &UiLanguage::legacy_config_path(), edit)
}

fn save_to(user: &Path, legacy: &Path, cfg: &UiConfig) -> io::Result<()> {
    edit_at(user, legacy, |current| {
        current.clone_from(cfg);
        Ok(())
    }).map(|_| ())
}

pub fn save_ui_config(cfg: &UiConfig) -> Option<SystemTime> {
    let user = UiLanguage::user_config_path();
    if let Err(e) = save_to(&user, &UiLanguage::legacy_config_path(), cfg) {
        eprintln!("could not save {} ({e})", user.display());
        return None;
    }
    fs::metadata(&user).and_then(|m| m.modified()).ok()
}

pub fn load_ui_config() -> (UiConfig, Option<SystemTime>) {
    use std::sync::Mutex;

    // Keep a process-local fallback for readers such as the Store, which
    // reconstruct a new palette for every observation.
    static LAST_GOOD: Mutex<Option<(PathBuf, UiConfig)>> = Mutex::new(None);
    let path = ui_config_path();
    let mtime = fs::metadata(&path).and_then(|m| m.modified()).ok();
    let loaded = UiConfig::read_checked(&path);
    let mut previous = LAST_GOOD.lock().unwrap_or_else(|err| err.into_inner());
    let cfg = match loaded {
        Ok(cfg) => {
            *previous = Some((path, cfg.clone()));
            cfg
        }
        Err(error) => {
            static WARNED: Mutex<Option<(PathBuf, Option<SystemTime>)>> = Mutex::new(None);
            let mut warned = WARNED.lock().unwrap_or_else(|err| err.into_inner());
            if !warned.as_ref().is_some_and(|(file, stamp)| *file == path && *stamp == mtime) {
                eprintln!("cannot apply {} ({error})", path.display());
                *warned = Some((path.clone(), mtime));
            }
            previous.as_ref().filter(|(file, _)| *file == path
                || (*file == UiLanguage::legacy_config_path() && path == UiLanguage::user_config_path()))
                .map(|(_, cfg)| cfg.clone()).unwrap_or_default()
        }
    };
    (cfg, mtime)
}

impl UiConfig {
    /// Use the same validation for startup, live reload and persisted edits.
    pub fn read_checked(path: &Path) -> io::Result<Self> {
        let cfg = validate(&read_document(path)?)?;
        cfg.validate_appearance()?;
        Ok(cfg)
    }

    fn validate_appearance(&self) -> io::Result<()> {
        self.appearance.validate()?;
        use UiNumField::*;
        for field in [
            TitleFontSize, PillFontSize, TabFontSize, InputFontSize,
            SendFontSize, OutputFontSize, KeymapLayerFontSize,
        ] {
            let (_, _, min, max, _) = field.meta();
            if !(min..=max).contains(&field.get(self)) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid font size: {}", field.localized_label(self.language)),
                ));
            }
        }
        for &field in UiColorField::KEYMAP_FIELDS.iter().chain(UiColorField::THEME_FIELDS) {
            if field.is_theme_color() && !self.colors.use_custom_colors {
                continue;
            }
            if crate::parse_css_color(field.get(self)).is_none() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid UI color: {}", field.localized_label(self.language)),
                ));
            }
        }
        for &field in UiNumField::OPACITY_FIELDS {
            if !(0.0..=1.0).contains(&field.get(self)) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid opacity: {}", field.localized_label(self.language)),
                ));
            }
        }
        Ok(())
    }

    /// The wallpaper helper owns only its derived values. Read the current
    /// settings under the same lock as edits from an open settings panel.
    fn apply_widget_colors(alpha: &str, tint: &str, import: bool) -> io::Result<()> {
        let Some(opacity) = alpha.parse::<f32>().ok().filter(|v| (0.0..=1.0).contains(v)) else {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid widget opacity"));
        };
        let Some((r, g, b, _)) = crate::parse_css_color(&format!("rgb({tint})")) else {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid widget tint"));
        };
        let user = UiLanguage::user_config_path();
        let regular = |path: &Path| -> io::Result<bool> {
            match path.symlink_metadata() {
                Ok(meta) if meta.is_file() => Ok(true),
                Ok(_) => Err(io::Error::new(io::ErrorKind::InvalidInput, "expected a regular UI settings file")),
                Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
                Err(err) => Err(err),
            }
        };
        update_json(user.clone(), |raw| {
            if !regular(&user)? {
                let legacy = UiLanguage::legacy_config_path();
                if !import || !regular(&legacy)? {
                    return Err(io::ErrorKind::NotFound.into());
                }
                *raw = read_document(&legacy)?;
            }
            validate(raw)?.validate_appearance()?;
            raw["drawer_bg_alpha"] = json!(opacity);
            raw["colors"]["bg_base"] = json!(format!("rgba({r}, {g}, {b}, {opacity})"));
            raw["colors"]["bg_chat"] = json!(format!("rgba({r}, {g}, {b}, 0.36)"));
            Ok(())
        })
    }

    /// Inspection exposes typed numbers, switches and the language enum only.
    /// The wallpaper command can change only the three derived color fields.
    pub fn settings_cli(args: &[String]) -> Result<(), String> {
        let path = ui_config_path();
        let key = match args {
            [flag, alpha, tint, mode]
                if flag == "--apply-widget-colors" && matches!(mode.as_str(), "existing" | "import") =>
            {
                return Self::apply_widget_colors(alpha, tint, mode == "import")
                    .map_err(|error| format!("could not apply widget colors: {error}"));
            }
            [flag] if flag == "--path" => {
                println!("{}", path.display());
                return Ok(());
            }
            [flag] if flag == "--list" => None,
            [flag, key] if flag == "--get" => Some(key.as_str()),
            _ => return Err("usage: --path | --list | --get KEY | --apply-widget-colors ALPHA RGB existing|import".into()),
        };
        for row in preferences(&path, &UiLanguage::user_config_path(), key)? {
            println!("{row}");
        }
        Ok(())
    }
}

fn preferences(path: &Path, user: &Path, key: Option<&str>) -> Result<Vec<Value>, String> {
    let cfg = UiConfig::read_checked(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut rows = vec![];
    let mut emit = |name: &str, value: &Value| {
        if key.is_none_or(|key| key == name)
            && name != "schema_version"
            && (name == "language" || value.is_number() || value.is_boolean())
        {
            rows.push(json!({
                "key": name, "value": value,
                "source": path.to_string_lossy(), "user_path": user.to_string_lossy(),
            }));
        }
    };
    if let Value::Object(fields) = json!(cfg) {
        for (name, value) in fields {
            if let Value::Object(group) = &value {
                for (item, value) in group {
                    emit(&format!("{name}.{item}"), value);
                }
            } else {
                emit(&name, &value);
            }
        }
    }
    if rows.is_empty() {
        return Err("unknown UI setting (see --list)".into());
    }
    Ok(rows)
}
