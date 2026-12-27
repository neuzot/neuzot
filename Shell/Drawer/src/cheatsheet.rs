use crate::config::UiLanguage;
use rice_input::shortcuts::{self, KeyBinding};
use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuideHotkey {
    pub keys: String,
    pub category: String,
    pub desc: String,
}

fn format_key_label(key: &str) -> String {
    match key.trim() {
        "space" => "Space".to_string(),
        "comma" => ",".to_string(),
        "period" => ".".to_string(),
        "equal" => "=".to_string(),
        "minus" => "-".to_string(),
        "Return" | "return" | "enter" => "Enter".to_string(),
        "Escape" | "escape" => "Esc".to_string(),
        k if k.len() == 1 => k.to_ascii_uppercase(),
        k => k.to_string(),
    }
}

fn infer_keybind_category(action: &str, lang: UiLanguage) -> &'static str {
    let a = action.trim();
    if a.starts_with("ws ") || a.starts_with("move-ws ") {
        lang.pick("작업 공간", "Workspace")
    } else if a.starts_with("focus") {
        lang.pick("포커스", "Focus")
    } else if a.starts_with("toggle-")
        || a.starts_with("layout ")
        || a.starts_with("resize-focused ")
        || a.starts_with("move-tile ")
        || matches!(a, "close" | "overview")
    {
        lang.pick("창", "Window")
    } else if a == "reload" || a == "quit" {
        lang.pick("시스템", "System")
    } else if a.starts_with("spawn") {
        lang.pick("앱과 명령", "Apps & Commands")
    } else {
        lang.pick("일반", "General")
    }
}

pub(crate) fn guide_hotkeys(
    bindings: &[KeyBinding],
    lang: UiLanguage,
) -> Vec<GuideHotkey> {
    bindings.iter().map(|b| guide_hotkey(b, lang)).collect()
}

pub(crate) fn guide_hotkey(
    b: &KeyBinding,
    lang: UiLanguage,
) -> GuideHotkey {
    let mut parts: Vec<_> = b.mods.iter().map(|m| m.label()).collect();
    let key = format_key_label(&b.key_name);
    parts.push(&key);
    GuideHotkey {
        keys: parts.join(" + "),
        category: b.category.clone()
            .unwrap_or_else(|| infer_keybind_category(&b.action_text, lang).to_string()),
        desc: b.desc.clone()
            .unwrap_or_else(|| binding_label(&b.action_text, lang)),
    }
}

#[cfg(test)]
impl ShortcutCache {
    pub(crate) fn from_json(raw: &str) -> Self {
        Self {
            bindings: shortcuts::parse(raw, |_, _| {}).unwrap_or_default(),
            ..Self::default()
        }
    }
}

#[cfg(test)]
pub(crate) fn parse_keybinds_json_hotkeys(raw: &str, lang: UiLanguage) -> Vec<GuideHotkey> {
    guide_hotkeys(ShortcutCache::from_json(raw).bindings(), lang)
}

#[derive(Debug, Clone)]
pub struct KeybindItem {
    pub combo: String,
    pub desc: String,
}

#[derive(Debug, Clone)]
pub struct KeybindSection {
    pub title: String,
    pub items: Vec<KeybindItem>,
}

#[derive(Default)]
pub struct ShortcutCache {
    path: Option<PathBuf>,
    modified: Option<SystemTime>,
    language: Option<UiLanguage>,
    bindings: Vec<KeyBinding>,
    pub stale: bool,
    pub skipped: usize,
}

impl ShortcutCache {
    pub fn bindings(&self) -> &[KeyBinding] {
        &self.bindings
    }

    pub fn refresh(&mut self, lang: UiLanguage, force: bool) -> Option<Vec<GuideHotkey>> {
        self.refresh_from(&shortcuts::keybinds_path()?, lang, force)
    }

