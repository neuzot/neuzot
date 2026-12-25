//! Read-only, local projections of configured routes. No key capture, command
//! execution, or attempt to predict application focus or firmware macros.
use super::qmk_service::{self, KbdKey, KbdKeymapData, KeymapSource};
use crate::{config::UiLanguage, paths};
use rice_input::shortcuts::{self, KeyBinding};
use serde_json::Value;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Default)]
pub struct Inspector {
    pub selected: Option<usize>,
    pub page: usize,
    pub routes: Vec<Route>,
    remaps: Remaps,
}

#[derive(Default)]
pub struct Route {
    pub input: String,
    pub source: Option<PathBuf>,
    pub action: String,
    pub from_bindings: bool,
}

#[derive(Default)]
struct Remaps {
    files: Vec<(PathBuf, Option<SystemTime>)>,
    failed: usize,
    rules: Vec<Rule>,
    virtual_modifiers: Vec<String>,
}

struct Rule {
    source: PathBuf,
    trigger: String,
    scope: String,
    output: Output,
}

enum Output {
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
    let (vendor, product) = usb?;
    let mut unknown = false;
    for entry in filter.as_array()? {
        let Some(ids) = entry.as_str()?.strip_prefix("ids:") else {
            unknown = true;
            continue;
        };
        let (v, p) = ids.split_once(':')?;
        if u16::from_str_radix(v.trim_start_matches("0x"), 16).ok()? == vendor
            && u16::from_str_radix(p.trim_start_matches("0x"), 16).ok()? == product
        {
            return Some(true);
        }
    }
    (!unknown).then_some(false)
}

