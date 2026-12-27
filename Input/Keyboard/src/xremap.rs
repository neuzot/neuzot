//! Read-only xremap rules and physical key names. Launch actions are never executed.
use crate::manifest::{keyboard_root, usb_id};
use crate::{KbdKey, via_hid};
use neuzot_config::paths;
use serde_json::Value;
use std::{
    fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Default)]
pub struct Remaps {
    root: Option<PathBuf>,
    usb: Option<(u16, u16)>,
    files: Vec<(PathBuf, Option<SystemTime>)>,
    failed: usize,
    rules: Vec<Rule>,
    virtual_modifiers: Vec<String>,
}

pub struct Rule {
    pub source: PathBuf,
    pub trigger: String,
    pub scope: Vec<&'static str>,
    pub output: Output,
}

/// A trigger can name a virtual modifier produced by holding a physical key.
pub struct TriggerKey<'a> {
    pub symbol: &'a str,
    pub held_key: Option<String>,
}

pub enum Output {
    Keys(String),
    Dual {
        tap: String,
        hold: String,
    },
    Launch {
        program: String,
        missing: bool,
        drawer: Option<String>,
    },
    Block,
    SetMode(String),
    Other,
}

impl Output {
    fn parse(value: &Value) -> Self {
        if let Some(key) = value.as_str() {
            return Self::Keys(key.into());
        }
        if let Some(mode) = value["set_mode"].as_str() {
            return Self::SetMode(mode.into());
        }
        if let (Some(tap), Some(hold)) = (value["alone"].as_str(), value["held"].as_str()) {
            return Self::Dual {
                tap: tap.into(),
                hold: hold.into(),
            };
        }
        if let Some(args) = value["launch"].as_array()
            && let Some(path) = args.first().and_then(Value::as_str).map(Path::new)
        {
            let program = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let missing = path.is_absolute()
                && !path
                    .metadata()
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
            // Keep arbitrary arguments, environment values and shell commands out of the UI.
            let drawer = if program == "neuzot-drawer" && args.len() == 4 && args[1] == "ipc" {
                match (args[2].as_str(), args[3].as_str()) {
                    (Some("smart-focus"), Some(dir @ ("left" | "right"))) => {
                        Some(format!("smart-focus {dir}"))
                    }
                    (Some("translate"), Some("cursor")) => Some("translate cursor".into()),
                    (Some("tab"), Some("keyboard")) => Some("tab keyboard".into()),
                    _ => None,
                }
            } else {
                None
            };
            return Self::Launch {
                program,
                missing,
                drawer,
            };
        }
        if value.as_array().is_some_and(Vec::is_empty) {
            Self::Block
        } else {
            Self::Other
        }
    }
}

fn device_match(filter: &Value, usb: Option<(u16, u16)>) -> Option<bool> {
    let device = usb?;
    let mut unknown = false;
    for entry in filter.as_array()? {
        let Some(ids) = entry.as_str()?.strip_prefix("ids:") else {
            unknown = true;
            continue;
        };
        let (v, p) = ids.split_once(':')?;
        if usb_id(v, p)? == device {
            return Some(true);
        }
    }
    (!unknown).then_some(false)
}

pub(crate) const USER_DIR: &str = "Config/Input/Keyboard/xremap";

/// Only absence permits fallback. An empty personal directory disables old rules.
pub(crate) fn root_for(home: &Path) -> PathBuf {
    let personal = home.join(USER_DIR);
    if personal
        .symlink_metadata()
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    {
        keyboard_root(home)
    } else {
        personal
    }
}

pub fn config_dir() -> PathBuf {
    root_for(&paths::home_dir())
}

/// The service, settings query and Drawer all use this order.
pub fn rule_paths(root: &Path) -> io::Result<Vec<PathBuf>> {
    Ok(source_files(root)?
        .into_iter()
        .map(|(path, _)| path)
        .collect())
}

fn source_files(root: &Path) -> io::Result<Vec<(PathBuf, Option<SystemTime>)>> {
    let mut files = Vec::new();
    for (dir, prefix) in [("common", "xremap-"), ("apps", "")] {
        let mut group = vec![];
        let entries = match fs::read_dir(root.join(dir)) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || !name.starts_with(prefix) || !name.ends_with(".yml") {
                continue;
            }
            let meta = path.metadata()?;
            if !meta.is_file() {
                return Err(io::Error::other(format!(
                    "Expected a rule file: {}",
                    path.display()
                )));
            }
            group.push((path, meta.modified().ok()));
        }
        group.sort();
        files.extend(group);
    }
    Ok(files)
}