    fn refresh_from(&mut self, path: &Path, lang: UiLanguage, force: bool) -> Option<Vec<GuideHotkey>> {
        let modified = path.metadata().and_then(|m| m.modified()).ok();
        let language_changed = self.language != Some(lang);
        if force || self.path.as_deref() != Some(path) || self.modified != modified {
            self.path = Some(path.to_owned());
            self.modified = modified;
            let mut skipped = 0;
            match shortcuts::load(path, |_, _| skipped += 1) {
                Ok(bindings) => {
                    self.bindings = bindings;
                    self.skipped = skipped;
                    self.stale = false;
                }
                Err(_) => {
                    self.stale = true;
                    if !language_changed { return None; }
                }
            }
        } else if !language_changed {
            return None;
        }
        self.language = Some(lang);
        Some(guide_hotkeys(&self.bindings, lang))
    }
}

pub(crate) fn keybind_sections(hotkeys: &[GuideHotkey], lang: UiLanguage) -> Vec<KeybindSection> {
    let mut sections: Vec<KeybindSection> = Vec::new();
    for hk in hotkeys {
        let item = KeybindItem { combo: hk.keys.clone(), desc: hk.desc.clone() };
        if let Some(section) = sections.iter_mut().find(|s| s.title == hk.category) {
            section.items.push(item);
        } else {
            sections.push(KeybindSection { title: hk.category.clone(), items: vec![item] });
        }
    }
    sections.push(drawer_shortcuts(lang));
    sections
}

pub(crate) fn drawer_shortcuts(lang: crate::config::UiLanguage) -> KeybindSection {
    let shortcut = |combo: &str, ko, en| KeybindItem {
        combo: combo.to_string(),
        desc: lang.pick(ko, en).to_string(),
    };
    KeybindSection {
        title: lang.pick("드로어 기본 단축키", "Drawer shortcuts").to_string(),
        items: vec![
            shortcut("Alt", "가리킨 요소 이름 보기", "Show the name under the pointer"),
            shortcut("Alt + Click", "요소 이름 복사", "Copy element name"),
            shortcut("Ctrl + Tab", "다음 탭", "Next tab"),
            shortcut("Ctrl + Shift + Tab", "이전 탭", "Previous tab"),
            shortcut("Ctrl + F", "시스템에서 단축키 검색", "Find shortcuts in System"),
            shortcut("Ctrl + Shift + F", "터미널에서 검색", "Find in terminal"),
            shortcut("Ctrl + Z / Ctrl + Y", "실행 취소 · 다시 실행", "Undo or redo"),
            shortcut("Esc", "메뉴 닫기 · 검색 지우기 · 포커스 해제", "Dismiss, clear or release focus"),
            shortcut("Up / Down", "목록 이동", "Navigate lists"),
            shortcut("Enter", "메시지 전송 · 앱 실행", "Send a message or launch an app"),
            shortcut("Ctrl + C / X / V", "입력창 복사 · 잘라내기 · 붙여넣기", "Copy, cut or paste"),
        ],
    }
}