impl Remaps {
    fn refresh(&mut self, usb: Option<(u16, u16)>, force: bool) -> bool {
        let root = paths::kbd_config_dir();
        let mut files = Vec::new();
        // Same file set as run-xremap.sh. Parse only on change or explicit refresh.
        for (dir, prefix) in [("common", "xremap-"), ("apps", "")] {
            let mut group = vec![];
            for entry in fs::read_dir(root.join(dir)).into_iter().flatten().flatten() {
                let path = entry.path();
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with('.') || !name.starts_with(prefix) || !name.ends_with(".yml") {
                    continue;
                }
                let stamp = entry
                    .metadata()
                    .ok()
                    .filter(|m| m.is_file())
                    .and_then(|m| m.modified().ok());
                group.push((path, stamp));
            }
            group.sort();
            files.extend(group);
        }
        if !force && self.files == files {
            return false;
        }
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

fn parse_rules(raw: &str, source: &Path, usb: Option<(u16, u16)>) -> Option<(Vec<String>, Vec<Rule>)> {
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
            let scope = if scope.is_empty() {
                String::new()
            } else {
                format!("[{}] ", scope.join("/"))
            };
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
fn key_name(raw: &str) -> String {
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

fn firmware_key(key: &KbdKey) -> Option<String> {
    if let Some(raw) = key.code.strip_prefix("KC_") {
        if matches!(raw, "NO" | "TRNS") {
            return None;
        }
        return Some(key_name(raw));
    }
    let kc = u16::from_str_radix(key.code.strip_prefix("0x")?, 16).ok()?;
    let raw = super::via_hid::basic_qmk_key(kc)?;
    Some(key_name(raw.strip_prefix("KC_")?))
}

fn modifier(raw: &str) -> &str {
    match raw {
        "C" | "CTRL" | "LEFTCTRL" | "RIGHTCTRL" => "Ctrl",
        "S" | "SHIFT" | "SHIFT_L" | "SHIFT_R" => "Shift",
        "ALT" | "ALT_L" | "ALT_R" => "Alt",
        "SUPER" | "SUPER_L" | "SUPER_R" => "Super",
        _ => raw,
    }
}

fn key_matches(name: &str, b: &KeyBinding) -> bool {
    let symbol = key_name(&b.key_name);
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

fn binding_for<'a>(combo: &str, bindings: &'a [KeyBinding]) -> Option<&'a KeyBinding> {
    let mut parts = combo.rsplit('-');
    let key = key_name(parts.next()?);
    let mods: Vec<_> = parts.map(key_name).collect();
    bindings.iter().find(|b| {
        key_matches(&key, b)
            && mods.len() == b.mods.len()
            && b.mods
                .iter()
                .all(|m| mods.iter().any(|part| modifier(part) == m.label()))
    })
}

fn describe(b: &KeyBinding, lang: UiLanguage) -> String {
    let entry = crate::state::locus_state::guide_hotkey(b, lang);
    format!("{} · {}", entry.keys.replace(" + ", "+"), entry.desc)
}

impl Inspector {
    pub fn reload(&mut self, map: &KbdKeymapData, force: bool) -> bool {
        self.remaps.refresh(map.usb_id, force)
    }

    pub fn rebuild(&mut self, map: &KbdKeymapData, layer: usize, bindings: &[KeyBinding], lang: UiLanguage) {
        self.page = 0;
        self.routes.clear();
        let Some(key) = self.selected.and_then(|i| map.layers.get(layer)?.keys.get(i)) else {
            self.selected = None;
            return;
        };
        let Some(name) = firmware_key(key) else {
            self.routes.push(Route {
                input: match key.code.as_str() {
                    "KC_NO" | "XXXXXXX" | "0x0000" => lang.pick("비활성 키", "Disabled key"),
                    "KC_TRNS" | "_______" | "0x0001" => {
                        lang.pick("아래 레이어에 따라 다름", "Depends on lower layers")
                    }
                    _ => lang.pick("펌웨어 동작 확인 필요", "Firmware behavior unknown"),
                }
                .into(),
                action: "—".into(),
                ..Default::default()
            });
            return;
        };
        let holds = self
            .remaps
            .rules
            .iter()
            .filter_map(|r| {
                if let Output::Dual { hold, .. } = &r.output
                    && r.trigger != *hold
                    && r.scope.is_empty()
                    && self.remaps.virtual_modifiers.contains(&key_name(hold))
                {
                    Some((key_name(hold), key_name(&r.trigger)))
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        // Match both the primary key and its physical hold key, e.g. F14 -> F23 + T.
        for rule in &self.remaps.rules {
            let mut related = false;
            let mut parts = vec![];
            let mut trigger_parts = rule.trigger.split('-').peekable();
            while let Some(part) = trigger_parts.next() {
                let norm = key_name(part);
                related |= if trigger_parts.peek().is_some()
                    && matches!(modifier(&norm), "Super" | "Alt" | "Ctrl" | "Shift")
                {
                    name.len() > 1
                        && (norm == name
                            || (matches!(norm.as_str(), "S" | "C" | "CTRL" | "SHIFT" | "SUPER" | "ALT")
                                && modifier(&norm) == modifier(&name)))
                } else {
                    norm == name
                };
                if let Some((_, physical)) = holds.iter().find(|(alias, _)| *alias == norm) {
                    related |= *physical == name;
                    parts.push(format!("{physical}{}({part})", lang.pick(" 홀드", " hold")));
                } else {
                    parts.push(part.to_owned());
                }
            }
            if !related {
                continue;
            }
            let trigger = format!("{}{}", rule.scope, parts.join("+"));
            let mut route = Route {
                source: Some(rule.source.clone()),
                input: trigger.clone(),
                ..Default::default()
            };
            route.action = match &rule.output {
                Output::Keys(to) => {
                    route.input = format!("{trigger} → {to}");
                    route.from_bindings = true;
                    if let Some(binding) = binding_for(to, bindings) {
                        describe(binding, lang)
                    } else {
                        lang.pick("일치하는 단축키 없음", "No matching shortcut").into()
                    }
                }
                Output::Dual { tap, hold } => {
                    route.input = format!(
                        "{trigger} · {} {tap} / {} {hold}",
                        lang.pick("탭", "Tap"),
                        lang.pick("홀드", "Hold")
                    );
                    lang.pick("조합에 따라 다름", "Depends on chord").into()
                }
                Output::Launch {
                    program,
                    missing,
                    drawer,
                } => {
                    if *missing {
                        format!("⚠ {} · {program}", lang.pick("실행 파일 없음", "Unavailable"))
                    } else if let Some(cmd) = drawer {
                        format!("Drawer · {cmd}")
                    } else {
                        format!("{} · {program}", lang.pick("직접 실행", "Direct launch"))
                    }
                }
                Output::Block => lang.pick("입력 차단", "Blocked").into(),
                Output::SetMode(mode) => format!("{} · {mode}", lang.pick("모드 전환", "Set mode")),
                Output::Other => lang
                    .pick("조건부 동작 · 원본 확인", "Conditional · check source")
                    .into(),
            };
            self.routes.push(route);
        }
        // List direct bindings separately, even when an app-specific rule could intercept them.
        for b in bindings {
            let matches_key = key_matches(&name, b);
            let matches_mod = name.len() > 1 && b.mods.iter().any(|m| modifier(&name) == m.label());
            if matches_key || matches_mod {
                self.routes.push(Route {
                    input: format!("{name} · {}", lang.pick("직접 매핑", "Direct binding")),
                    source: None,
                    action: describe(b, lang),
                    from_bindings: true,
                });
            }
        }
        if self.routes.is_empty() {
            self.routes.push(Route {
                input: name,
                action: lang.pick("관련 설정 없음", "No related rules").into(),
                ..Default::default()
            });
        }
    }

    pub fn source(&self, row: usize, map: &KbdKeymapData) -> Option<PathBuf> {
        let route = self.routes.get(self.page);
        match row {
            0 if self.selected.is_none() => Some(qmk_service::manifest_path()),
            0 => Some(map.keymap_path.clone()),
            1 if route.is_none() => Some(paths::kbd_config_dir()),
            1 => route?.source.clone(),
            2 if route.is_none_or(|r| r.from_bindings) => shortcuts::keybinds_path(),
            2 => route?.source.clone(),
            _ => None,
        }
    }

    pub fn rows(
        &self,
        map: &KbdKeymapData,
        layer: usize,
        shortcuts: &crate::cheatsheet::ShortcutCache,
        lang: UiLanguage,
    ) -> [String; 3] {
        let source = match map.source {
            KeymapSource::ViaLive => lang.pick("VIA 기기", "VIA device"),
            KeymapSource::ViaCache => lang.pick("VIA 캐시", "VIA cache"),
            KeymapSource::Vial => lang.pick("Vial 파일", "Vial file"),
            KeymapSource::Qmk => lang.pick("QMK 소스", "QMK source"),
        };
        let mut firmware = lang.pick("데이터 없음", "Unavailable").to_string();
        if let Some(layer) = map.layers.get(layer) {
            firmware = format!("{source} · {}", layer.name);
            if let Some(key) = self.selected.and_then(|i| layer.keys.get(i)) {
                firmware = format!("{} · {} · {source}", key.label, key.code);
            }
        }
        let (mut input, mut action) = if let Some(r) = self.routes.get(self.page) {
            (r.input.clone(), r.action.clone())
        } else {
            (
                format!(
                    "xremap · {} {}",
                    self.remaps.rules.len(),
                    lang.pick("개 규칙", "rules")
                ),
                format!(
                    "{} {}",
                    shortcuts.bindings().len(),
                    lang.pick("개 단축키", "shortcuts")
                ),
            )
        };
        if self.remaps.failed > 0 {
            input = format!(
                "⚠ {} {} · {input}",
                self.remaps.failed,
                lang.pick("개 읽기 실패", "unread files")
            );
        }
        if self.routes.get(self.page).is_none_or(|r| r.from_bindings) {
            if shortcuts.stale {
                action = format!(
                    "⚠ {} · {action}",
                    lang.pick("마지막 정상 설정", "Last valid settings")
                );
            } else if shortcuts.skipped > 0 && self.selected.is_none() {
                action = format!(
                    "⚠ {action} · {} {}",
                    shortcuts.skipped,
                    lang.pick("개 중복·오류 제외", "duplicates or invalid entries skipped")
                );
            }
        }
        [firmware, input, action]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::UiLanguage::En;

    fn fixture() -> (Inspector, KbdKeymapData, Vec<KeyBinding>) {
        let yaml = r#"
virtual_modifiers: [F23]
modmap:
  - remap:
      F14: { alone: F14, held: F23 }
      BTN_SIDE: { alone: BTN_SIDE, held: Super_L }
keymap:
  - exact_match: true
    remap:
      F23-t: Super_L-t
      Super_L-t: Super_L-t
      F23-KEY_7: Super_L-Alt_L-KEY_2
      F23-Space: Super_L-BackSlash
      F23-j: {launch: [neuzot-drawer, ipc, smart-focus, left]}
      F23-Enter: {launch: [/does-not-exist/helper, private-argument]}
      C-F14: F15
      F14: Space
  - application: {only: [editor]}
    remap: {C-t: C-Tab}
  - mode: test
    remap: {F14: F14}
"#;
        let mut inspector = Inspector::default();
        (inspector.remaps.virtual_modifiers, inspector.remaps.rules) =
            parse_rules(yaml, Path::new("common/xremap-test.yml"), None).unwrap();
        let map = KbdKeymapData {
            layers: qmk_service::parse_qmk_keymap(
                "[0] = LAYOUT(KC_F14, KC_T, KC_J, KC_ENT, KC_C, TH_LALT, KC_TRNS, KC_F17)",
            ),
            ..Default::default()
        };
        let bindings = shortcuts::parse(
            r#"{"bindings":[
            {"key":"t","mods":["super"],"action":"spawn-terminal"},
            {"key":"XF86Launch6","action":"spawn neuzot-drawer ipc translate popup"},
            {"key":"XF86Launch8","action":"toggle-fullscreen"},
            {"key":"backslash","mods":["super"],"action":"toggle-floating"},
            {"key":"2","mods":["alt","super"],"action":"layout tile"}
        ]}"#,
            |_, e| panic!("{e}"),
        )
        .unwrap();
        (inspector, map, bindings)
    }

    #[test]
    fn hold_and_physical_key_both_find_the_same_shortcut_and_preserve_scope() {
        let (mut inspector, map, bindings) = fixture();
        for i in [0, 1] {
            inspector.selected = Some(i);
            inspector.rebuild(&map, 0, &bindings, En);
            let route = inspector
                .routes
                .iter()
                .find(|r| r.input.contains("F23)+t"))
                .unwrap();
            assert!(route.input.contains("F14 hold"));
            assert!(route.action.contains("Open terminal"));
            assert!(route.from_bindings);
        }
        assert!(inspector.routes.iter().any(|r| r.input.starts_with("[app] ")));
        assert!(inspector.routes.iter().all(|r| !r.input.contains("BTN_SIDE")));
        assert!(
            inspector
                .routes
                .iter()
                .any(|r| r.input.contains("Direct binding"))
        );
        inspector.selected = Some(0);
        inspector.rebuild(&map, 0, &bindings, En);
        for expected in ["XF86Launch6", "Toggle floating", "Tile layout"] {
            assert!(
                inspector.routes.iter().any(|r| r.action.contains(expected)),
                "{expected}"
            );
        }
        assert!(inspector.routes.iter().any(|r| r.input.starts_with("[mode] ")));
    }

    #[test]
    fn direct_launch_never_fabricates_a_binding_or_exposes_arbitrary_arguments() {
        let (mut inspector, map, bindings) = fixture();
        inspector.selected = Some(2);
        inspector.rebuild(&map, 0, &bindings, En);
        assert_eq!(inspector.routes[0].action, "Drawer · smart-focus left");
        assert_eq!(inspector.source(2, &map), inspector.source(1, &map));
        inspector.selected = Some(3);
        inspector.rebuild(&map, 0, &bindings, En);
        assert_eq!(inspector.routes[0].action, "⚠ Unavailable · helper");
    }

    #[test]
    fn symbols_modifiers_and_non_basic_codes_do_not_collapse_into_shortcuts() {
        let (mut inspector, map, bindings) = fixture();
        for (index, text) in [(4, "No related rules"), (5, "—"), (6, "—"), (7, "XF86Launch8")] {
            inspector.selected = Some(index);
            inspector.rebuild(&map, 0, &bindings, En);
            assert_eq!(inspector.routes.len(), 1);
            assert!(inspector.routes[0].action.contains(text));
        }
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
        assert!(binding_for("Super_L-Shift-t", &bindings).is_none());
        inspector.rebuild(&map, 1, &bindings, En);
        assert!(inspector.routes.is_empty() && inspector.selected.is_none());
    }

    #[test]
    fn usb_filter_excludes_other_models_and_malformed_documents_are_reported() {
        let raw = r#"keymap:
  - device: {only: ["ids:0x1234:0x10"]}
    remap: {Super_L-Up: Super_L-Shift-Up}"#;
        let path = Path::new("common/xremap-test.yml");
        assert!(parse_rules(raw, path, Some((1, 2))).unwrap().1.is_empty());
        assert_eq!(parse_rules(raw, path, Some((0x1234, 16))).unwrap().1.len(), 1);
        assert!(parse_rules("keymap: [", path, None).is_none());
    }
}
