//! The editor, quick controls and renderer share the effective popup definition.
use std::{
    collections::BTreeMap,
    io,
    path::Path,
    sync::{Arc, LazyLock},
};

use neuzot_config::{Field, LegacyKey, Resolved, Roots, paths};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

pub const RELATIVE_PATH: &str = "Application/TranslatePopup/popup.json";
const DEFINITION: &str = include_str!("../../settings/popup.json");
const SWITCH: &str = "popup_enabled";
static BUNDLED: LazyLock<Resolved> =
    LazyLock::new(|| neuzot_config::resolve(DEFINITION, None, None, None));

pub fn settings(roots: &Roots, previous: Option<&Resolved>) -> Resolved {
    resolve(roots, &paths::config_path("translate_popup.json"), previous)
}

fn legacy_switch(home: &Path, profile: Option<&Path>) -> LegacyKey {
    // The old mouse editor ignored XDG_CONFIG_HOME. Profiles used a flat snapshot.
    LegacyKey {
        name: SWITCH,
        path: match profile {
            Some(folder) => folder.join("mouse.json"),
            None => home.join(".config/neuzot/mouse.json"),
        },
    }
}

fn resolve(roots: &Roots, legacy: &Path, previous: Option<&Resolved>) -> Resolved {
    let switch = roots.user.parent().map(|home| legacy_switch(home, None));
    roots.load_with_legacy(RELATIVE_PATH, DEFINITION, legacy, switch, previous)
}

/// Preserve personal overrides, never the resolved host or OS defaults.
/// An old switch-only profile overlays the current popup without resetting it.
pub fn profile_snapshot(
    folder: Option<&Path>,
    popup: Option<Map<String, Value>>,
    current: Option<Map<String, Value>>,
) -> Option<Map<String, Value>> {
    let key = legacy_switch(&paths::home_dir(), folder);
    let existing = popup.as_ref().and_then(|values| values.get(key.name));
    let fallback = key.fallback(existing, &BUNDLED);
    if folder.is_some() && popup.is_none() {
        let mut values = current.unwrap_or_default();
        values.insert(key.name.into(), fallback?);
        return Some(values);
    }
    let mut values = popup.unwrap_or_default();
    values.entry(key.name).or_insert(fallback.unwrap_or(Value::Null));
    Some(values)
}

pub fn popup_enabled() -> bool {
    Roots::installed()
        .and_then(|roots| value(&settings(&roots, None), SWITCH))
        .unwrap_or_else(|_| PopupTranslateConfig::default().popup_enabled)
}

fn value<T: DeserializeOwned>(current: &Resolved, key: &str) -> io::Result<T> {
    // A broken definition for one key must not discard the other preferences.
    let raw = current.get(key).or_else(|| BUNDLED.get(key)).ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, format!("missing popup setting [{key}]"))
    })?;
    Ok(serde_json::from_value(raw.clone())?)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PopupTranslateConfig {
    pub popup_enabled: bool,
    pub mode: String,
    pub target: String,
    pub tone: String,
    pub alt_mode: bool,
    pub font_size: f32,
    pub large_chrome: bool,
    pub width: u32,
    pub height: u32,
    pub use_glossary: bool,
    #[serde(skip)]
    fields: Arc<BTreeMap<String, Field>>,
}

impl Default for PopupTranslateConfig {
    fn default() -> Self {
        static DEFAULT: LazyLock<PopupTranslateConfig> = LazyLock::new(|| {
            PopupTranslateConfig::from_settings(&BUNDLED).expect("invalid bundled popup.json")
        });
        DEFAULT.clone()
    }
}

impl PopupTranslateConfig {
    fn from_settings(current: &Resolved) -> io::Result<Self> {
        Ok(Self {
            popup_enabled: value(current, SWITCH)?,
            mode: value(current, "mode")?,
            target: value(current, "target")?,
            tone: value(current, "tone")?,
            alt_mode: value(current, "alt_mode")?,
            font_size: value(current, "font_size")?,
            large_chrome: value(current, "large_chrome")?,
            width: value(current, "width")?,
            height: value(current, "height")?,
            use_glossary: value(current, "use_glossary")?,
            fields: Arc::new(current.schema().clone()),
        })
    }