pub(crate) fn binding_label(raw: &str, lang: crate::config::UiLanguage) -> String {
    let (action, arg) = raw.split_once(' ').unwrap_or((raw, ""));
    match (action, arg) {
        ("ws", "prev") => lang.pick("이전 워크스페이스", "Previous workspace").into(),
        ("ws", "next") => lang.pick("다음 워크스페이스", "Next workspace").into(),
        ("ws", "prev-used") => lang.pick("창 있는 이전 워크스페이스", "Previous occupied workspace").into(),
        ("ws", "next-used") => lang.pick("창 있는 다음 워크스페이스", "Next occupied workspace").into(),
        ("move-ws", "prev") => lang.pick("창을 이전 워크스페이스로", "Move window to previous workspace").into(),
        ("move-ws", "next") => lang.pick("창을 다음 워크스페이스로", "Move window to next workspace").into(),
        ("ws", n) if n.parse::<usize>().is_ok() =>
            format!("{} {n}", lang.pick("작업 공간 전환", "Switch to workspace")),
        ("move-ws", n) if n.parse::<usize>().is_ok() =>
            format!("{} {n}", lang.pick("창 이동 · 작업 공간", "Move window to workspace")),
        ("focus-dir", "up") => lang.pick("위쪽 창 포커스", "Focus window above").into(),
        ("focus-dir", "down") => lang.pick("아래쪽 창 포커스", "Focus window below").into(),
        ("focus-dir", "left") => lang.pick("왼쪽 창 포커스", "Focus window on left").into(),
        ("focus-dir", "right") => lang.pick("오른쪽 창 포커스", "Focus window on right").into(),
        ("focus", "prev") => lang.pick("이전 창 포커스", "Focus previous window").into(),
        ("focus", "next") => lang.pick("다음 창 포커스", "Focus next window").into(),
        ("move-tile", "up") => lang.pick("창 위로 이동", "Move window up").into(),
        ("move-tile", "down") => lang.pick("창 아래로 이동", "Move window down").into(),
        ("move-tile", "left") => lang.pick("창 왼쪽으로 이동", "Move window left").into(),
        ("move-tile", "right") => lang.pick("창 오른쪽으로 이동", "Move window right").into(),
        ("resize-focused", "height 50") => lang.pick("창 높이 확대", "Increase height").into(),
        ("resize-focused", "height -50") => lang.pick("창 높이 축소", "Decrease height").into(),
        ("close", "") => lang.pick("창 닫기", "Close window").into(),
        ("toggle-floating", "") => lang.pick("플로팅 전환", "Toggle floating").into(),
        ("toggle-fullscreen", "") => lang.pick("전체화면 전환", "Toggle full screen").into(),
        ("toggle-maximized", "") => lang.pick("최대화 전환", "Toggle maximization").into(),
        ("overview", "") => lang.pick("오버뷰 토글", "Toggle overview").into(),
        ("layout", "next") => lang.pick("레이아웃 순환", "Cycle layouts").into(),
        ("layout", "tile") => lang.pick("타일 배치", "Tile layout").into(),
        ("layout", "center_tile" | "ct") => lang.pick("중앙 타일 배치", "Center tile layout").into(),
        ("layout", "floating") => lang.pick("자유 배치", "Floating layout").into(),
        ("layout", "scroller") => lang.pick("스크롤 배치", "Scroller layout").into(),
        ("reload", "") => lang.pick("설정 리로드", "Reload settings").into(),
        ("quit", "") => lang.pick("세션 종료", "End session").into(),
        ("spawn-terminal", "") => lang.pick("터미널 열기", "Open terminal").into(),
        ("spawn", "neuzot-mouse-popup cursor") => lang.pick("커서 단어 번역", "Translate word under pointer").into(),
        ("spawn", _) => humanize_spawn(arg, lang),
        _ => raw.to_owned(),
    }
}

