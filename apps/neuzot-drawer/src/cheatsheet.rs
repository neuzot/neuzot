use std::fs;
use zbus::blocking::{Proxy, fdo::DBusProxy};
use std::time::Duration;

use crate::paths;

#[derive(Debug, Clone)]
pub struct KeybindItem {
    pub combo: String,
    pub desc: String,
    pub qmk_hint: Option<String>,
    // Only generated workspace shortcuts participate in range grouping.
    tag_kind: Option<TagKind>,
}

#[derive(Debug, Clone)]
pub struct KeybindSection {
    pub title: String,
    pub items: Vec<KeybindItem>,
}

pub fn load_mango_keybinds(lang: crate::config::UiLanguage) -> Vec<KeybindSection> {
    let keybinds_json = paths::config_home().join("neuzot/keybinds.json");

    let mut sections: Vec<KeybindSection> = if let Ok(raw) = fs::read_to_string(&keybinds_json) {
        let hotkeys = crate::state::locus_state::parse_keybinds_json_hotkeys(&raw, lang);
        let mut grouped: Vec<KeybindSection> = Vec::new();
        for hk in hotkeys {
            if let Some(sec) = grouped.iter_mut().find(|s| s.title == hk.category) {
                sec.items.push(KeybindItem {
                    combo: hk.keys,
                    desc: hk.desc,
                    tag_kind: None,
                    qmk_hint: None,
                });
            } else {
                grouped.push(KeybindSection {
                    title: hk.category,
                    items: vec![KeybindItem {
                        combo: hk.keys,
                        desc: hk.desc,
                        tag_kind: None,
                        qmk_hint: None,
                    }],
                });
            }
        }
        grouped
    } else {
        let mango_dir = paths::mango_config_dir();
        let path = mango_dir.join("bind.conf");
        let mut secs = fs::read_to_string(path)
            .map(|raw| parse_bind_conf(&raw, lang))
            .unwrap_or_default();

        // keymodes.toml (예: SUPER+n 레이아웃 선택 모드)
        let keymodes_path = mango_dir.join("keymodes.toml");
        if let Ok(km_raw) = fs::read_to_string(keymodes_path) {
            let km_sections = parse_keymodes_toml(&km_raw, lang);
            secs.extend(km_sections);
        }
        secs
    };

    sections.push(drawer_shortcuts(lang));
    sections
}

