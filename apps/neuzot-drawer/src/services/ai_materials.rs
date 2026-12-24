//! Local, request-scoped collection. No capture, clipboard, terminal buffer,
//! chat archive, directory traversal or provider calls.
use crate::{
    config::UiLanguage,
    services::{
        ai_backend::{AiEvent, context::Reference},
        sidebar_status::{
            Repository,
            git::{self, Diff, Scope},
        },
    },
    state::locus_state::GuideHotkey,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    Review(Repository),
    Shortcuts { query: String },
    Component(String),
}

pub fn collect(job: Job, gen_id: u64, lang: UiLanguage) -> AiEvent {
    let mut references = Vec::new();
    let mut local = None;
    let mut notice = String::new();
    match job {
        Job::Shortcuts { query } => {
            // The System tab can show a disconnected keyboard. Re-check now.
            let map = crate::services::qmk_service::load_kbd_keymap();
            let keyboard = map.keyboards.iter().find(|k| k.connected && k.active);
            let mut rows = crate::state::locus_state::load_guide_hotkeys(lang);
            if let Some(k) = keyboard
                && k.id == "corne"
                && let Ok(md) =
                    std::fs::read_to_string(crate::paths::config_home().join("neuzot/KEYMAP.md"))
            {
                physical_keys(&mut rows, &md, &map.layers);
            }
            let drawer = crate::cheatsheet::drawer_shortcuts(lang);
            rows.extend(drawer.items.into_iter().map(|b| GuideHotkey {
                keys: b.combo,
                desc: b.desc,
                category: drawer.title.clone(),
            }));
            if let Some(kbd) = keyboard {
                rows.extend(
                    map.guides
                        .iter()
                        .filter(|g| !g.trigger.contains("플래시"))
                        .map(|guide| GuideHotkey {
                            keys: guide.trigger.clone(),
                            desc: guide.desc.clone(),
                            category: kbd.name.clone(),
                        }),
                );
            }
            let (advice, answer) = shortcuts(&query, &rows, lang);
            if advice {
                references.push(Reference::new("Neuzot", answer));
                if let Some(kbd) = keyboard
                    && !sensitive(&kbd.name)
                {
                    references.push(Reference::new(
                        lang.pick("연결된 키보드", "Connected keyboard"),
                        kbd.name.clone(),
                    ));
                }
            } else {
                local = Some(answer);
            }
        }
        Job::Review(selected) => {
            let repo = git::repository(&selected.root, selected.git_dir, selected.name);
            let mut skipped = 0;
            let mut bytes: usize = 0;
            for (index, file) in repo.files.iter().enumerate() {
                let path = file.path.to_string_lossy();
                if index >= 80
                    || bytes >= 1024 * 1024
                    || file.xy == *b"??"
                    || sensitive_path(&path)
                    || file
                        .old_path
                        .as_ref()
                        .is_some_and(|p| sensitive_path(&p.to_string_lossy()))
                {
                    skipped += 1;
                    continue;
                }
                let mut body = String::new();
                let mut missing = false;
                for (status, scope) in file.xy.into_iter().zip([Scope::Staged, Scope::Worktree]) {
                    if matches!(status, b'.' | b' ') {
                        continue;
                    }
                    match git::preview(&repo, scope, &file.path, file.old_path.as_deref()) {
                        Diff::Text(diff) if !sensitive(&diff) => {
                            body.push_str(&format!("{scope:?}\n{diff}\n"))
                        }
                        _ => missing = true,
                    }
                }
                if missing || body.is_empty() {
                    skipped += 1;
                }
                if !body.is_empty() {
                    bytes += body.len();
                    references.push(Reference::new(path, body));
                }
            }
            if skipped > 0 {
                notice = format!(
                    "{} {skipped}",
                    lang.pick("제외·일부 누락 파일", "Files skipped or incomplete")
                );
            }
            if references.is_empty() {
                notice = lang
                    .pick(
                        "검토 가능한 변경이 없습니다. 변경 파일을 직접 첨부하세요.",
                        "No reviewable diff. Attach changed files.",
                    )
                    .into();
            }
        }
        Job::Component(component) if sensitive(&component) => {
            notice = lang.pick("인증 정보일 수 있어 선택한 항목을 제외했습니다. 민감한 내용을 제거하고 다시 선택하세요.",
                "The selected item may contain credentials. Remove sensitive content and choose again.").into();
        }
        Job::Component(component) => {
            if let Some(symbol) = component
                .rsplit_once('[')
                .and_then(|(_, s)| s.strip_suffix(']'))
                && let Some(code) = component_code(symbol)
            {
                references.push(code);
            } else {
                notice = lang
                    .pick(
                        "연결한 소스가 없습니다. 필요하면 코드를 첨부하세요.",
                        "No source match. Attach code if needed.",
                    )
                    .into();
            }
            references.insert(
                0,
                Reference::new(
                    lang.pick("선택한 구성 요소", "Selected component"),
                    component,
                ),
            );
        }
    }
    AiEvent::Materials {
        gen_id,
        references,
        notice,
        local,
    }
}