    pub fn load() -> Self {
        let loaded = Roots::installed().and_then(|roots| {
            let current = settings(&roots, None);
            for issue in &current.issues {
                eprintln!("[translate-popup] {issue}");
            }
            Self::from_settings(&current)
        });
        loaded.unwrap_or_else(|e| {
            eprintln!("[translate-popup] cannot load settings: {e}");
            Self::default()
        })
    }

    /// Apply only modified fields. Compare typed values before committing
    /// so a legacy integer font size and its floating-point form agree.
    pub fn save_changes(&self, previous: &Self) -> io::Result<Self> {
        let roots = Roots::installed()?;
        let legacy = paths::config_path("translate_popup.json");
        self.save_in(previous, &roots, &legacy)
    }

    fn save_in(&self, previous: &Self, roots: &Roots, legacy: &Path) -> io::Result<Self> {
        let current = resolve(roots, legacy, None);
        let latest = serde_json::to_value(Self::from_settings(&current)?)?;
        let before = serde_json::to_value(previous)?;
        let edited = serde_json::to_value(self)?;
        let mut changes = Vec::new();
        for (key, value) in edited.as_object().ok_or(io::ErrorKind::InvalidData)? {
            if *value == before[key] {
                continue;
            }
            if latest[key] != before[key] {
                return Err(io::Error::new(
                    io::ErrorKind::WouldBlock,
                    format!(
                        "{} [{key}] changed in another editor",
                        current.path_for(key).display()
                    ),
                ));
            }
            changes.push((key.as_str(), Some(value.clone())));
        }
        roots.update_user_changes(RELATIVE_PATH, &current, &changes, |_, _| false)?;
        Self::from_settings(&resolve(roots, legacy, None))
    }

    fn field(&self, key: &str) -> &Field {
        self.fields.get(key).unwrap_or_else(|| &BUNDLED.schema()[key])
    }

    fn cycle(&self, key: &str, current: &str) -> String {
        let choices = &self.field(key).choices;
        let next = choices.iter().position(|v| v == current).map_or(0, |i| i + 1);
        choices.get(next).or(choices.first()).cloned().unwrap_or_else(|| current.into())
    }

    pub fn toggle_enabled(&mut self) {
        self.popup_enabled = !self.popup_enabled;
    }

    pub fn cycle_popup_mode(&mut self) {
        self.mode = self.cycle("mode", &self.mode);
    }

    pub fn cycle_popup_target(&mut self) {
        self.target = self.cycle("target", &self.target);
    }

    pub fn cycle_popup_tone(&mut self) {
        self.tone = self.cycle("tone", &self.tone);
    }