pub(crate) fn drawer_shortcuts(lang: crate::config::UiLanguage) -> KeybindSection {
    let shortcut = |combo: &str, ko, en| KeybindItem {
        combo: combo.to_string(),
        desc: lang.pick(ko, en).to_string(),
        tag_kind: None,
        qmk_hint: None,
    };
    KeybindSection {
        title: lang.pick("드로어 기본 단축키", "Drawer shortcuts").to_string(),
        items: vec![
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

fn parse_bind_conf(raw: &str, lang: crate::config::UiLanguage) -> Vec<KeybindSection> {
    let mut sections: Vec<KeybindSection> = Vec::new();
    let mut cur_title = String::from(lang.pick("일반", "General"));
    let mut cur_items: Vec<KeybindItem> = Vec::new();
    let mut pending_comment: Option<(Option<String>, String)> = None;

    for raw_line in raw.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            pending_comment = None;
            continue;
        }
        if let Some(comment) = line.strip_prefix('#') {
            let trimmed = comment.trim();
            if trimmed.is_empty() || trimmed.starts_with('(') || trimmed.starts_with("bind=") {
                continue;
            }
            if let Some((hint, desc)) = parse_item_comment(trimmed) {
                pending_comment = Some((hint, desc));
                continue;
            }
            if is_section_header(trimmed) {
                let title = clean_section_title(trimmed);
                if !title.is_empty() {
                    if !cur_items.is_empty() {
                        sections.push(KeybindSection {
                            title: cur_title,
                            items: std::mem::take(&mut cur_items),
                        });
                    }
                    cur_title = title;
                    pending_comment = None;
                }
            }
            continue;
        }

        if let Some(rest) = line.strip_prefix("bind=") {
            let parts: Vec<&str> = rest.splitn(4, ',').collect();
            if parts.len() >= 3 {
                let mods = parts[0].trim();
                let key = parts[1].trim();
                let action = parts[2].trim();
                let arg = parts.get(3).map(|s| s.trim()).unwrap_or("");
                let combo = if mods.eq_ignore_ascii_case("NONE") || mods.is_empty() {
                    humanize_key(key)
                } else {
                    format!("{} + {}", humanize_mods(mods), humanize_key(key))
                };
                let (comment_hint, comment_desc) = pending_comment
                    .take()
                    .map(|(h, d)| (h, Some(d)))
                    .unwrap_or((None, None));
                let tag_kind = match (comment_desc.is_some(), action) {
                    (false, "view") => Some(TagKind::View),
                    (false, "tag") => Some(TagKind::Move),
                    (false, "toggleview") => Some(TagKind::MultiView),
                    _ => None,
                };
                let desc = comment_desc.unwrap_or_else(|| humanize_action(action, arg, lang));
                let qmk_hint = comment_hint.or_else(|| fallback_qmk_hint(&combo));
                cur_items.push(KeybindItem {
                    combo,
                    desc,
                    qmk_hint,
                    tag_kind,
                });
            }
        } else if let Some(rest) = line.strip_prefix("axisbind=") {
            let parts: Vec<&str> = rest.splitn(4, ',').collect();
            if parts.len() >= 3 {
                let mods = parts[0].trim();
                let dir = parts[1].trim();
                let action = parts[2].trim();
                let arg = parts.get(3).map(|s| s.trim()).unwrap_or("");
                let wheel = match dir.to_ascii_uppercase().as_str() {
                    "UP" => "Wheel ↑",
                    "DOWN" => "Wheel ↓",
                    _ => dir,
                };
                let combo = if mods.eq_ignore_ascii_case("NONE") || mods.is_empty() {
                    wheel.to_string()
                } else {
                    format!("{} + {wheel}", humanize_mods(mods))
                };
                let (comment_hint, comment_desc) = pending_comment
                    .take()
                    .map(|(h, d)| (h, Some(d)))
                    .unwrap_or((None, None));
                let tag_kind = match (comment_desc.is_some(), action) {
                    (false, "view") => Some(TagKind::View),
                    (false, "tag") => Some(TagKind::Move),
                    (false, "toggleview") => Some(TagKind::MultiView),
                    _ => None,
                };
                let desc = comment_desc.unwrap_or_else(|| humanize_action(action, arg, lang));
                let qmk_hint = comment_hint.or_else(|| fallback_qmk_hint(&combo));
                cur_items.push(KeybindItem {
                    combo,
                    desc,
                    qmk_hint,
                    tag_kind,
                });
            }
        }
    }

    if !cur_items.is_empty() {
        sections.push(KeybindSection {
            title: cur_title,
            items: cur_items,
        });
    }

    for sec in &mut sections {
        compact_directional_items(&mut sec.items);
        compact_tag_ranges(&mut sec.items, lang);
    }

    sections
}

fn parse_item_comment(trimmed: &str) -> Option<(Option<String>, String)> {
    let rest = trimmed.strip_prefix('[')?;
    let end = rest.find(']')?;
    let hint_raw = rest[..end].trim();
    let desc_raw = rest[end + 1..].trim();
    if desc_raw.is_empty() {
        return None;
    }
    let hint = if hint_raw.is_empty() {
        None
    } else {
        Some(hint_raw.to_string())
    };
    Some((hint, desc_raw.to_string()))
}

fn is_section_header(trimmed: &str) -> bool {
    // 번호가 붙은 섹션 헤더: "1. 포커싱 & 뷰 이동 (...)"
    let mut chars = trimmed.chars().peekable();
    let mut has_digit = false;
    while chars.peek().is_some_and(|c| c.is_ascii_digit()) {
        has_digit = true;
        chars.next();
    }
    if has_digit && chars.next() == Some('.') {
        return true;
    }
    // 파일 상단 메타 주석이나 보조 설명 주석은 섹션으로 취급하지 않음
    if trimmed.starts_with("MangoWC")
        || trimmed.starts_with("Keyboard:")
        || trimmed.contains(" | ")
        || trimmed.contains(" = ")
    {
        return false;
    }
    true
}

fn parse_keymodes_toml(raw: &str, lang: crate::config::UiLanguage) -> Vec<KeybindSection> {
    let mut sections = Vec::new();
    let mut cur_title: Option<String> = None;
    let mut cur_items: Vec<KeybindItem> = Vec::new();

    for raw_line in raw.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(hdr) = line.strip_prefix("[bind.").and_then(|s| s.strip_suffix(']')) {
            if let Some(t) = cur_title.take()
                && !cur_items.is_empty()
            {
                sections.push(KeybindSection {
                    title: t,
                    items: std::mem::take(&mut cur_items),
                });
            }
            let title = if hdr == "layout_select" {
                lang.pick("레이아웃 선택 모드 (SUPER + n 후)", "Layout selection mode (after Super + N)").to_string()
            } else {
                if lang == crate::config::UiLanguage::En { format!("Key mode: {hdr}") } else { format!("키모드: {hdr}") }
            };
            cur_title = Some(title);
            continue;
        }
        if cur_title.is_some()
            && let Some((k, v)) = line.split_once('=')
        {
            let key = humanize_key(k.trim());
            let val = v.trim().trim_matches('"');
            let parts: Vec<&str> = val.splitn(2, ',').collect();
            let action = parts[0].trim();
            let arg = parts.get(1).map(|s| s.trim()).unwrap_or("");
            cur_items.push(KeybindItem {
                combo: key,
                desc: humanize_action(action, arg, lang),
                tag_kind: None,
                qmk_hint: None,
            });
        }
    }

    if let Some(t) = cur_title
        && !cur_items.is_empty()
    {
        sections.push(KeybindSection {
            title: t,
            items: cur_items,
        });
    }
    sections
}