fn humanize_spawn(full_arg: &str, lang: crate::config::UiLanguage) -> String {
    if full_arg.contains("drawer smart-toggle") {
        return lang.pick("드로어 열기/포커스 토글", "Open or focus drawer").to_string();
    }
    if full_arg.contains("drawer next-tab") {
        return lang.pick("드로어 다음 탭", "Next drawer tab").to_string();
    }
    if full_arg.contains("drawer prev-tab") {
        return lang.pick("드로어 이전 탭", "Previous drawer tab").to_string();
    }
    if full_arg.contains("drawer toggle-side") {
        return lang.pick("드로어 좌/우 위치 전환", "Switch drawer side").to_string();
    }
    if full_arg.contains("drawer close") {
        return lang.pick("드로어 닫기", "Close drawer").to_string();
    }
    if full_arg.contains("translate popup") || full_arg.contains("neuzot-mouse-popup selection") {
        return lang.pick("선택 텍스트 미니 번역 팝업", "Translate selection").to_string();
    }
    if full_arg.contains("smart-focus left") {
        return lang.pick("왼쪽 타일/드로어 포커스", "Focus left tile or drawer").to_string();
    }
    if full_arg.contains("smart-focus right") {
        return lang.pick("오른쪽 타일/드로어 포커스", "Focus right tile or drawer").to_string();
    }
    if full_arg.contains("volume up") {
        return lang.pick("볼륨 증가", "Volume up").to_string();
    }
    if full_arg.contains("volume down") {
        return lang.pick("볼륨 감소", "Volume down").to_string();
    }
    if full_arg.contains("volume mic-mute") {
        return lang.pick("마이크 음소거 토글", "Toggle microphone mute").to_string();
    }
    if full_arg.contains("volume mute") {
        return lang.pick("출력 음소거 토글", "Toggle output mute").to_string();
    }
    if full_arg.contains("org.chromium.Chromium") {
        return lang.pick("Chromium 웹 브라우저 실행", "Launch Chromium").to_string();
    }
    if full_arg.contains("gio open") {
        return lang.pick("기본 파일 매니저 실행", "Open file manager").to_string();
    }
    if full_arg.contains("tab apps") {
        return lang.pick("파일에서 앱 보기", "Show apps in Files").to_string();
    }
    if full_arg.contains("tab files") {
        return lang.pick("파일 탐색 열기", "Browse files").to_string();
    }
    if full_arg.contains("tab ai") {
        return lang.pick("AI 탭 열기", "Open AI tab").to_string();
    }
    if full_arg.contains("smart-close") {
        return lang.pick("창 / 드로어 스마트 닫기", "Close window or drawer").to_string();
    }
    if full_arg.contains("smart-width-adjust -") {
        return lang.pick("창 / 드로어 너비 축소", "Decrease width").to_string();
    }
    if full_arg.contains("smart-width-adjust") {
        return lang.pick("창 / 드로어 너비 확장", "Increase width").to_string();
    }
    if full_arg.contains("smart-width-cycle") {
        return lang.pick("드로어 너비 순환", "Cycle drawer width").to_string();
    }
    if full_arg.contains("nvidia-recover") {
        return lang.pick("NVIDIA 그래픽 복구", "Recover NVIDIA graphics").to_string();
    }
    if full_arg.contains("voice-stt") {
        return lang.pick("음성 받아쓰기 토글", "Toggle voice input").to_string();
    }
    if full_arg.trim() == "firefox" {
        return lang.pick("Firefox 실행", "Launch Firefox").to_string();
    }
    if full_arg.contains("screen-zoom") {
        return lang.pick("화면 돋보기 / 줌", "Screen magnifier").to_string();
    }
    if full_arg.contains("neuzot-drawer ipc cheatsheet") {
        return lang.pick("단축키 치트시트 열기", "Show shortcuts").to_string();
    }
    if full_arg.contains("wpctl set-volume") && full_arg.contains('+') {
        return lang.pick("볼륨 +5%", "Volume +5%").to_string();
    }
    if full_arg.contains("wpctl set-volume") && full_arg.contains('-') {
        return lang.pick("볼륨 -5%", "Volume -5%").to_string();
    }
    if full_arg.contains("DEFAULT_AUDIO_SINK@ toggle") {
        return lang.pick("음소거 토글", "Toggle mute").to_string();
    }
    if full_arg.contains("DEFAULT_AUDIO_SOURCE@ toggle") {
        return lang.pick("마이크 음소거 토글", "Toggle microphone mute").to_string();
    }
    if lang == crate::config::UiLanguage::En { format!("Run: {full_arg}") } else { format!("실행: {full_arg}") }
}

#[cfg(test)]
mod language_tests {
    use super::*;
    use crate::config::UiLanguage::{En, Ko};