    pub fn cycle_popup_size(&mut self) {
        let field = self.field("width");
        let presets = [640, 800, 1000, 480]
            .into_iter()
            .filter(|&w| field.accepts(&Value::from(w)));
        let next = presets.clone().find(|&w| w > self.width).or_else(|| presets.min());
        if let Some(next) = next {
            self.width = next;
        }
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
        let field = self.field("font_size");
        if let (Some(min), Some(max)) = (field.min, field.max) {
            self.font_size = (self.font_size + step).clamp(min as f32, max as f32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> (tempfile::TempDir, Roots, std::path::PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let roots = Roots {
            os: dir.join("os"),
            host: dir.join("host"),
            user: dir.join("Config"),
        };
        let legacy = dir.join("translate_popup.json");
        (temp, roots, legacy)
    }

    fn write(file: &Path, data: Value) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, data.to_string()).unwrap();
    }

    #[test]
    fn bundled_definition_matches_recovery_defaults_and_supports_host_overrides() {
        let (_tmp, roots, old) = fixture();
        let current = resolve(&roots, &old, None);
        assert!(current.issues.is_empty());
        let values: Value = current
            .schema()
            .iter()
            .map(|(k, f)| (k.clone(), f.default.clone()))
            .collect();
        assert_eq!(
            values,
            serde_json::to_value(PopupTranslateConfig::default()).unwrap()
        );
        write(&roots.host.join(RELATIVE_PATH), json!({"width":720}));
        let cfg = PopupTranslateConfig::from_settings(&resolve(&roots, &old, None)).unwrap();
        assert_eq!(cfg.width, 720);
        assert!(!roots.user.exists());
    }

    #[test]
    fn edit_preserves_concurrent_and_unknown_fields() {
        let (_tmp, roots, old) = fixture();
        let previous = PopupTranslateConfig::default();
        let mut edited = previous.clone();
        edited.cycle_popup_mode();
        let path = roots.user.join(RELATIVE_PATH);
        write(
            &path,
            json!({"target":"ja","font_size":26,"extension":{"v":1}}),
        );
        let merged = edited.save_in(&previous, &roots, &old).unwrap();
        assert_eq!(merged.target, "ja");
        let raw: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(
            raw,
            json!({"target":"ja","font_size":26,"extension":{"v":1},"mode":"fast"})
        );
    }

    #[test]
    fn same_key_changed_by_an_older_editor_is_rejected() {
        let (_tmp, roots, old) = fixture();
        let previous = PopupTranslateConfig::default();
        let mut edited = previous.clone();
        edited.cycle_popup_mode();
        write(&old, json!({"mode":"deep"}));
        let err = edited.save_in(&previous, &roots, &old).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        assert!(!roots.user.exists());
    }

    #[test]
    fn first_edit_keeps_accepted_personal_keys_and_leaves_the_old_file_intact() {
        let (_tmp, roots, old) = fixture();
        let path = roots.user.join(RELATIVE_PATH);
        let original = json!({"tone":"tech", "width":798, "font_size":24.5, "unknown":42});
        write(&old, original.clone());
        write(
            &roots.host.join(RELATIVE_PATH),
            json!({"width":900, "height":400}),
        );
        let before = resolve(&roots, &old, None);
        assert_eq!(before.path_for("width"), old);
        assert_eq!(before.get("height"), Some(&json!(400)));
        assert!(!roots.user.exists());
        // Another editor changes a different field before this save.
        let mut latest = original;
        latest["tone"] = json!("formal");
        write(&old, latest.clone());
        roots
            .update_user(RELATIVE_PATH, &before, "width", None, |_, _| false)
            .unwrap();
        let now = resolve(&roots, &old, None);
        assert!(now.legacy_path().is_none());
        assert_eq!(now.path_for("tone"), path);
        assert_eq!(now.path_for("width"), roots.host.join(RELATIVE_PATH));
        assert_eq!(now.get("width"), Some(&json!(900)));
        let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved, json!({"tone":"formal", "font_size":24.5}));
        let untouched: Value = serde_json::from_slice(&std::fs::read(&old).unwrap()).unwrap();
        assert_eq!(untouched, latest);
        write(&path, json!({}));
        assert_eq!(
            resolve(&roots, &old, None).get("tone"),
            Some(&json!("default"))
        );
    }

    #[test]
    fn bad_legacy_data_cannot_be_silently_replaced_but_a_bad_key_can_be_fixed() {
        let (_tmp, roots, old) = fixture();
        std::fs::write(&old, b"{").unwrap();
        let set = |previous: &Resolved| {
            roots.update_user(
                RELATIVE_PATH,
                previous,
                "tone",
                Some(json!("tech")),
                |_, _| false,
            )
        };
        assert!(set(&resolve(&roots, &old, None)).is_err());
        assert!(!roots.user.join(RELATIVE_PATH).exists());
        write(&old, json!({"tone":"invalid","width":10,"height":500}));
        let before = resolve(&roots, &old, None);
        assert_eq!(before.issues.len(), 2);
        set(&before).unwrap();
        let now = resolve(&roots, &old, None);
        assert_eq!(now.get("tone"), Some(&json!("tech")));
        assert_eq!(now.get("height"), Some(&json!(500)));
        assert_eq!(now.user_value("width"), None);
    }

    #[test]
    fn stale_multi_key_change_is_atomic_and_legacy_never_reappears_on_reset() {
        let (_tmp, roots, old) = fixture();
        write(&old, json!({"mode":"deep"}));
        let stale = resolve(&roots, &old, None);
        write(&old, json!({"mode":"wiki"}));
        assert!(
            roots
                .update_user_changes(
                    RELATIVE_PATH,
                    &stale,
                    &[("target", Some(json!("ko"))), ("mode", None)],
                    |_, _| false
                )
                .is_err()
        );
        let path = roots.user.join(RELATIVE_PATH);
        assert!(!path.exists());
        let latest = resolve(&roots, &old, None);
        roots
            .update_user(RELATIVE_PATH, &latest, "mode", None, |_, _| false)
            .unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "{}");
        assert_eq!(
            resolve(&roots, &old, None).get("mode"),
            Some(&json!("auto"))
        );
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
