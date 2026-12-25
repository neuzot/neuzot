use neuzot_input::shortcuts::ShortcutIndex;
use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

const CATEGORY_ORDER: &[(&str, &str)] = &[
    ("focus", "1. 포커싱 & 뷰 이동 (우메타 RGUI + 방향키 중심)"),
    (
        "tile_move",
        "2. 타일 이동 · 크기 조절 · 워크스페이스 이동 (좌메타 LGUI + 방향키 중심)",
    ),
    ("window_state", "3. 창 상태 제어"),
    ("layout", "4. 레이아웃 전환"),
    ("apps", "5. 앱 · 셸 실행"),
    ("system", "6. OS / WM 시스템 제어"),
    ("media", "7. 미디어 · 볼륨 · 스크린샷"),
];

#[derive(Debug, Default, Clone)]
struct Binding {
    category: String,
    id: String,
    physical: String,
    wire: String,
    action: String,
    desc: String,
}

#[derive(Debug, Default, Clone)]
struct Workspaces {
    count: usize,
    start_key: usize,
    skip_view_start_key: bool,
    view_mod: String,
    move_mod: String,
}

#[derive(Debug, Default, Clone)]
struct WorkspaceKey {
    key: String,
    tag: usize,
}

#[derive(Debug, Default, Clone)]
struct Spec {
    workspaces: Workspaces,
    bindings: Vec<Binding>,
    workspace_keys: Vec<WorkspaceKey>,
}

enum Section {
    None,
    Workspaces,
    Binding(Binding),
    WorkspaceKey(WorkspaceKey),
}

fn strip_comment(line: &str) -> &str {
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => escaped = true,
            '"' => in_quotes = !in_quotes,
            '#' if !in_quotes => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn parse_value(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if let Some(inner) = s.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('\\') => out.push('\\'),
                    Some('"') => out.push('"'),
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => return Err("Trailing backslash in string".into()),
                }
            } else {
                out.push(c);
            }
        }
        Ok(out)
    } else {
        Ok(s.to_string())
    }
}

fn flush_section(spec: &mut Spec, sec: &mut Section) {
    let prev = std::mem::replace(sec, Section::None);
    match prev {
        Section::Binding(b) => spec.bindings.push(b),
        Section::WorkspaceKey(item) => spec.workspace_keys.push(item),
        _ => {}
    }
}

fn parse_toml(input: &str) -> Result<Spec, String> {
    let mut spec = Spec::default();
    let mut sec = Section::None;

    for (line_no, raw_line) in input.lines().enumerate() {
        let line = strip_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line == "[workspaces]" {
            flush_section(&mut spec, &mut sec);
            sec = Section::Workspaces;
            continue;
        }
        if line == "[[bindings]]" {
            flush_section(&mut spec, &mut sec);
            sec = Section::Binding(Binding::default());
            continue;
        }
        if line == "[[workspace_keys]]" {
            flush_section(&mut spec, &mut sec);
            sec = Section::WorkspaceKey(WorkspaceKey::default());
            continue;
        }
        if line.starts_with('[') {
            return Err(format!("Line {}: unknown section {line}", line_no + 1));
        }

        let Some((k, v)) = line.split_once('=') else {
            return Err(format!("Line {}: expected key = value", line_no + 1));
        };
        let key = k.trim();
        let val = parse_value(v).map_err(|e| format!("Line {}: {e}", line_no + 1))?;

        match &mut sec {
            Section::Workspaces => match key {
                "count" => {
                    spec.workspaces.count = val
                        .parse()
                        .map_err(|_| format!("Line {}: invalid count '{val}'", line_no + 1))?
                }
                "start_key" => {
                    spec.workspaces.start_key = val
                        .parse()
                        .map_err(|_| format!("Line {}: invalid start_key '{val}'", line_no + 1))?
                }
                "skip_view_start_key" => {
                    spec.workspaces.skip_view_start_key = val == "true";
                }
                "view_mod" => spec.workspaces.view_mod = val,
                "move_mod" => spec.workspaces.move_mod = val,
                _ => {}
            },
            Section::Binding(b) => match key {
                "category" => b.category = val,
                "id" => b.id = val,
                "physical" => b.physical = val,
                "wire" => b.wire = val,
                "action" => b.action = val,
                "desc" => b.desc = val,
                _ => {}
            },
            Section::WorkspaceKey(item) => match key {
                "key" => item.key = val,
                "tag" => {
                    item.tag = val
                        .parse()
                        .map_err(|_| format!("Line {}: invalid tag '{val}'", line_no + 1))?
                }
                _ => {}
            },
            Section::None => {
                return Err(format!(
                    "Line {}: key '{key}' outside any section",
                    line_no + 1
                ));
            }
        }
    }
    flush_section(&mut spec, &mut sec);
    Ok(spec)
}

