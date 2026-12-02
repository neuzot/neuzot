use std::fs;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::paths;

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

pub fn load_mango_keybinds() -> Vec<KeybindSection> {
    let mango_dir = paths::mango_config_dir();
    let path = mango_dir.join("bind.conf");
    let Ok(raw) = fs::read_to_string(path) else {
        return vec![];
    };

    let mut sections: Vec<KeybindSection> = Vec::new();
    let mut cur_title = String::from("General");
    let mut cur_items: Vec<KeybindItem> = Vec::new();

    for raw_line in raw.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(comment) = line.strip_prefix('#') {
            let title = clean_section_title(comment);
            if !title.is_empty() && !title.starts_with('(') && !title.starts_with("bind=") {
                if !cur_items.is_empty() {
                    sections.push(KeybindSection {
                        title: cur_title,
                        items: std::mem::take(&mut cur_items),
                    });
                }
                cur_title = title;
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
                let desc = with_qmk_hint(&combo, humanize_action(action, arg));
                cur_items.push(KeybindItem { combo, desc });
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
                let desc = with_qmk_hint(&combo, humanize_action(action, arg));
                cur_items.push(KeybindItem { combo, desc });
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
    }

    // keymodes.toml (예: SUPER+n 레이아웃 선택 모드)
    let keymodes_path = mango_dir.join("keymodes.toml");
    if let Ok(km_raw) = fs::read_to_string(keymodes_path) {
        let km_sections = parse_keymodes_toml(&km_raw);
        sections.extend(km_sections);
    }

    // 드로어 기본 내장 단축키 (rice-shell)
    sections.push(KeybindSection {
        title: "드로어 기본 단축키 (rice-shell)".to_string(),
        items: vec![
            KeybindItem {
                combo: "Tab / Shift+Tab".to_string(),
                desc: "탭 전환 (AI · Translate · Apps · Term)".to_string(),
            },
            KeybindItem {
                combo: "Esc".to_string(),
                desc: "포커스 해제 (드로어 열린 상태 유지)".to_string(),
            },
            KeybindItem {
                combo: "Up / Down".to_string(),
                desc: "목록 이동 / Term 화면 스크롤".to_string(),
            },
            KeybindItem {
                combo: "Enter".to_string(),
                desc: "메시지 전송 · 앱 실행 · Kitty 실행".to_string(),
            },
            KeybindItem {
                combo: "Ctrl + C / X / V".to_string(),
                desc: "입력창 복사 · 잘라내기 · 붙여넣기".to_string(),
            },
        ],
    });

    sections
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

fn with_qmk_hint(combo: &str, desc: String) -> String {
    let hint = match combo {
        "F16" => Some("RGui×2"),
        "Alt + Enter" => Some("LGui×2"),
        "F18" => Some("LGui→RGui"),
        "Super + n" => Some("RGui→LGui"),
        "Super + Up" | "Super + Down" => Some("RGui+↑/↓"),
        "S+Sft + /" => Some("Gui+Sft+(,.)"),
        "Alt + F4" => Some("Alt+_NUM(F4)"),
        _ if combo.starts_with("S+C+Sft + ") => Some("RSft→LSft(Ctl)"),
        _ if combo.starts_with("S+C + ") => Some("RSft→LSft(Ctl)"),
        _ if combo.ends_with(" + 0")
            || combo.ends_with(" + 1")
            || combo.ends_with(" + 2")
            || combo.ends_with(" + 3")
            || combo.ends_with(" + 4")
            || combo.ends_with(" + 5")
            || combo.ends_with(" + 6")
            || combo.ends_with(" + 7")
            || combo.ends_with(" + 8")
            || combo.ends_with(" + 9") =>
        {
            Some("_NUM(LSft→RSft)")
        }
        _ => None,
    };
    if let Some(h) = hint {
        format!("[{h}] {desc}")
    } else {
        desc
    }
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
    let parts: Vec<&str> = mods.split('+').map(|p| p.trim()).collect();
    let multi = parts.len() > 1;
    parts
        .into_iter()
        .map(|p| match p.to_ascii_uppercase().as_str() {
            "SUPER" => {
                if multi {
                    "S"
                } else {
                    "Super"
                }
            }
            "CTRL" => {
                if multi {
                    "C"
                } else {
                    "Ctrl"
                }
            }
            "SHIFT" => {
                if multi {
                    "Sft"
                } else {
                    "Shift"
                }
            }
            "ALT" => "Alt",
            _ => p,
        })
        .collect::<Vec<_>>()
        .join("+")
}

fn humanize_key(k: &str) -> String {
    match k {
        "XF86Launch7" => "F16".to_string(),
        "XF86Launch9" => "F18".to_string(),
        "slash" => "/".to_string(),
        "equal" => "=".to_string(),
        "comma" => ",".to_string(),
        "period" => ".".to_string(),
        "Return" => "Enter".to_string(),
        "space" => "Space".to_string(),
        "backslash" => "\\".to_string(),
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
    if full_arg.contains("drawer smart-toggle") {
        return "드로어 열기/포커스 토글".to_string();
    }
    if full_arg.contains("drawer close") {
        return "드로어 닫기".to_string();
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
