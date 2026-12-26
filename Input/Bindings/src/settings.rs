use std::{collections::BTreeMap, sync::Arc};

use evdev::{AttributeSet, Key};
use neuzot_config::Resolved;

pub const RELATIVE_PATH: &str = "Input/Bindings/mouse.json";

pub(crate) const SIDE_TAP: &str = "side.tap";
pub(crate) const SIDE_LEFT: &str = "side.left_click";
pub(crate) const SIDE_RIGHT: &str = "side.right_click";
pub(crate) const SIDE_HOLD: &str = "side.hold";
pub(crate) const SIDE_WHEEL: &str = "side.wheel";
pub(crate) const EXTRA_TAP: &str = "extra.tap";
pub(crate) const EXTRA_LEFT: &str = "extra.left_click";
pub(crate) const EXTRA_RIGHT: &str = "extra.right_click";

const COMMANDS: [&str; 8] = [
    SIDE_TAP,
    SIDE_LEFT,
    SIDE_RIGHT,
    SIDE_HOLD,
    SIDE_WHEEL,
    EXTRA_TAP,
    EXTRA_LEFT,
    EXTRA_RIGHT,
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub dial_enabled: bool,
    pub open_px: u16,
    pub hold_ms: u64,
    pub side_ms: u64,
    pub mapping: Mapping,
    /// Requested values stay in Resolved. These keys need a new virtual device.
    pub pending: Vec<&'static str>,
}

/// One immutable set of applied shortcuts, shared by all presses until a reload.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mapping(Arc<BTreeMap<&'static str, Vec<Key>>>);

impl Mapping {
    pub fn applied(&self, name: &str) -> &[Key] {
        self.0.get(name).map(Vec::as_slice).unwrap_or_default()
    }

    pub fn output_keys(&self) -> impl Iterator<Item = Key> {
        self.0.values().flatten().copied()
    }

    pub(crate) fn passthrough(&self) -> bool {
        // A missing definition leaves native buttons intact. An explicit false
        // still has a mapping entry and deliberately produces no action.
        self.0.is_empty()
    }
}