impl Remaps {
    /// The directory used for this snapshot, even when it contained no rules.
    pub fn source_dir(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    pub fn failed(&self) -> usize {
        self.failed
    }

    /// Physical keys that unconditionally produce a virtual modifier while held.
    fn holds(&self) -> impl Iterator<Item = (String, String)> + '_ {
        self.rules.iter().filter_map(|rule| {
            if let Output::Dual { hold, .. } = &rule.output
                && rule.trigger != *hold
                && rule.scope.is_empty()
                && self.virtual_modifiers.contains(&key_name(hold))
            {
                Some((key_name(hold), key_name(&rule.trigger)))
            } else {
                None
            }
        })
    }

    /// Match the primary key and physical modifiers, including tap/hold aliases.
    /// Single-letter modifiers such as C mean a letter in the final position.
    pub fn for_key<'a>(
        &'a self,
        name: &'a str,
    ) -> impl Iterator<Item = (&'a Rule, Vec<TriggerKey<'a>>)> {
        let holds: Vec<_> = self.holds().collect();
        self.rules.iter().filter_map(move |rule| {
            let mut related = false;
            let mut parts = vec![];
            let mut symbols = rule.trigger.split('-').peekable();
            while let Some(symbol) = symbols.next() {
                let norm = key_name(symbol);
                related |= if symbols.peek().is_some()
                    && matches!(modifier(&norm), "Super" | "Alt" | "Ctrl" | "Shift")
                {
                    name.len() > 1
                        && (norm == name
                            || (matches!(norm.as_str(), "S" | "C" | "CTRL" | "SHIFT" | "SUPER" | "ALT")
                                && modifier(&norm) == modifier(name)))
                } else {
                    norm == name
                };
                let held_key = holds.iter()
                    .find(|(alias, _)| *alias == norm)
                    .map(|(_, key)| key.clone());
                related |= held_key.as_deref() == Some(name);
                parts.push(TriggerKey { symbol, held_key });
            }
            related.then_some((rule, parts))
        })
    }

    /// Parse one in-memory source without scanning the configured directories.
    pub fn from_yaml(raw: &str, source: &Path, usb: Option<(u16, u16)>) -> Option<Self> {
        let (virtual_modifiers, rules) = parse_rules(raw, source, usb)?;
        Some(Self {
            root: None,
            usb,
            files: vec![(source.into(), None)],
            rules,
            virtual_modifiers,
            failed: 0,
        })
    }

    pub fn refresh(&mut self, usb: Option<(u16, u16)>, force: bool) -> bool {
        self.refresh_from(&config_dir(), usb, force)
    }

    fn refresh_from(&mut self, root: &Path, usb: Option<(u16, u16)>, force: bool) -> bool {
        let force = force || self.source_dir() != Some(root);
        let files = match source_files(root) {
            Ok(files) => files,
            Err(_) => {
                if !force && self.files.is_empty() && self.failed > 0 {
                    return false;
                }
                *self = Self {
                    root: Some(root.to_owned()),
                    failed: 1,
                    ..Self::default()
                };
                return true;
            }
        };
        if !force
            && self.usb == usb
            && self.files == files
            && !(files.is_empty() && self.failed > 0)
        {
            return false;
        }
        self.root = Some(root.to_owned());
        self.usb = usb;
        self.files = files;
        self.rules.clear();
        self.virtual_modifiers.clear();
        self.failed = 0;
        for (path, stamp) in &self.files {
            let parsed = stamp
                .and_then(|_| fs::read_to_string(path).ok())
                .and_then(|raw| parse_rules(&raw, path, usb));
            match parsed {
                Some((modifiers, rules)) => {
                    self.virtual_modifiers.extend(modifiers);
                    self.rules.extend(rules);
                }
                None => self.failed += 1,
            }
        }
        true
    }
}