// Only fixed drawer sources and the inspector's static symbol are eligible.
// This check never follows a path derived from the selected text.
fn component_code(symbol: &str) -> Option<Reference> {
    if symbol.len() < 4
        || !symbol
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_')
    {
        return None;
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/ui")
        .canonicalize()
        .ok()?;
    let needle = format!("ClickAction::{symbol}");
    for file in [
        "ai_tab.rs",
        "translate_tab.rs",
        "apps_tab.rs",
        "files_tab.rs",
        "memo_tab.rs",
        "layout.rs",
        "dashboard.rs",
        "system_tab.rs",
        "term.rs",
        "control_center.rs",
        "workspace.rs",
    ] {
        let Ok(path) = root.join(file).canonicalize() else {
            continue;
        };
        if !path.starts_with(&root)
            || !std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() < 1024 * 1024)
        {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(path) else {
            continue;
        };
        let Some(i) = content.lines().position(|l| l.contains(&needle)) else {
            continue;
        };
        let start = i.saturating_sub(10);
        let excerpt = content
            .lines()
            .skip(start)
            .take(21)
            .collect::<Vec<_>>()
            .join("\n");
        if !sensitive(&excerpt) {
            return Some(Reference::new(
                format!(
                    "ui/{file} · {}–{}",
                    start + 1,
                    start + excerpt.lines().count()
                ),
                excerpt,
            ));
        }
    }
    None
}

fn sensitive_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.split('/').any(|part| {
        [
            "id_rsa",
            "id_ed25519",
            ".env",
            "credentials",
            "secrets.",
            ".netrc",
            ".npmrc",
            "keyring",
            "auth.json",
            "token.json",
        ]
        .iter()
        .any(|p| part.starts_with(p))
            || [".pem", ".p12", ".pfx", ".key"]
                .iter()
                .any(|p| part.ends_with(p))
    }) || sensitive(&lower)
}

// Reject common credential formats without exporting the original command
// or attempting to replace the marked material with a lossy excerpt.
pub(crate) fn sensitive(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if [
        "private key",
        "authorization:",
        "bearer ",
        "sk-proj-",
        "sk-ant-",
        "ghp_",
        "github_pat_",
        "-----begin ",
        "akia",
        "xoxb-",
        "aiza",
        "https://oauth",
    ]
    .iter()
    .any(|s| lower.contains(s))
    {
        return true;
    }
    lower.lines().any(|line| {
        let compact = line.replace([' ', '\t', '\'', '"', '-', '_'], "");
        [
            "password",
            "passwd",
            "apikey",
            "token",
            "clientsecret",
            "accesskey",
            "authkey",
            "privatekey",
        ]
        .iter()
        .any(|key| {
            compact
                .match_indices(key)
                .any(|(i, _)| compact[i + key.len()..].starts_with(['=', ':']))
        }) || line.split_once("://").is_some_and(|(_, host)| {
            host.split('/')
                .next()
                .is_some_and(|part| part.contains('@'))
        })
    })
}