    #[test]
    fn generated_window_controls_follow_the_selected_language() {
        for (action, ko, en) in [
            ("resize-focused height 50", "창 높이 확대", "Increase height"),
            ("resize-focused height -50", "창 높이 축소", "Decrease height"),
            ("layout center_tile", "중앙 타일 배치", "Center tile layout"),
            ("spawn neuzot-drawer ipc cheatsheet toggle", "단축키 치트시트 열기", "Show shortcuts"),
            ("spawn neuzot-drawer ipc smart-width-cycle", "드로어 너비 순환", "Cycle drawer width"),
        ] {
            assert_eq!(binding_label(action, Ko), ko);
            assert_eq!(binding_label(action, En), en);
        }
        assert_eq!(binding_label("resize-focused height 75", Ko), "resize-focused height 75");
    }

    #[test]
    fn configured_shortcuts_keep_categories_and_custom_labels_alongside_drawer_keys() {
        let raw = r#"{"bindings":[
            {"mods":["super"],"key":"1","action":"ws 1"},
            {"mods":["super"],"key":"f","action":"toggle-fullscreen","desc":"내 화면"},
            {"mods":["super"],"key":"WheelUp","action":"ws prev-used"}
        ]}"#;
        for lang in [Ko, En] {
            let entries = parse_keybinds_json_hotkeys(raw, lang);
            let sections = keybind_sections(&entries, lang);
            assert_eq!(sections.len(), 3);
            assert_eq!(sections[0].title, lang.pick("작업 공간", "Workspace"));
            assert_eq!(sections[0].items[0].combo, "Super + 1");
            assert_eq!(sections[0].items[1].combo, "Super + WheelUp");
            assert_eq!(sections[0].items[1].desc, lang.pick("창 있는 이전 워크스페이스", "Previous occupied workspace"));
            assert_eq!(sections[1].items[0].desc, "내 화면");
            assert_eq!(sections[2].title, lang.pick("드로어 기본 단축키", "Drawer shortcuts"));
        }
    }

    #[test]
    fn source_change_refreshes_bindings_even_when_timestamps_match() {
        let dir =
            std::env::temp_dir().join(format!("neuzot-shortcut-layers-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let old = dir.join("legacy.json");
        let new = dir.join("personal.json");
        std::fs::write(&old, r#"{"bindings":[{"key":"q","action":"close"}]}"#).unwrap();
        std::fs::write(&new, r#"{"bindings":[]}"#).unwrap();
        let time = old.metadata().unwrap().modified().unwrap();
        std::fs::File::open(&new)
            .unwrap()
            .set_modified(time)
            .unwrap();
        let mut cache = ShortcutCache::default();
        assert_eq!(cache.refresh_from(&old, En, false).unwrap().len(), 1);
        assert!(cache.refresh_from(&new, En, false).unwrap().is_empty());
        assert_eq!(cache.refresh_from(&old, En, false).unwrap().len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn updates_and_deletion_refresh_the_guide_and_partial_writes_keep_the_previous_rows() {
        let dir = std::env::temp_dir().join(format!("neuzot-shortcuts-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("keybinds.json");
        let mut cache = ShortcutCache::default();
        assert!(cache.refresh_from(&path, En, false).unwrap().is_empty());
        std::fs::write(&path, r#"{"bindings":[{"key":"Up","action":"resize-focused height 50"}]}"#).unwrap();
        let rows = cache.refresh_from(&path, En, false).unwrap();
        assert_eq!(rows[0].desc, "Increase height");
        assert!(cache.refresh_from(&path, En, false).is_none());
        std::fs::write(&path, "{").unwrap();
        assert!(cache.refresh_from(&path, En, true).is_none());
        assert!(cache.stale);
        assert_eq!(cache.refresh_from(&path, Ko, false).unwrap()[0].desc, "창 높이 확대");
        std::fs::remove_file(&path).unwrap();
        assert!(cache.refresh_from(&path, Ko, false).unwrap().is_empty());
        assert!(!cache.stale);
        std::fs::write(&path, r#"{"bindings":[{"key":"Up","action":"quit"},{"key":"Up","action":"close"},{}]}"#).unwrap();
        assert_eq!(cache.refresh_from(&path, Ko, true).unwrap().len(), 1);
        assert_eq!(cache.skipped, 2);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn drawer_shortcuts_remain_available_without_configured_bindings() {
        let sections = keybind_sections(&[], En);
        assert_eq!(sections.len(), 1);
        assert!(sections[0].items.iter().any(|key| key.combo == "Alt + Click" && key.desc == "Copy element name"));
    }

    #[test]
    fn drawer_width_help_localizes_missing_descriptions_and_keeps_custom_ones() {
        let raw = r#"{"bindings":[
            {"key":"a","action":"spawn neuzot-drawer ipc smart-width-cycle"},
            {"key":"b","action":"spawn neuzot-drawer ipc smart-width-cycle","desc":"내 단축키"},
            {"key":"Up","action":"resize-focused height 50"}
        ]}"#;
        let ko = parse_keybinds_json_hotkeys(raw, Ko);
        let en = parse_keybinds_json_hotkeys(raw, En);
        assert_eq!(ko[0].desc, "드로어 너비 순환");
        assert_eq!(en[0].desc, "Cycle drawer width");
        assert_eq!(ko[1].desc, "내 단축키");
        assert_eq!(en[1].desc, ko[1].desc);
        assert_eq!(en[2].category, "Window");
        assert_eq!(ko[2].category, "창");
    }

    #[test]
    fn invalid_rows_do_not_hide_valid_shortcuts_or_create_unmodified_keys() {
        let raw = r#"{"bindings":[
            {"mods":["mod4"],"key":"space","action":"overview"},
            {"mods":"ctrl","key":"q","action":"close"},
            {"mods":["supr"],"key":"r","action":"reload"},
            {"key":"a"},
            {"key":"NotAnXkbKey","action":"quit"},
            {"key":"r","action":"ws 10"},
            {"key":"WheelUp ","action":"ws prev"},
            {"mods":["logo","super"],"key":"Space","action":"quit"},
            {"mods":["shift","ctrl"],"key":"x","action":"overview","desc":77},
            {"mods":["control","SHIFT"],"key":"x","action":"quit"},
            {"key":"XF86Launch6","action":"spawn neuzot-mouse-popup selection"}
        ]}"#;
        let rows = parse_keybinds_json_hotkeys(raw, En);
        let keys: Vec<_> = rows.iter().map(|hk| hk.keys.as_str()).collect();
        assert_eq!(keys, ["Super + Space", "Shift + Ctrl + X", "XF86Launch6"]);
        assert!(parse_keybinds_json_hotkeys("invalid", En).is_empty());
    }

    #[test]
    fn parses_keybinds_json_hotkeys_with_optional_metadata() {
        let raw = r#"{
          "bindings": [
            { "mods": ["super"], "key": "space", "action": "spawn neuzot-drawer ipc drawer smart-toggle", "category": "Apps", "desc": "드로어 열기" },
            { "mods": ["super", "shift"], "key": "1", "action": "move-ws 1" }
          ]
        }"#;
        let items = parse_keybinds_json_hotkeys(raw, En);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].keys, "Super + Space");
        assert_eq!(items[0].category, "Apps");
        assert_eq!(items[0].desc, "드로어 열기");
        assert_eq!(items[1].keys, "Super + Shift + 1");
        assert_eq!(items[1].category, "Workspace");
        assert_eq!(items[1].desc, "Move window to workspace 1");
        let ko = parse_keybinds_json_hotkeys(raw, Ko);
        assert_eq!(ko[0].desc, items[0].desc);
        assert_eq!(ko[1].keys, items[1].keys);
        assert_eq!(ko[1].desc, "창 이동 · 작업 공간 1");
    }
}