fn parse_wire(wire: &str) -> Result<(Vec<String>, String), String> {
    let Some((raw_mods, raw_key)) = wire.split_once(',') else {
        return Err(format!("Invalid wire spec (expected 'MODS,KEY'): '{wire}'"));
    };
    let key = raw_key.trim();
    if key.is_empty() || key.contains(',') {
        return Err(format!("Invalid wire spec (expected 'MODS,KEY'): '{wire}'"));
    }
    let mods = raw_mods
        .split('+')
        .map(str::trim)
        .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case("NONE"))
        .map(str::to_ascii_lowercase)
        .collect();
    Ok((mods, key.to_string()))
}

#[derive(Debug)]
struct Shortcut {
    mods: Vec<String>,
    key: String,
    action: String,
}

// Validate the exact list that will be emitted, including generated shortcuts.
fn validate(spec: &Spec) -> Result<Vec<Shortcut>, Vec<String>> {
    let mut errors = Vec::new();
    let mut index = ShortcutIndex::default();
    let mut entries = Vec::new();
    let mut add = |wire: &str, id: &str, action: &str| -> Result<(), String> {
        let (mods, key) = parse_wire(wire).map_err(|e| format!("[{id}] {e}"))?;
        index
            .register(&mods, &key, id)
            .map_err(|previous| format!("Wire collision on '{wire}': '{previous}' vs '{id}'"))?;
        entries.push(Shortcut {
            mods,
            key,
            action: action.to_owned(),
        });
        Ok(())
    };
    let mut seen_ids: HashSet<String> = HashSet::new();

    for b in &spec.bindings {
        if b.id.is_empty() {
            errors.push("Binding missing 'id'".into());
        } else if !seen_ids.insert(b.id.clone()) {
            errors.push(format!("Duplicate binding id: {}", b.id));
        }

        if b.action.trim().is_empty() {
            errors.push(format!("[{}] Missing action", b.id));
        }

        if let Err(e) = add(&b.wire, &b.id, &b.action) {
            errors.push(e);
        }
    }

    let ws = &spec.workspaces;
    let mut add_workspace = |key: &str, tag: usize, skip_view: bool| {
        for (action, mods) in [("ws", &ws.view_mod), ("move-ws", &ws.move_mod)] {
            if mods.is_empty() || (action == "ws" && skip_view) {
                continue;
            }
            let command = format!("{action} {tag}");
            if let Err(e) = add(&format!("{mods},{key}"), &command, &command) {
                errors.push(e);
            }
        }
    };
    for i in 0..ws.count {
        add_workspace(
            &(ws.start_key + i).to_string(),
            i + 1,
            i == 0 && ws.skip_view_start_key,
        );
    }
    for wk in &spec.workspace_keys {
        add_workspace(&wk.key, wk.tag, false);
    }

    let mut seen_ws_keys = HashSet::new();
    let mut seen_ws_tags = HashSet::new();
    for wk in &spec.workspace_keys {
        if !seen_ws_keys.insert(wk.key.clone()) {
            errors.push(format!("Duplicate workspace_keys key: '{}'", wk.key));
        }
        if !seen_ws_tags.insert(wk.tag) {
            errors.push(format!("Duplicate workspace_keys tag: {}", wk.tag));
        }
    }

    if errors.is_empty() {
        Ok(entries)
    } else {
        Err(errors)
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn render_comp_keybinds_json(entries: &[Shortcut]) -> String {
    let mut lines = Vec::with_capacity(entries.len() + 4);
    lines.push("{".to_string());
    lines.push("  \"bindings\": [".to_string());
    for (idx, Shortcut { mods, key, action }) in entries.iter().enumerate() {
        let mods_json = mods
            .iter()
            .map(|m| json_escape(m))
            .collect::<Vec<_>>()
            .join(", ");
        let comma = if idx + 1 < entries.len() { "," } else { "" };
        lines.push(format!(
            "    {{ \"mods\": [{mods_json}], \"key\": {}, \"action\": {} }}{comma}",
            json_escape(key),
            json_escape(action)
        ));
    }
    lines.push("  ]".to_string());
    lines.push("}".to_string());
    lines.push(String::new());
    lines.join("\n")
}

fn render_qmk_hooks() -> &'static str {
    r#"// Generated by neuzot-keymap (Rust)
// Drop-in replacement for arrow key handling in QMK process_record_user()
//
// Physical -> Wire mapping:
//   RGUI + Left/Right         -> RGUI + Left/Right         (SUPER,Left/Right: focus left/right)
//   RGUI + Up/Down            -> RGUI + LALT + Up/Down     (SUPER+ALT,Up/Down: workspace prev/next)
//   RGUI + Shift + Up/Down    -> RGUI + Up/Down            (SUPER,Up/Down: focus up/down)
//   LGUI + Arrows             -> LGUI + LCTL + Arrows      (SUPER+CTRL,Arrows: move tile)
//   LGUI + Shift + Arrows     -> LGUI + LCTL + LSFT + Arr  (SUPER+CTRL+SHIFT,Arrows: resize tile)
//   LGUI + Alt + Up/Down      -> LGUI + LSFT + Up/Down     (SUPER+SHIFT,Up/Down: send tile to ws)
//
// Required static flags near top of keymap.c:
//   static bool gui_arrow_alt = false;
//   static bool gui_arrow_ctl = false;
//   static bool gui_arrow_sft = false;

        case KC_UP:
        case KC_DOWN:
            if (record->event.pressed) {
                if (rgui_held) {
                    if (lsft_held || rsft_held) {
                        uint8_t sft = get_mods() & MOD_MASK_SHIFT;
                        del_mods(MOD_MASK_SHIFT);
                        register_code(keycode);
                        add_mods(sft);
                    } else {
                        gui_arrow_alt = true;
                        register_code(KC_LALT);
                        register_code(keycode);
                    }
                    return false;
                }
                if (lgui_held) {
                    if (lalt_held) {
                        gui_arrow_sft = true;
                        unregister_code(KC_LALT);
                        register_code(KC_LSFT);
                        register_code(keycode);
                    } else {
                        gui_arrow_ctl = true;
                        register_code(KC_LCTL);
                        register_code(keycode);
                    }
                    return false;
                }
            } else {
                if (gui_arrow_alt) {
                    gui_arrow_alt = false;
                    unregister_code(keycode);
                    unregister_code(KC_LALT);
                    return false;
                }
                if (gui_arrow_sft) {
                    gui_arrow_sft = false;
                    unregister_code(keycode);
                    unregister_code(KC_LSFT);
                    if (lalt_held) {
                        register_code(KC_LALT);
                    }
                    return false;
                }
                if (gui_arrow_ctl) {
                    gui_arrow_ctl = false;
                    unregister_code(keycode);
                    unregister_code(KC_LCTL);
                    return false;
                }
            }
            return true;

        case KC_LEFT:
        case KC_RIGHT:
            if (record->event.pressed) {
                if (lgui_held) {
                    gui_arrow_ctl = true;
                    register_code(KC_LCTL);
                    register_code(keycode);
                    return false;
                }
            } else if (gui_arrow_ctl) {
                gui_arrow_ctl = false;
                unregister_code(keycode);
                unregister_code(KC_LCTL);
                return false;
            }
            return true;
"#
}

fn render_keymap_section(spec: &Spec) -> String {
    let mut lines: Vec<String> = Vec::new();

    let mut grouped: BTreeMap<&str, Vec<&Binding>> = BTreeMap::new();
    for b in &spec.bindings {
        grouped.entry(b.category.as_str()).or_default().push(b);
    }

    for (cat, title) in CATEGORY_ORDER {
        let Some(items) = grouped.get(cat) else {
            continue;
        };
        lines.push(format!("## {title}"));
        lines.push(String::new());
        lines.push("| 기능 | 단축키 | neuzot-comp 수신 |".into());
        lines.push("| :--- | :--- | :--- |".into());
        for b in items {
            lines.push(format!("| {} | `{}` | `{}` |", b.desc, b.physical, b.wire));
        }
        lines.push(String::new());
    }

    let ws = &spec.workspaces;
    if ws.count > 0 || !spec.workspace_keys.is_empty() {
        lines.push("## 워크스페이스".into());
        lines.push(String::new());
        lines.push("| 기능 | 단축키 |".into());
        lines.push("| :--- | :--- |".into());
        let skip = usize::from(ws.skip_view_start_key);
        if ws.count > skip && !ws.view_mod.is_empty() {
            lines.push(format!(
                "| 워크스페이스 {}~{} 보기 | `{} + {}~{}` |",
                1 + skip,
                ws.count,
                ws.view_mod,
                ws.start_key + skip,
                ws.start_key + ws.count - 1
            ));
        }
        if ws.count > 0 && !ws.move_mod.is_empty() {
            lines.push(format!(
                "| 창을 워크스페이스 1~{}로 이동 | `{} + {}~{}` |",
                ws.count,
                ws.move_mod,
                ws.start_key,
                ws.start_key + ws.count - 1
            ));
        }
        for wk in &spec.workspace_keys {
            if !ws.view_mod.is_empty() {
                lines.push(format!(
                    "| 워크스페이스 {} 보기 | `{} + {}` |",
                    wk.tag, ws.view_mod, wk.key
                ));
            }
            if !ws.move_mod.is_empty() {
                lines.push(format!(
                    "| 창을 워크스페이스 {}로 이동 | `{} + {}` |",
                    wk.tag, ws.move_mod, wk.key
                ));
            }
        }
        lines.push(String::new());
    }

    lines.join("\n")
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let (check_only, comp_only) = match args.as_slice() {
        [] => (false, false),
        [flag] if flag == "--check" => (true, false),
        [flag] if flag == "generate-comp" || flag == "--comp" => (false, true),
        _ => {
            eprintln!("Usage: neuzot-keymap [--check | generate-comp | --comp]");
            eprintln!("Only out/ is generated. Applying to personal settings is unsupported.");
            return ExitCode::FAILURE;
        }
    };
    let root = if Path::new("keymap.toml").is_file() {
        Path::new(".")
    } else {
        Path::new(env!("CARGO_MANIFEST_DIR"))
    };
    let spec_path = root.join("keymap.toml");
    let raw = match fs::read_to_string(&spec_path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Failed to read {}: {e}", spec_path.display());
            return ExitCode::FAILURE;
        }
    };

    let spec = match parse_toml(&raw) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Parse error in {}: {e}", spec_path.display());
            return ExitCode::FAILURE;
        }
    };

    let entries = match validate(&spec) {
        Ok(entries) => entries,
        Err(errors) => {
            for err in errors {
                eprintln!("Validation failed: {err}");
            }
            return ExitCode::FAILURE;
        }
    };
    println!("Validation OK: {} shortcuts (0 collisions).", entries.len());
    if check_only {
        return ExitCode::SUCCESS;
    }

    let out = root.join("out");
    if let Err(e) = generate(&out, &spec, &entries, comp_only) {
        eprintln!("Failed to generate artifacts in {}: {e}", out.display());
        return ExitCode::FAILURE;
    }
    println!("Generated artifacts in {}", out.display());
    ExitCode::SUCCESS
}