// A generated guide alone may be stale. Show physical Corne keys only when
// its wire combo, action and physical layer agree with the active settings.
fn physical_keys(
    rows: &mut [GuideHotkey],
    md: &str,
    layers: &[crate::services::qmk_service::KbdLayer],
) {
    for line in md.lines() {
        let cells: Vec<_> = line
            .split('|')
            .map(|s| s.trim().trim_matches('`'))
            .collect();
        let ["", desc, physical, wire, ""] = cells.as_slice() else {
            continue;
        };
        let Some((mods, key)) = wire.split_once(',') else {
            continue;
        };
        if !physical.starts_with("RGUI + ") && !physical.starts_with("LGUI + ") {
            continue;
        }
        if !physical
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '+' | '-'))
        {
            continue;
        }
        let physical_parts: Vec<_> = physical.split('+').map(str::trim).collect();
        if !layers.iter().any(|l| {
            physical_parts.iter().all(|part| {
                let qmk = match *part {
                    "Left" => "←",
                    "Right" => "→",
                    "Up" => "↑",
                    "Down" => "↓",
                    "Shift" => "Sft",
                    other => other,
                };
                l.keys.iter().any(|k| k.eq_ignore_ascii_case(qmk))
            })
        }) {
            continue;
        }
        let received = format!("{mods}+{key}");
        for r in rows.iter_mut() {
            let description = normalized(desc);
            let words = normalized(&r.desc);
            if normalized(&r.keys) == normalized(&received)
                && !words.is_empty()
                && words
                    .split_whitespace()
                    .all(|w| description.split_whitespace().any(|a| a == w))
            {
                r.keys = format!("{physical} (Neuzot · {})", r.keys);
            }
        }
    }
}