impl Settings {
    pub fn from_resolved(
        resolved: &Resolved,
        previous: Option<&Settings>,
        registered: Option<&AttributeSet<Key>>,
        issues: &mut Vec<String>,
    ) -> Self {
        let mut report = |key: &str, reason: &str| {
            issues.push(format!(
                "{} {key} — {reason}",
                resolved.path_for(key).display()
            ));
        };
        let number = |name| resolved.get(name).and_then(|v| v.as_u64()).unwrap_or(0);
        let mut settings = Self {
            dial_enabled: resolved
                .get("dial_enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            open_px: number("open_px").try_into().unwrap_or(0),
            hold_ms: number("hold_ms"),
            side_ms: number("side_ms"),
            ..Self::default()
        };
        if resolved.schema().is_empty() {
            return Self::default();
        }
        for (key, invalid) in [
            (
                "dial_enabled",
                resolved
                    .get("dial_enabled")
                    .and_then(|v| v.as_bool())
                    .is_none(),
            ),
            ("open_px", settings.open_px == 0),
            ("hold_ms", settings.hold_ms == 0),
        ] {
            if invalid {
                report(key, "필수 정의 오류로 다이얼 비활성화");
                settings.dial_enabled = false;
            }
        }
        if settings.side_ms == 0 {
            report("side_ms", "유지 시간 정의 오류로 측면 버튼 원본 입력 전달");
            return settings;
        }

        let mut applied = BTreeMap::new();
        for name in COMMANDS {
            let mut keys = match resolved.get(name) {
                Some(value) if value.as_bool() == Some(false) => Vec::new(),
                Some(value) => value
                    .as_str()
                    .and_then(|s| parse_command(name, s))
                    .unwrap_or_else(|| {
                        report(name, "지원하지 않는 키 조합으로 해당 동작 차단");
                        Vec::new()
                    }),
                None => {
                    if !resolved.schema().contains_key(name) {
                        report(name, "정의 누락으로 해당 동작 차단");
                    }
                    Vec::new()
                }
            };
            if let Some(device) = registered
                && keys.iter().any(|&key| !device.contains(key))
            {
                settings.pending.push(name);
                keys = previous
                    .map(|old| old.mapping.applied(name))
                    .unwrap_or_default()
                    .to_vec();
                report(name, "미등록 키로 재시작 대기 중, 기존 적용 상태 유지");
            }
            applied.insert(name, keys);
        }
        settings.mapping = Mapping(Arc::new(applied));
        settings
    }
}

/// Save one explicit choice, or remove the override to inherit it.
pub fn save_user(
    roots: &neuzot_config::Roots,
    previous: &Resolved,
    key: &str,
    value: Option<serde_json::Value>,
) -> std::io::Result<()> {
    roots.update_user(RELATIVE_PATH, previous, key, value, valid_command)
}

pub fn valid_command(key: &str, id: &str) -> bool {
    COMMANDS.contains(&key) && parse_command(key, id).is_some()
}

// A shortcut is a sequence of distinct modifiers and at most one final key.
// Wheel and hold maintain only modifiers until the matching release.
fn parse_command(name: &str, text: &str) -> Option<Vec<Key>> {
    let mut keys = Vec::new();
    let mut finished = false;
    for part in text.split('+') {
        if finished {
            return None;
        }
        let token = part.trim().to_ascii_uppercase();
        let key = match token.as_str() {
            "CTRL" => Key::KEY_LEFTCTRL,
            "ALT" => Key::KEY_LEFTALT,
            "SHIFT" => Key::KEY_LEFTSHIFT,
            "SUPER" => Key::KEY_LEFTMETA,
            "BTN_SIDE" | "BTN_EXTRA" => token.parse().ok()?,
            _ => format!("KEY_{token}").parse().ok()?,
        };
        if matches!(key, Key::KEY_RESERVED | Key::KEY_UNKNOWN) || keys.contains(&key) {
            return None;
        }
        finished = !matches!(
            key,
            Key::KEY_LEFTCTRL
                | Key::KEY_RIGHTCTRL
                | Key::KEY_LEFTALT
                | Key::KEY_RIGHTALT
                | Key::KEY_LEFTSHIFT
                | Key::KEY_RIGHTSHIFT
                | Key::KEY_LEFTMETA
                | Key::KEY_RIGHTMETA
        );
        if finished && matches!(name, SIDE_HOLD | SIDE_WHEEL) {
            return None;
        }
        keys.push(key);
    }
    Some(keys)
}

#[cfg(test)]
const SCHEMA: &str = include_str!("../settings/mouse.json");

#[cfg(test)]
pub(crate) fn test_settings(user: Option<&str>) -> Settings {
    let config = neuzot_config::resolve(SCHEMA, None, user, None);
    let mut issues = config.issues.clone();
    let result = Settings::from_resolved(&config, None, None, &mut issues);
    assert!(issues.is_empty(), "{issues:?}");
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chord::{ChordAction, SideChordMachine};
    use std::time::Instant;

    #[test]
    fn mapping_declares_its_output_keys() {
        let settings = test_settings(Some(r#"{"side.right_click":"Ctrl+Insert"}"#));
        let keys: AttributeSet<Key> = settings.mapping.output_keys().collect();
        assert!(keys.contains(Key::KEY_INSERT));
        assert!(!keys.contains(Key::KEY_C));
        let mut m = SideChordMachine::new();
        m.on_side_down(Instant::now(), settings.side_ms, &settings.mapping);
        assert_eq!(
            m.on_right_button(1),
            Some(vec![ChordAction::KeyCombo(vec![
                Key::KEY_LEFTCTRL,
                Key::KEY_INSERT
            ]),])
        );
    }

    #[test]
    fn unregistered_key_waits_for_restart() {
        let old = test_settings(None);
        let registered = old.mapping.output_keys().collect();
        let user = Some(r#"{"side.right_click":"Ctrl+Insert","side.hold":"Ctrl"}"#);
        let config = neuzot_config::resolve(SCHEMA, None, user, None);
        let mut issues = Vec::new();
        let next = Settings::from_resolved(&config, Some(&old), Some(&registered), &mut issues);
        assert_eq!(next.pending, [SIDE_RIGHT]);
        assert_eq!(
            next.mapping.applied(SIDE_RIGHT),
            old.mapping.applied(SIDE_RIGHT)
        );
        assert_eq!(next.mapping.applied(SIDE_HOLD), &[Key::KEY_LEFTCTRL]);
        let restarted = test_settings(user);
        assert!(restarted.pending.is_empty());
        assert!(
            restarted
                .mapping
                .output_keys()
                .any(|key| key == Key::KEY_INSERT)
        );
    }
}
