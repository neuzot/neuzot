use std::fs;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::paths;

#[derive(Debug, Clone)]
pub struct KeybindItem {
    pub combo: String,
    pub desc: String,
    pub qmk_hint: Option<String>,
}

#[derive(Debug, Clone)]
pub struct KeybindSection {
    pub title: String,
    pub items: Vec<KeybindItem>,
}

pub fn load_mango_keybinds() -> Vec<KeybindSection> {
    let home = std::env::var("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from("/home/han"));
    let keybinds_json = home.join(".config/neuzot/keybinds.json");

    let mut sections: Vec<KeybindSection> = if let Ok(raw) = fs::read_to_string(&keybinds_json) {
        let hotkeys = crate::state::locus_state::parse_keybinds_json_hotkeys(&raw);
        let mut grouped: Vec<KeybindSection> = Vec::new();
        for hk in hotkeys {
            if let Some(sec) = grouped.iter_mut().find(|s| s.title == hk.category) {
                sec.items.push(KeybindItem {
                    combo: hk.keys,
                    desc: hk.desc,
                    qmk_hint: None,
                });
            } else {
                grouped.push(KeybindSection {
                    title: hk.category,
                    items: vec![KeybindItem {
                        combo: hk.keys,
                        desc: hk.desc,
                        qmk_hint: None,
                    }],
                });
            }
        }
        grouped
    } else {
        let mango_dir = paths::mango_config_dir();
        let path = mango_dir.join("bind.conf");
        let Ok(raw) = fs::read_to_string(path) else {
            return vec![];
        };

        let mut secs = parse_bind_conf(&raw);

        // keymodes.toml (예: SUPER+n 레이아웃 선택 모드)
        let keymodes_path = mango_dir.join("keymodes.toml");
        if let Ok(km_raw) = fs::read_to_string(keymodes_path) {
            let km_sections = parse_keymodes_toml(&km_raw);
            secs.extend(km_sections);
        }
        secs
    };

    // 드로어 기본 내장 단축키 (neuzot-drawer)
    sections.push(KeybindSection {
        title: "드로어 기본 단축키".to_string(),
        items: vec![
            KeybindItem {
                combo: "Ctrl + F13 / Ctrl + Shift + F13".to_string(),
                desc: "탭 순환 (AI · Translate · Apps · Term · System)".to_string(),
                qmk_hint: None,
            },
            KeybindItem {
                combo: "Esc".to_string(),
                desc: "포커스 해제 (드로어 열린 상태 유지)".to_string(),
                qmk_hint: None,
            },
            KeybindItem {
                combo: "Up / Down".to_string(),
                desc: "목록 이동 / Term 화면 스크롤".to_string(),
                qmk_hint: None,
            },
            KeybindItem {
                combo: "Enter".to_string(),
                desc: "메시지 전송 · 앱 실행 · Kitty 실행".to_string(),
                qmk_hint: None,
            },
            KeybindItem {
                combo: "Ctrl + C / X / V".to_string(),
                desc: "입력창 복사 · 잘라내기 · 붙여넣기".to_string(),
                qmk_hint: None,
            },
        ],
    });

    sections
}

fn parse_bind_conf(raw: &str) -> Vec<KeybindSection> {
    let mut sections: Vec<KeybindSection> = Vec::new();
    let mut cur_title = String::from("General");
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
                let desc = comment_desc
                    .filter(|d| !d.is_empty())
                    .unwrap_or_else(|| humanize_action(action, arg));
                let qmk_hint = comment_hint.or_else(|| fallback_qmk_hint(&combo));
                cur_items.push(KeybindItem {
                    combo,
                    desc,
                    qmk_hint,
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
                let desc = comment_desc
                    .filter(|d| !d.is_empty())
                    .unwrap_or_else(|| humanize_action(action, arg));
                let qmk_hint = comment_hint.or_else(|| fallback_qmk_hint(&combo));
                cur_items.push(KeybindItem {
                    combo,
                    desc,
                    qmk_hint,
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
        compact_tag_ranges(&mut sec.items);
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

fn parse_keymodes_toml(raw: &str) -> Vec<KeybindSection> {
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
                "레이아웃 선택 모드 (SUPER + n 후)".to_string()
            } else {
                format!("키모드: {hdr}")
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
                desc: humanize_action(action, arg),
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

fn compact_tag_ranges(items: &mut Vec<KeybindItem>) {
    let mut out: Vec<KeybindItem> = Vec::with_capacity(items.len());
    let mut i = 0usize;
    while i < items.len() {
        let Some(kind) = tag_item_kind(&items[i].desc) else {
            out.push(items[i].clone());
            i += 1;
            continue;
        };
        let mut j = i + 1;
        while j < items.len() && tag_item_kind(&items[j].desc) == Some(kind) {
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
                TagKind::View => format!("워크스페이스(태그) 1–{run_len} 이동"),
                TagKind::Move => format!("창을 워크스페이스(태그) 1–{run_len}로 이동"),
                TagKind::MultiView => format!("워크스페이스(태그) 1–{run_len} 다중 보기"),
            };
            out.push(KeybindItem {
                combo,
                desc,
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

fn tag_item_kind(desc: &str) -> Option<TagKind> {
    if desc.starts_with("태그 ") && desc.ends_with(" 이동") {
        Some(TagKind::View)
    } else if desc.starts_with("창을 태그 ") && desc.ends_with("로 이동") {
        Some(TagKind::Move)
    } else if desc.starts_with("태그 ") && desc.ends_with(" 다중 보기") {
        Some(TagKind::MultiView)
    } else {
        None
    }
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

fn humanize_action(action: &str, arg: &str) -> String {
    let short_arg = arg
        .rsplit('/')
        .next()
        .unwrap_or(arg)
        .trim();

    match action {
        "killclient" => "창 닫기".to_string(),
        "togglefloating" => "플로팅 전환".to_string(),
        "toggleoverview" => "오버뷰 토글".to_string(),
        "togglemaximizescreen" => "최대화 전환".to_string(),
        "togglefullscreen" => "전체화면 전환".to_string(),
        "togglefakefullscreen" => "가짜 전체화면 전환".to_string(),
        "toggleglobal" => "글로벌 창 토글".to_string(),
        "toggle_scratchpad" => "스크래치패드 토글".to_string(),
        "toggleoverlay" => "오버레이 토글".to_string(),
        "togglejump" => "창 점프 전환".to_string(),
        "reload_config" => "설정 리로드".to_string(),
        "quit" => "MangoWM 종료".to_string(),
        "zoom" => "마스터 영역 스왑".to_string(),
        "switch_layout" => "레이아웃 순환".to_string(),
        "focusstack" => {
            if short_arg == "next" {
                "다음 창 포커스".to_string()
            } else {
                "이전 창 포커스".to_string()
            }
        }
        "focusdir" => match short_arg {
            "up" => "위쪽 창 포커스".to_string(),
            "down" => "아래쪽 창 포커스".to_string(),
            "left" => "왼쪽 창 포커스".to_string(),
            "right" => "오른쪽 창 포커스".to_string(),
            _ => format!("포커스 이동 ({short_arg})"),
        },
        "move_client" => match short_arg {
            "up" => "창 위로 이동".to_string(),
            "down" => "창 아래로 이동".to_string(),
            "left" => "창 왼쪽으로 이동".to_string(),
            "right" => "창 오른쪽으로 이동".to_string(),
            _ => format!("창 이동 ({short_arg})"),
        },
        "view" => format!("태그 {short_arg} 이동"),
        "tag" => format!("창을 태그 {short_arg}로 이동"),
        "toggleview" => format!("태그 {short_arg} 다중 보기"),
        "viewtoleft" => "이전 워크스페이스".to_string(),
        "viewtoright" => "다음 워크스페이스".to_string(),
        "viewtoleft_have_client" => "창 있는 이전 워크스페이스".to_string(),
        "viewtoright_have_client" => "창 있는 다음 워크스페이스".to_string(),
        "overcircle" => {
            if short_arg == "prev" {
                "이전 창 오버서클 전환".to_string()
            } else {
                "다음 창 오버서클 전환".to_string()
            }
        }
        "tagtoleft" => "창을 이전 워크스페이스로".to_string(),
        "tagtoright" => "창을 다음 워크스페이스로".to_string(),
        "setkeymode" => {
            if short_arg == "default" {
                "기본 모드로 복귀".to_string()
            } else {
                format!("키모드 진입: {short_arg}")
            }
        }
        "spawn" | "spawn_shell" => humanize_spawn(arg, short_arg),
        _ => {
            if short_arg.is_empty() {
                action.to_string()
            } else {
                format!("{action} ({short_arg})")
            }
        }
    }
}

fn humanize_spawn(full_arg: &str, short_arg: &str) -> String {
    if full_arg.contains("locus toggle") {
        return "Omni-Locus 커맨드 팔레트 토글".to_string();
    }
    if full_arg.contains("drawer smart-toggle") {
        return "드로어 열기/포커스 토글".to_string();
    }
    if full_arg.contains("drawer next-tab") {
        return "드로어 다음 탭".to_string();
    }
    if full_arg.contains("drawer prev-tab") {
        return "드로어 이전 탭".to_string();
    }
    if full_arg.contains("drawer toggle-side") {
        return "드로어 좌/우 위치 전환".to_string();
    }
    if full_arg.contains("drawer close") {
        return "드로어 닫기".to_string();
    }
    if full_arg.contains("translate popup") {
        return "선택 텍스트 미니 번역 팝업".to_string();
    }
    if full_arg.contains("smart-focus left") {
        return "왼쪽 타일/드로어 포커스".to_string();
    }
    if full_arg.contains("smart-focus right") {
        return "오른쪽 타일/드로어 포커스".to_string();
    }
    if full_arg.contains("volume up") {
        return "볼륨 증가".to_string();
    }
    if full_arg.contains("volume down") {
        return "볼륨 감소".to_string();
    }
    if full_arg.contains("volume mic-mute") {
        return "마이크 음소거 토글".to_string();
    }
    if full_arg.contains("volume mute") {
        return "출력 음소거 토글".to_string();
    }
    if full_arg.contains("org.chromium.Chromium") {
        return "Chromium 웹 브라우저 실행".to_string();
    }
    if full_arg.contains("gio open") {
        return "기본 파일 매니저 실행".to_string();
    }
    if full_arg.contains("tab apps") {
        return "Apps 탭 열기".to_string();
    }
    if full_arg.contains("tab ai") {
        return "AI 탭 열기".to_string();
    }
    if full_arg.contains("smart-close") {
        return "창 / 드로어 스마트 닫기".to_string();
    }
    if full_arg.contains("smart-width-adjust -") {
        return "창 / 드로어 너비 축소".to_string();
    }
    if full_arg.contains("smart-width-adjust") {
        return "창 / 드로어 너비 확장".to_string();
    }
    if full_arg.contains("smart-width-cycle") {
        return "드로어 너비 순환".to_string();
    }
    if full_arg.contains("smart_window_adjust.sh up") {
        return "창 높이 조절 (위)".to_string();
    }
    if full_arg.contains("smart_window_adjust.sh down") {
        return "창 높이 조절 (아래)".to_string();
    }
    if full_arg.contains("topbar-toggle") {
        return "상단바 토글".to_string();
    }
    if full_arg.contains("nvidia-recover") {
        return "NVIDIA 그래픽 복구".to_string();
    }
    if full_arg.contains("toggle-floating") {
        return "플로팅 전환".to_string();
    }
    if full_arg.contains("toggle-layout") {
        return "수평 ↔ 수직 레이아웃 전환".to_string();
    }
    if full_arg.contains("select-layout ") {
        let layout = full_arg.split("select-layout ").nth(1).unwrap_or("").trim();
        return format!("레이아웃: {layout}");
    }
    if full_arg.contains("wallpaper.sh") {
        return "배경화면 선택".to_string();
    }
    if full_arg.contains("smart_focus.sh left") {
        return "왼쪽 창 포커스".to_string();
    }
    if full_arg.contains("smart_focus.sh right") {
        return "오른쪽 창 포커스".to_string();
    }
    if full_arg.contains("spawn_kitty_noncenter") {
        return "터미널 열기 (사이드)".to_string();
    }
    if full_arg.contains("smart-fullscreen-or-center") {
        return "센터 승격 / 전체화면".to_string();
    }
    if full_arg.contains("voice-stt") {
        return "음성 받아쓰기 토글".to_string();
    }
    if full_arg.trim() == "firefox" {
        return "Firefox 실행".to_string();
    }
    if full_arg.contains("screen-zoom") {
        return "화면 돋보기 / 줌".to_string();
    }
    if full_arg.contains("keybind-cheatsheet") {
        return "단축키 치트시트 열기".to_string();
    }
    if full_arg.contains("wpctl set-volume") && full_arg.contains('+') {
        return "볼륨 +5%".to_string();
    }
    if full_arg.contains("wpctl set-volume") && full_arg.contains('-') {
        return "볼륨 -5%".to_string();
    }
    if full_arg.contains("DEFAULT_AUDIO_SINK@ toggle") {
        return "음소거 토글".to_string();
    }
    if full_arg.contains("DEFAULT_AUDIO_SOURCE@ toggle") {
        return "마이크 음소거 토글".to_string();
    }
    if full_arg.contains("screenshot.sh full") {
        return "전체 화면 스크린샷".to_string();
    }
    if full_arg.contains("screenshot.sh") {
        return "영역 선택 스크린샷".to_string();
    }
    format!("실행: {short_arg}")
}


pub fn current_fcitx_im() -> String {
    let Ok(out) = Command::new("fcitx5-remote").arg("-n").output() else {
        return String::new();
    };
    if out.status.success() {
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    } else {
        String::new()
    }
}

pub fn spawn_im_watcher(tx: smithay_client_toolkit::reexports::calloop::channel::Sender<String>) {
    std::thread::spawn(move || {
        let mut last_im = current_fcitx_im();
        if !last_im.is_empty() {
            let _ = tx.send(last_im.clone());
        }

        loop {
            let Ok(mut child) = Command::new("stdbuf")
                .args([
                    "-oL",
                    "dbus-monitor",
                    "--session",
                    "type='signal',interface='org.kde.StatusNotifierItem',member='NewIcon'",
                ])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            else {
                std::thread::sleep(Duration::from_secs(2));
                continue;
            };

            if let Some(stdout) = child.stdout.take() {
                let reader = BufReader::new(stdout);
                for line in reader.lines().map_while(Result::ok) {
                    if line.starts_with("signal ") {
                        let cur = current_fcitx_im();
                        if !cur.is_empty() && cur != last_im {
                            last_im = cur.clone();
                            let _ = tx.send(cur);
                        }
                    }
                }
            }
            let _ = child.wait();
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}