fn parse_rules(
    raw: &str,
    source: &Path,
    usb: Option<(u16, u16)>,
) -> Option<(Vec<String>, Vec<Rule>)> {
    let doc: Value = yaml_serde::from_str(raw).ok()?;
    let mut rules = vec![];
    for kind in ["modmap", "keymap"] {
        let Some(groups) = doc.as_object()?.get(kind) else {
            continue;
        };
        for group in groups.as_array()? {
            let mut scope = Vec::new();
            if !group["device"].is_null() {
                let filter = &group["device"];
                if device_match(&filter["only"], usb) == Some(false)
                    || device_match(&filter["not"], usb) == Some(true)
                {
                    continue;
                }
                scope.push("device");
            }
            if !group["application"].is_null() {
                scope.push("app");
            }
            if !group["window"].is_null() {
                scope.push("window");
            }
            if !group["mode"].is_null() {
                scope.push("mode");
            }
            for (trigger, value) in group["remap"].as_object()? {
                rules.push(Rule {
                    source: source.into(),
                    trigger: trigger.clone(),
                    scope: scope.clone(),
                    output: Output::parse(value),
                });
            }
        }
    }
    let modifiers = doc["virtual_modifiers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(key_name)
        .collect();
    Some((modifiers, rules))
}

// Preserve sides until comparing a chord to the compositor's side-neutral modifiers.
pub fn key_name(raw: &str) -> String {
    let upper = raw.to_ascii_uppercase();
    let key = upper.strip_prefix("KEY_").unwrap_or(&upper);
    match key {
        "ESCAPE" => "ESC",
        "RETURN" | "ENT" => "ENTER",
        "SPACE" | "SPC" => "SPACE",
        "BSPC" | "BSP" => "BACKSPACE",
        "PSCR" | "PRINT_SCREEN" | "PRTSC" => "PRINT",
        "LEFT" | "←" => "LEFT",
        "RGHT" | "→" => "RIGHT",
        "↑" => "UP",
        "↓" => "DOWN",
        "LBRC" | "[" | "BRACKETLEFT" => "LEFTBRACE",
        "RBRC" | "]" | "BRACKETRIGHT" => "RIGHTBRACE",
        "BSLS" | "\\" => "BACKSLASH",
        "MINS" | "-" => "MINUS",
        "EQL" | "=" => "EQUAL",
        "COMM" | "," => "COMMA",
        "PERIOD" | "." => "DOT",
        "SLSH" | "/" => "SLASH",
        "SCLN" | ";" => "SEMICOLON",
        "QUOT" | "QUOTE" | "'" | "APOSTROPHE" => "APOSTROPHE",
        "GRV" | "`" => "GRAVE",
        "PAUS" => "PAUSE",
        "SCRL" | "SCROLL_LOCK" => "SCROLLLOCK",
        "CAPS" | "CAPS_LOCK" => "CAPSLOCK",
        "LGUI" | "LEFTMETA" => "SUPER_L",
        "RGUI" | "RIGHTMETA" => "SUPER_R",
        "LCTL" | "CTL" | "CTRL_L" => "LEFTCTRL",
        "RCTL" | "CTRL_R" => "RIGHTCTRL",
        "LALT" | "LEFTALT" => "ALT_L",
        "RALT" | "RIGHTALT" => "ALT_R",
        "LSFT" | "SFT" | "LEFTSHIFT" => "SHIFT_L",
        "RSFT" | "RIGHTSHIFT" => "SHIFT_R",
        "LNG1" | "한영" => "HANGEUL",
        "PGUP" | "PGU" => "PAGEUP",
        "PGDN" | "PGD" => "PAGEDOWN",
        "HOM" => "HOME",
        "DEL" => "DELETE",
        "INS" => "INSERT",
        "VOL+" | "VOLU" | "XF86AUDIORAISEVOLUME" => "VOLUMEUP",
        "VOL-" | "VOLD" | "XF86AUDIOLOWERVOLUME" => "VOLUMEDOWN",
        "XF86AUDIOMUTE" => "MUTE",
        _ => key,
    }
    .to_string()
}

pub fn firmware_key(key: &KbdKey) -> Option<String> {
    if let Some(raw) = key.code.strip_prefix("KC_") {
        if matches!(raw, "NO" | "TRNS") {
            return None;
        }
        return Some(key_name(raw));
    }
    let kc = u16::from_str_radix(key.code.strip_prefix("0x")?, 16).ok()?;
    let raw = via_hid::basic_qmk_key(kc)?;
    Some(key_name(raw.strip_prefix("KC_")?))
}

pub fn modifier(raw: &str) -> &str {
    match raw {
        "C" | "CTRL" | "LEFTCTRL" | "RIGHTCTRL" => "Ctrl",
        "S" | "SHIFT" | "SHIFT_L" | "SHIFT_R" => "Shift",
        "ALT" | "ALT_L" | "ALT_R" => "Alt",
        "SUPER" | "SUPER_L" | "SUPER_R" => "Super",
        _ => raw,
    }
}

pub fn key_matches(name: &str, symbol: &str) -> bool {
    let symbol = key_name(symbol);
    // Common Linux XKB launch symbols are candidates, not a live XKB probe.
    symbol == name
        || matches!(
            (name, symbol.as_str()),
            ("F14", "XF86LAUNCH5")
                | ("F15", "XF86LAUNCH6")
                | ("F16", "XF86LAUNCH7")
                | ("F17", "XF86LAUNCH8")
                | ("F18", "XF86LAUNCH9")
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firmware_names_follow_codes_and_preserve_modifier_sides() {
        assert_eq!(
            firmware_key(&KbdKey {
                code: "0x0069".into(),
                label: "different".into()
            })
            .as_deref(),
            Some("F14")
        );
        assert!(
            firmware_key(&KbdKey {
                code: "0x7E01".into(),
                label: "T".into()
            })
            .is_none()
        );
        for (code, name) in [
            ("0x00E2", "ALT_L"),
            ("0x00E6", "ALT_R"),
            ("0x0033", "SEMICOLON"),
            ("KC_SCLN", "SEMICOLON"),
        ] {
            assert_eq!(
                firmware_key(&KbdKey {
                    code: code.into(),
                    label: "Alt".into()
                })
                .as_deref(),
                Some(name)
            );
        }
    }

    #[test]
    fn usb_filter_excludes_other_models_and_malformed_documents_are_reported() {
        let raw = r#"keymap:
  - device: {only: ["ids:0x1234:0x10"]}
    remap: {Super_L-Up: Super_L-Shift-Up}"#;
        let path = Path::new("common/xremap-test.yml");
        assert!(parse_rules(raw, path, Some((1, 2))).unwrap().1.is_empty());
        assert_eq!(
            parse_rules(raw, path, Some((0x1234, 16))).unwrap().1.len(),
            1
        );
        assert!(parse_rules("keymap: [", path, None).is_none());
    }

    #[test]
    fn usb_change_reapplies_only_and_not_filters_with_unchanged_files() {
        let root = tempfile::tempdir().unwrap();
        let common = root.path().join("common");
        let apps = root.path().join("apps");
        fs::create_dir(&common).unwrap();
        fs::create_dir(&apps).unwrap();
        fs::write(
            common.join("xremap-keys.yml"),
            r#"keymap:
  - device: {only: ["ids:0x1234:0x10"]}
    remap: {F1: F2}
  - device: {not: ["ids:0x1234:0x10"]}
    remap: {F3: F4}"#,
        )
        .unwrap();
        fs::write(common.join("other.yml"), "keymap: [").unwrap();
        fs::write(apps.join(".ignored.yml"), "keymap: [").unwrap();
        fs::write(apps.join("bad.yml"), "keymap: [").unwrap();
        fs::write(apps.join("editor.yml"), "keymap: [{remap: {F5: F6}}]").unwrap();

        let mut remaps = Remaps::default();
        let first = Some((0x1234, 0x10));
        let second = Some((0x1234, 0x11));
        assert!(remaps.refresh_from(root.path(), first, false));
        assert_eq!(remaps.failed(), 1);
        assert_eq!(remaps.rules().len(), 2);
        assert_eq!(remaps.rules()[0].trigger, "F1");
        assert_eq!(remaps.rules()[1].trigger, "F5");
        assert!(!remaps.refresh_from(root.path(), first, false));
        assert!(remaps.refresh_from(root.path(), second, false));
        assert_eq!(remaps.rules().len(), 2);
        assert_eq!(remaps.rules()[0].trigger, "F3");
        assert!(remaps.refresh_from(root.path(), None, false));
        assert_eq!(remaps.rules().len(), 3);
        assert!(remaps.refresh_from(root.path(), None, true));
    }
}