fn normalized(s: &str) -> String {
    s.to_lowercase()
        .replace("왼쪽", "left")
        .replace("오른쪽", "right")
        .replace("포커스", "focus")
        .replace("드로어", "drawer")
        .replace("타일", "tile")
        .replace("왼편", "left")
        .replace("오른편", "right")
        .replace("포커싱", "focus")
        .replace("무슨 키", "")
        .replace("키 조합", "")
        .replace("뭐지", "")
        .replace("어떻게", "")
        .replace("으로", "")
        .replace("로 ", " ")
        .replace("이동", "")
        .replace("단축키", "")
        .replace("알려줘", "")
        .replace("뭐야", "")
        .replace("shortcut", "")
        .replace("smart-focus", "focus")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn shortcuts(query: &str, rows: &[GuideHotkey], lang: UiLanguage) -> (bool, String) {
    let query = query.to_lowercase();
    let advice = [
        "조언",
        "추천",
        "개선",
        "사용법",
        "팁",
        "advice",
        "tips",
        "improve",
        "recommend",
        "how to use",
    ]
    .iter()
    .any(|k| query.contains(k));
    let search = normalized(&query);
    let mut result = vec![];
    let chord = query.contains('+') || query.contains(',');
    for row in rows {
        if sensitive(&row.desc)
            || sensitive(&row.keys)
            || row.keys.contains(['\r', '\n'])
            || row.desc.starts_with("실행: ")
            || row.desc.starts_with("Run: ")
            || row.desc.contains(['\r', '\n'])
            || row.desc.contains(['\n', '/'])
                && (row.desc.starts_with('/') || row.desc.contains(" /home/"))
            || row.desc.contains(" --")
            || row.desc.starts_with("spawn ")
            || row.desc.contains("플래시")
            || row.desc.len() > 160
            || row.keys.is_empty()
            || row.keys.len() > 80
        {
            continue;
        }
        let haystack = normalized(&format!("{} {} {}", row.category, row.desc, row.keys));
        let exact_chord = row
            .keys
            .trim_end_matches(')')
            .split(" (Neuzot · ")
            .any(|part| normalized(part) == search);
        if advice
            || (chord && exact_chord)
            || (!chord
                && search.split_whitespace().all(|term| {
                    haystack
                        .split_whitespace()
                        .any(|t| t == term || t.starts_with(term))
                }))
        {
            let line = format!("{} — {}", row.keys, row.desc);
            if !result.contains(&line) {
                result.push(line);
            }
        }
    }
    if result.is_empty() {
        (false,lang.pick("현재 설정에서 일치하는 키를 확인할 수 없습니다. 동작 이름이나 키 조합을 입력하세요.",
            "No verified match. Enter an action name or key combination.").into())
    } else {
        (advice, result.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn physical_shortcut_requires_agreement_and_exact_chords_do_not_match_supersets() {
        use crate::services::qmk_service::KbdLayer;
        let raw = r#"{"bindings":[{"mods":["SUPER"],"key":"Left","action":"spawn neuzot-drawer ipc smart-focus left"},{"mods":["SUPER","CTRL"],"key":"Left","action":"move-tile left"},{"mods":["ALT"],"key":"F2","action":"spawn custom-launch private-argument"}]}"#;
        let mut rows = crate::state::locus_state::parse_keybinds_json_hotkeys(raw, UiLanguage::Ko);
        let layer = KbdLayer {
            index: 0,
            name: "Base".into(),
            keys: vec!["RGui".into(), "←".into()],
            rows: vec![],
        };
        let guide = "| 왼쪽 타일/드로어로 포커스 이동 | RGUI + Left | SUPER,Left |";
        physical_keys(&mut rows, guide, &[]);
        assert_eq!(rows[0].keys, "Super + Left");
        physical_keys(
            &mut rows,
            &guide.replace("SUPER", "ALT"),
            std::slice::from_ref(&layer),
        );
        assert_eq!(rows[0].keys, "Super + Left");
        physical_keys(&mut rows, guide, &[layer]);
        for q in [
            "왼쪽 타일/드로어로 포커스 이동",
            "RGUI + Left",
            "Super + Left",
        ] {
            let (advice, answer) = shortcuts(q, &rows, UiLanguage::Ko);
            assert!(!advice);
            assert!(
                answer.contains("RGUI + Left") && answer.contains("Super + Left"),
                "{answer}"
            );
            assert!(!answer.contains("Ctrl"));
            assert_eq!(answer.lines().count(), 1);
        }
        let (advice, output) = shortcuts("단축키 개선", &rows, UiLanguage::Ko);
        assert!(advice && !output.contains("private-argument"));
    }

    #[test]
    fn do_not_collect_sensitive_paths_or_likely_credentials() {
        for name in [
            ".env.local",
            "private/auth.json",
            ".ssh/id_ed25519",
            "test.pem",
        ] {
            assert!(sensitive_path(name));
        }
        for data in [
            "+ API_KEY = 'sample'",
            r#"+ {"token": "abc"}"#,
            "authorization: value",
            "https://a:b@example.invalid/path",
        ] {
            assert!(sensitive(data));
        }
        assert!(!sensitive("cmd.env(\"LANG\", \"C\");"));
    }

    #[test]
    fn shortcut_fixture_distinguishes_focus_from_moving_the_window() {
        let rows = crate::state::locus_state::parse_keybinds_json_hotkeys(
            r#"{"bindings":[{"mods":["ALT"],"key":"Left","action":"focus-dir left"},{"mods":["SUPER"],"key":"Left","action":"move-tile left"}]}"#,
            UiLanguage::Ko,
        );
        let (advice, answer) = shortcuts("왼쪽 창 포커스", &rows, UiLanguage::Ko);
        assert!(!advice);
        assert_eq!(answer.lines().count(), 1);
        assert!(answer.contains("Alt + Left") && answer.contains("왼쪽 창 포커스"));
        assert!(!answer.contains("Super"));
    }

    #[test]
    fn local_keys_come_from_the_active_bindings_instead_of_a_default() {
        let rows = crate::state::locus_state::parse_keybinds_json_hotkeys(
            r#"{"bindings":[{"mods":["ALT"],"key":"Left","action":"spawn neuzot-drawer ipc smart-focus left"},{"mods":["SUPER"],"key":"Right","action":"spawn neuzot-drawer ipc smart-focus right"}]}"#,
            UiLanguage::Ko,
        );
        let (send, text) = shortcuts("왼쪽 포커스 단축키", &rows, UiLanguage::Ko);
        assert!(
            !send
                && text.contains("Alt + Left")
                && !text.contains("Right")
                && !text.contains("Super")
        );
        assert!(!shortcuts("unknown", &rows, UiLanguage::Ko).0);
        assert!(shortcuts("개선 팁", &rows, UiLanguage::Ko).0);
    }
}