fn compact_directional_items(items: &mut Vec<KeybindItem>) {
    let dir_pairs = [
        (" + i", " + Up", "i / ↑"),
        (" + j", " + Left", "j / ←"),
        (" + k", " + Down", "k / ↓"),
        (" + l", " + Right", "l / →"),
    ];
    let mut remove_indices = Vec::new();
    for i in 0..items.len() {
        if remove_indices.contains(&i) {
            continue;
        }
        for &(vim_sfx, arrow_sfx, merged_key) in &dir_pairs {
            if let Some(prefix) = items[i].combo.strip_suffix(vim_sfx) {
                let target_arrow = format!("{prefix}{arrow_sfx}");
                if let Some(j) = items
                    .iter()
                    .enumerate()
                    .position(|(idx, it)| {
                        idx != i
                            && !remove_indices.contains(&idx)
                            && it.combo == target_arrow
                            && it.desc == items[i].desc
                    })
                {
                    items[i].combo = format!("{prefix} + {merged_key}");
                    remove_indices.push(j);
                    break;
                }
            }
        }
    }
    remove_indices.sort_unstable();
    for idx in remove_indices.into_iter().rev() {
        items.remove(idx);
    }
}

fn compact_tag_ranges(items: &mut Vec<KeybindItem>, lang: crate::config::UiLanguage) {
    let mut out: Vec<KeybindItem> = Vec::with_capacity(items.len());
    let mut i = 0usize;
    while i < items.len() {
        let Some(kind) = items[i].tag_kind else {
            out.push(items[i].clone());
            i += 1;
            continue;
        };
        let mut j = i + 1;
        while j < items.len() && items[j].tag_kind == Some(kind) {
            j += 1;
        }
        let run_len = j - i;
        if run_len >= 4 {
            let group = &items[i..j];
            let (prefix, keys) = extract_common_combo_prefix(group);
            let keys_summary = format_key_list_summary(&keys);
            let combo = if prefix.is_empty() {
                keys_summary
            } else {
                format!("{prefix} + {keys_summary}")
            };
            let desc = match kind {
                TagKind::View => if lang == crate::config::UiLanguage::En { format!("Switch to workspace 1–{run_len}") } else { format!("워크스페이스(태그) 1–{run_len} 이동") },
                TagKind::Move => if lang == crate::config::UiLanguage::En { format!("Move window to workspace 1–{run_len}") } else { format!("창을 워크스페이스(태그) 1–{run_len}로 이동") },
                TagKind::MultiView => if lang == crate::config::UiLanguage::En { format!("Toggle workspace 1–{run_len}") } else { format!("워크스페이스(태그) 1–{run_len} 다중 보기") },
            };
            out.push(KeybindItem {
                combo,
                desc,
                tag_kind: None,
                qmk_hint: None,
            });
        } else {
            out.extend_from_slice(&items[i..j]);
        }
        i = j;
    }
    *items = out;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TagKind {
    View,
    Move,
    MultiView,
}

fn extract_common_combo_prefix(group: &[KeybindItem]) -> (String, Vec<String>) {
    let split: Vec<(&str, &str)> = group
        .iter()
        .map(|it| {
            it.combo
                .rsplit_once(" + ")
                .unwrap_or(("", it.combo.as_str()))
        })
        .collect();
    let first_prefix = split[0].0;
    if !first_prefix.is_empty() && split.iter().all(|(p, _)| *p == first_prefix) {
        (
            first_prefix.to_string(),
            split.into_iter().map(|(_, k)| k.to_string()).collect(),
        )
    } else {
        (
            String::new(),
            group.iter().map(|it| it.combo.clone()).collect(),
        )
    }
}

fn format_key_list_summary(keys: &[String]) -> String {
    if keys.is_empty() {
        return String::new();
    }
    // 연속 숫자 (예: 0..=8) 또는 "` + 1..=8" 압축
    if keys.first().map(|s| s.as_str()) == Some("`")
        && keys.len() >= 3
        && keys[1..].iter().all(|k| k.len() == 1 && k.chars().all(|c| c.is_ascii_digit()))
    {
        return format!("` / {}–{}", keys[1], keys.last().unwrap());
    }
    if keys.len() >= 3
        && keys.iter().all(|k| k.len() == 1 && k.chars().all(|c| c.is_ascii_digit()))
    {
        return format!("{}–{}", keys.first().unwrap(), keys.last().unwrap());
    }
    keys.join(" · ")
}

fn fallback_qmk_hint(combo: &str) -> Option<String> {
    let hint = match combo {
        "F16" => Some("RGui×2"),
        "Alt + Enter" => Some("LGui×2"),
        "F18" => Some("LGui→RGui"),
        "Super + n" => Some("RGui→LGui"),
        "Super + Up" | "Super + Down" => Some("RGui+↑/↓"),
        "Super + Shift + /" => Some("Gui+Sft+(,.)"),
        "Alt + F4" => Some("Alt+_NUM(F4)"),
        _ if combo.starts_with("Super + Ctrl + Shift + ") => Some("RSft→LSft(Ctl)"),
        _ if combo.starts_with("Super + Ctrl + ") => Some("RSft→LSft(Ctl)"),
        _ => None,
    };
    hint.map(str::to_string)
}

fn clean_section_title(raw: &str) -> String {
    let mut t = raw.trim();
    if let Some(pos) = t.rfind(" (") {
        let tail = &t[pos..];
        if tail.ends_with(')') {
            t = t[..pos].trim();
        }
    }
    t.to_string()
}

fn humanize_mods(mods: &str) -> String {
    mods.split('+')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| match p.to_ascii_uppercase().as_str() {
            "SUPER" | "META" | "MOD4" => "Super",
            "CTRL" | "CONTROL" => "Ctrl",
            "SHIFT" => "Shift",
            "ALT" | "MOD1" => "Alt",
            _ => p,
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

fn humanize_key(k: &str) -> String {
    match k {
        "XF86Tools" => "F13".to_string(),
        "XF86Launch6" => "F15".to_string(),
        "XF86Launch7" => "F16".to_string(),
        "XF86Launch9" => "F18".to_string(),
        "XF86AudioRaiseVolume" => "Vol+".to_string(),
        "XF86AudioLowerVolume" => "Vol-".to_string(),
        "XF86AudioMute" => "Mute".to_string(),
        "XF86AudioMicMute" => "MicMute".to_string(),
        "grave" => "`".to_string(),
        "slash" => "/".to_string(),
        "equal" => "=".to_string(),
        "comma" => ",".to_string(),
        "period" => ".".to_string(),
        "Return" => "Enter".to_string(),
        "space" => "Space".to_string(),
        "backslash" => "\\".to_string(),
        "Escape" => "Esc".to_string(),
        "BackSpace" => "BkSp".to_string(),
        _ => k.to_string(),
    }
}

/// The compositor's generated bindings have an action but no description.
/// Only translate known actions. The actual binding and user descriptions stay intact.
pub(crate) fn binding_label(raw: &str, lang: crate::config::UiLanguage) -> String {
    let (action, arg) = raw.split_once(' ').unwrap_or((raw, ""));
    match (action, arg) {
        ("ws", "prev") => humanize_action("viewtoleft", "", lang),
        ("ws", "next") => humanize_action("viewtoright", "", lang),
        ("ws", "prev-used") => humanize_action("viewtoleft_have_client", "", lang),
        ("ws", "next-used") => humanize_action("viewtoright_have_client", "", lang),
        ("move-ws", "prev") => humanize_action("tagtoleft", "", lang),
        ("move-ws", "next") => humanize_action("tagtoright", "", lang),
        ("ws", n) if n.parse::<usize>().is_ok() =>
            format!("{} {n}", lang.pick("작업 공간 전환", "Switch to workspace")),
        ("move-ws", n) if n.parse::<usize>().is_ok() =>
            format!("{} {n}", lang.pick("창 이동 · 작업 공간", "Move window to workspace")),
        ("focus-dir", _) => humanize_action("focusdir", arg, lang),
        ("focus", "prev" | "next") => humanize_action("focusstack", arg, lang),
        ("move-tile", _) => humanize_action("move_client", arg, lang),
        ("close", "") => humanize_action("killclient", "", lang),
        ("toggle-floating", "") => humanize_action("togglefloating", "", lang),
        ("toggle-fullscreen", "") => humanize_action("togglefullscreen", "", lang),
        ("toggle-maximized", "") => humanize_action("togglemaximizescreen", "", lang),
        ("reload", "") => humanize_action("reload_config", "", lang),
        ("quit", "") => lang.pick("세션 종료", "End session").into(),
        ("spawn", "neuzot-mouse-popup cursor") => lang.pick("커서 단어 번역", "Translate word under pointer").into(),
        ("spawn", _) => humanize_spawn(arg, arg, lang),
        _ => raw.to_owned(),
    }
}

fn humanize_action(action: &str, arg: &str, lang: crate::config::UiLanguage) -> String {
    let short_arg = arg
        .rsplit('/')
        .next()
        .unwrap_or(arg)
        .trim();

    match action {
        "killclient" => lang.pick("창 닫기", "Close window").to_string(),
        "togglefloating" => lang.pick("플로팅 전환", "Toggle floating").to_string(),
        "toggleoverview" => lang.pick("오버뷰 토글", "Toggle overview").to_string(),
        "togglemaximizescreen" => lang.pick("최대화 전환", "Toggle maximization").to_string(),
        "togglefullscreen" => lang.pick("전체화면 전환", "Toggle full screen").to_string(),
        "togglefakefullscreen" => lang.pick("가짜 전체화면 전환", "Toggle fake full screen").to_string(),
        "toggleglobal" => lang.pick("글로벌 창 토글", "Toggle global window").to_string(),
        "toggle_scratchpad" => lang.pick("스크래치패드 토글", "Toggle scratchpad").to_string(),
        "toggleoverlay" => lang.pick("오버레이 토글", "Toggle overlay").to_string(),
        "togglejump" => lang.pick("창 점프 전환", "Toggle window jump").to_string(),
        "reload_config" => lang.pick("설정 리로드", "Reload settings").to_string(),
        "quit" => lang.pick("MangoWM 종료", "Quit MangoWM").to_string(),
        "zoom" => lang.pick("마스터 영역 스왑", "Swap primary pane").to_string(),
        "switch_layout" => lang.pick("레이아웃 순환", "Cycle layouts").to_string(),
        "focusstack" => {
            if short_arg == "next" {
                lang.pick("다음 창 포커스", "Focus next window").to_string()
            } else {
                lang.pick("이전 창 포커스", "Focus previous window").to_string()
            }
        }
        "focusdir" => match short_arg {
            "up" => lang.pick("위쪽 창 포커스", "Focus window above").to_string(),
            "down" => lang.pick("아래쪽 창 포커스", "Focus window below").to_string(),
            "left" => lang.pick("왼쪽 창 포커스", "Focus window on left").to_string(),
            "right" => lang.pick("오른쪽 창 포커스", "Focus window on right").to_string(),
            _ => if lang == crate::config::UiLanguage::En { format!("Focus ({short_arg})") } else { format!("포커스 이동 ({short_arg})") },
        },
        "move_client" => match short_arg {
            "up" => lang.pick("창 위로 이동", "Move window up").to_string(),
            "down" => lang.pick("창 아래로 이동", "Move window down").to_string(),
            "left" => lang.pick("창 왼쪽으로 이동", "Move window left").to_string(),
            "right" => lang.pick("창 오른쪽으로 이동", "Move window right").to_string(),
            _ => if lang == crate::config::UiLanguage::En { format!("Move window ({short_arg})") } else { format!("창 이동 ({short_arg})") },
        },
        "view" => if lang == crate::config::UiLanguage::En { format!("Switch to tag {short_arg}") } else { format!("태그 {short_arg} 이동") },
        "tag" => if lang == crate::config::UiLanguage::En { format!("Move window to tag {short_arg}") } else { format!("창을 태그 {short_arg}로 이동") },
        "toggleview" => if lang == crate::config::UiLanguage::En { format!("Toggle tag {short_arg}") } else { format!("태그 {short_arg} 다중 보기") },
        "viewtoleft" => lang.pick("이전 워크스페이스", "Previous workspace").to_string(),
        "viewtoright" => lang.pick("다음 워크스페이스", "Next workspace").to_string(),
        "viewtoleft_have_client" => lang.pick("창 있는 이전 워크스페이스", "Previous occupied workspace").to_string(),
        "viewtoright_have_client" => lang.pick("창 있는 다음 워크스페이스", "Next occupied workspace").to_string(),
        "overcircle" => {
            if short_arg == "prev" {
                lang.pick("이전 창 오버서클 전환", "Cycle to previous window").to_string()
            } else {
                lang.pick("다음 창 오버서클 전환", "Cycle to next window").to_string()
            }
        }
        "tagtoleft" => lang.pick("창을 이전 워크스페이스로", "Move window to previous workspace").to_string(),
        "tagtoright" => lang.pick("창을 다음 워크스페이스로", "Move window to next workspace").to_string(),
        "setkeymode" => {
            if short_arg == "default" {
                lang.pick("기본 모드로 복귀", "Return to default mode").to_string()
            } else {
                if lang == crate::config::UiLanguage::En { format!("Key mode: {short_arg}") } else { format!("키모드 진입: {short_arg}") }
            }
        }
        "spawn" | "spawn_shell" => humanize_spawn(arg, short_arg, lang),
        _ => {
            if short_arg.is_empty() {
                action.to_string()
            } else {
                format!("{action} ({short_arg})")
            }
        }
    }
}

fn humanize_spawn(full_arg: &str, short_arg: &str, lang: crate::config::UiLanguage) -> String {
    if full_arg.contains("locus toggle") {
        return lang.pick("Omni-Locus 커맨드 팔레트 토글", "Toggle Omni-Locus").to_string();
    }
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
        return lang.pick("Apps 탭 열기", "Open Apps tab").to_string();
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
    if full_arg.contains("smart_window_adjust.sh up") {
        return lang.pick("창 높이 조절 (위)", "Adjust height up").to_string();
    }
    if full_arg.contains("smart_window_adjust.sh down") {
        return lang.pick("창 높이 조절 (아래)", "Adjust height down").to_string();
    }
    if full_arg.contains("topbar-toggle") {
        return lang.pick("상단바 토글", "Toggle top bar").to_string();
    }
    if full_arg.contains("nvidia-recover") {
        return lang.pick("NVIDIA 그래픽 복구", "Recover NVIDIA graphics").to_string();
    }
    if full_arg.contains("toggle-floating") {
        return lang.pick("플로팅 전환", "Toggle floating").to_string();
    }
    if full_arg.contains("toggle-layout") {
        return lang.pick("수평 ↔ 수직 레이아웃 전환", "Switch horizontal and vertical layouts").to_string();
    }
    if full_arg.contains("select-layout ") {
        let layout = full_arg.split("select-layout ").nth(1).unwrap_or("").trim();
        return if lang == crate::config::UiLanguage::En { format!("Layout: {layout}") } else { format!("레이아웃: {layout}") };
    }
    if full_arg.contains("wallpaper.sh") {
        return lang.pick("배경화면 선택", "Choose wallpaper").to_string();
    }
    if full_arg.contains("smart_focus.sh left") {
        return lang.pick("왼쪽 창 포커스", "Focus window on left").to_string();
    }
    if full_arg.contains("smart_focus.sh right") {
        return lang.pick("오른쪽 창 포커스", "Focus window on right").to_string();
    }
    if full_arg.contains("spawn_kitty_noncenter") {
        return lang.pick("터미널 열기 (사이드)", "Open side terminal").to_string();
    }
    if full_arg.contains("smart-fullscreen-or-center") {
        return lang.pick("센터 승격 / 전체화면", "Center or maximize").to_string();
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
    if full_arg.contains("keybind-cheatsheet") {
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
    if full_arg.contains("screenshot.sh full") {
        return lang.pick("전체 화면 스크린샷", "Capture screen").to_string();
    }
    if full_arg.contains("screenshot.sh") {
        return lang.pick("영역 선택 스크린샷", "Capture region").to_string();
    }
    if lang == crate::config::UiLanguage::En { format!("Run: {short_arg}") } else { format!("실행: {short_arg}") }
}

type ImSender = smithay_client_toolkit::reexports::calloop::channel::Sender<String>;

fn watch_im(tx: &ImSender) -> zbus::Result<()> {
    let conn = zbus::blocking::connection::Builder::session()?
        .method_timeout(Duration::from_secs(2))
        .build()?;
    let bus = DBusProxy::new(&conn)?;
    let controller = Proxy::new(
        &conn,
        "org.fcitx.Fcitx5",
        "/controller",
        "org.fcitx.Fcitx.Controller1",
    )?;
    // Fcitx's tray item can use a separate connection from its controller.
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.kde.StatusNotifierItem")?
        .path("/StatusNotifierItem")?
        .member("NewIcon")?
        .build();
    let signals = zbus::blocking::MessageIterator::for_match_rule(rule, &conn, Some(32))?;
    let mut last = String::new();
    let mut refresh = || -> zbus::Result<bool> {
        let im: String = controller.call("CurrentInputMethod", &())?;
        if !im.is_empty() && im != last {
            last = im;
            return Ok(tx.send(last.clone()).is_ok());
        }
        Ok(true)
    };
    if !refresh()? {
        return Ok(());
    }
    let mut tray = None;
    for message in signals {
        let message = message?;
        let header = message.header();
        let Some(sender) = header.sender() else { continue };
        if tray.as_ref() != Some(sender) {
            let Ok(pid) = bus.get_connection_unix_process_id(sender.clone().into()) else {
                continue;
            };
            if pid != bus.get_connection_unix_process_id(controller.destination().clone())? {
                continue;
            }
            tray = Some(sender.to_owned());
        }
        if !refresh()? {
            return Ok(());
        }
    }
    Err(zbus::Error::Failure("session bus disconnected".into()))
}

pub fn spawn_im_watcher(tx: ImSender) {
    std::thread::spawn(move || {
        while watch_im(&tx).is_err() {
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}


#[cfg(test)]
mod language_tests {
    use super::*;
    use crate::config::UiLanguage::{En, Ko};

    #[test]
    fn only_generated_descriptions_and_ranges_follow_language() {
        let raw = "bind=SUPER,1,view,1\nbind=SUPER,2,view,2\nbind=SUPER,3,view,3\nbind=SUPER,4,view,4\n# [] 내 작업 공간\nbind=SUPER,5,view,5";
        let ko = parse_bind_conf(raw, Ko);
        let en = parse_bind_conf(raw, En);
        assert_eq!(ko[0].items.len(), 2);
        assert_eq!(en[0].items.len(), 2);
        assert_eq!(ko[0].items[0].combo, en[0].items[0].combo);
        assert_ne!(ko[0].items[0].desc, en[0].items[0].desc);
        assert_eq!(en[0].items[1].desc, "내 작업 공간");
    }
}