fn generate(out: &Path, spec: &Spec, entries: &[Shortcut], comp_only: bool) -> std::io::Result<()> {
    // Do not follow a redirected output directory into the user's settings.
    if out.is_symlink() {
        return Err(std::io::Error::other("out/ is a symbolic link"));
    }
    fs::create_dir_all(out)?;
    let write = |name: &str, data: &str| {
        let path = out.join(name);
        if path.is_symlink() {
            return Err(std::io::Error::other(format!("{name} is a symbolic link")));
        }
        fs::write(path, data)
    };
    write("keybinds.json", &render_comp_keybinds_json(entries))?;
    if !comp_only {
        write("qmk_hooks.inc", render_qmk_hooks())?;
        write("KEYMAP_SECTION.md", &render_keymap_section(spec))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEYMAP: &str = include_str!("../keymap.toml");

    #[test]
    fn detects_duplicate_wire_despite_modifier_order_and_case() {
        let sample = r#"
[[bindings]]
id = "a"
wire = "SUPER+SHIFT,Up"
action = "ws prev"
[[bindings]]
id = "b"
wire = "shift+super,up"
action = "move-ws prev"
"#;
        let errors = validate(&parse_toml(sample).unwrap()).unwrap_err();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("Wire collision"));
    }

    #[test]
    fn rejects_missing_or_blank_actions() {
        for action in ["", "action = \"   \""] {
            let raw = format!("[[bindings]]\nid = \"a\"\nwire = \"SUPER,a\"\n{action}");
            let errors = validate(&parse_toml(&raw).unwrap()).unwrap_err();
            assert_eq!(errors.len(), 1);
            assert!(errors[0].contains("action"));
        }
    }

    #[test]
    fn checks_explicit_workspace_keys_against_generated_shortcuts() {
        let raw = r#"
[workspaces]
view_mod = "SUPER"
count = 1
start_key = 1
[[workspace_keys]]
key = "1"
tag = 2
"#;
        let spec = parse_toml(raw).unwrap();
        assert!(validate(&spec).unwrap_err()[0].contains("Wire collision"));
    }

    #[test]
    fn renders_neuzot_comp_keybinds_json_from_real_keymap() {
        let spec = parse_toml(KEYMAP).unwrap();
        let entries = validate(&spec).unwrap();
        let json = render_comp_keybinds_json(&entries);
        assert!(json.starts_with("{\n  \"bindings\": [\n"));
        assert_eq!(json.matches("\"action\":").count(), 68);

        let check = |mods: &str, key: &str, action: &str| {
            let mods = mods
                .split_whitespace()
                .map(|m| format!("\"{m}\""))
                .collect::<Vec<_>>()
                .join(", ");
            let entry = format!(r#""mods": [{mods}], "key": "{key}", "action": "{action}""#);
            assert!(json.contains(&entry), "missing {entry}");
        };
        check("super", "Up", "focus-dir up");
        check("super", "WheelUp", "ws prev");
        check("super", "WheelDown", "ws next");
        check("super", "Tab", "ws next-used");
        check("super shift", "Down", "move-ws next");
        check("super ctrl", "Left", "move-tile left");
        check("super ctrl shift", "Up", "resize-focused height 50");
        check("super ctrl shift", "Down", "resize-focused height -50");
        check("super", "t", "spawn-terminal");
        check("super shift", "w", "spawn neuzot-wallpaper select");
        check("", "Print", "spawn neuzot-screenshot");
        check("ctrl", "Print", "spawn neuzot-screenshot full");
        check("", "XF86Launch8", "toggle-fullscreen");
        check("super shift", "f", "toggle-fullscreen");
        check("super", "backslash", "toggle-floating");
        check("super ctrl", "n", "layout next");
        check("alt", "F4", "close");
        check("super", "r", "reload");
        check("super shift", "Escape", "quit");
        check("super", "space", "spawn neuzot-drawer ipc locus toggle");
        for n in 1..=9 {
            check("super", &n.to_string(), &format!("ws {n}"));
            check("super shift", &n.to_string(), &format!("move-ws {n}"));
        }
    }
}
