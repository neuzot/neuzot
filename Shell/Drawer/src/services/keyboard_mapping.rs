//! Read-only, local projections of configured routes. No key capture, command
//! execution, or attempt to predict application focus or firmware macros.
use crate::config::UiLanguage;
use neuzot_keyboard::{
    KbdKeymapData, KeymapSource, kbd_config_dir,
    xremap::{Output, Remaps, firmware_key, key_matches, key_name, modifier},
};
use rice_input::shortcuts::{self, KeyBinding};
use std::path::PathBuf;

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

fn binding_for<'a>(combo: &str, bindings: &'a [KeyBinding]) -> Option<&'a KeyBinding> {
    let mut parts = combo.rsplit('-');
    let key = key_name(parts.next()?);
    let mods: Vec<_> = parts.map(key_name).collect();
    bindings.iter().find(|b| {
        key_matches(&key, &b.key_name)
            && mods.len() == b.mods.len()
            && b.mods
                .iter()
                .all(|m| mods.iter().any(|part| modifier(part) == m.label()))
    })
}

fn describe(b: &KeyBinding, lang: UiLanguage) -> String {
    let entry = crate::cheatsheet::guide_hotkey(b, lang);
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
        let holds: Vec<_> = self.remaps.holds().collect();
        // Match both the primary key and its physical hold key, e.g. F14 -> F23 + T.
        for rule in self.remaps.rules() {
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
            let mut trigger = parts.join("+");
            if !rule.scope.is_empty() {
                trigger = format!("[{}] {trigger}", rule.scope.join("/"));
            }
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
            let matches_key = key_matches(&name, &b.key_name);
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
            0 if self.selected.is_none() => Some(neuzot_keyboard::manifest_path()),
            0 => Some(map.keymap_path.clone()),
            1 if route.is_none() => Some(kbd_config_dir()),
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
                    self.remaps.rules().len(),
                    lang.pick("개 규칙", "rules")
                ),
                format!(
                    "{} {}",
                    shortcuts.bindings().len(),
                    lang.pick("개 단축키", "shortcuts")
                ),
            )
        };
        if self.remaps.failed() > 0 {
            input = format!(
                "⚠ {} {} · {input}",
                self.remaps.failed(),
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
        let inspector = Inspector {
            remaps: Remaps::from_yaml(yaml, std::path::Path::new("common/xremap-test.yml"), None)
                .unwrap(),
            ..Default::default()
        };
        let map = KbdKeymapData {
            layers: neuzot_keyboard::parse_qmk_keymap(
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
        assert!(binding_for("Super_L-Shift-t", &bindings).is_none());
        inspector.rebuild(&map, 1, &bindings, En);
        assert!(inspector.routes.is_empty() && inspector.selected.is_none());
    }
}
