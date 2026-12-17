use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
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

fn normalize_wire(wire: &str) -> Result<String, String> {
    let (mut mods, key) = parse_wire(wire)?;
    mods.sort();
    mods.dedup();
    Ok(format!("{},{}", mods.join("+"), key.to_ascii_lowercase()))
}

fn validate(spec: &Spec) -> Vec<String> {
    let mut errors = Vec::new();
    let mut seen_wires: HashMap<String, String> = HashMap::new();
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

        match normalize_wire(&b.wire) {
            Ok(norm) => {
                if let Some(prev) = seen_wires.insert(norm, b.id.clone()) {
                    errors.push(format!(
                        "Wire collision on '{}': '{}' vs '{}'",
                        b.wire, prev, b.id
                    ));
                }
            }
            Err(e) => errors.push(format!("[{}] {e}", b.id)),
        }
    }

    let ws = &spec.workspaces;
    for i in 0..ws.count {
        let key = ws.start_key + i;
        for (label, m) in [("ws_view", &ws.view_mod), ("ws_move", &ws.move_mod)] {
            if m.is_empty() || (label == "ws_view" && i == 0 && ws.skip_view_start_key) {
                continue;
            }
            let wire = format!("{m},{key}");
            if let Ok(norm) = normalize_wire(&wire) {
                let tag_id = format!("{label}_{}", i + 1);
                if let Some(prev) = seen_wires.insert(norm, tag_id.clone()) {
                    errors.push(format!(
                        "Workspace collision on '{wire}': '{prev}' vs '{tag_id}'"
                    ));
                }
            }
        }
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

    errors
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

fn render_comp_keybinds_json(spec: &Spec) -> String {
    let mut entries: Vec<(Vec<String>, String, String)> = Vec::new();

    for b in &spec.bindings {
        let (mods, key) = parse_wire(&b.wire).expect("validated key binding");
        entries.push((mods, key, b.action.clone()));
    }

    let ws = &spec.workspaces;
    if ws.count > 0 {
        for i in 0..ws.count {
            let tag = i + 1;
            let key_num = ws.start_key + i;
            if !(i == 0 && ws.skip_view_start_key)
                && !ws.view_mod.is_empty()
                && let Ok((mods, key)) = parse_wire(&format!("{},{key_num}", ws.view_mod))
            {
                entries.push((mods, key, format!("ws {tag}")));
            }
            if !ws.move_mod.is_empty()
                && let Ok((mods, key)) = parse_wire(&format!("{},{key_num}", ws.move_mod))
            {
                entries.push((mods, key, format!("move-ws {tag}")));
            }
        }
    }

    for wk in &spec.workspace_keys {
        if !ws.view_mod.is_empty()
            && let Ok((mods, key)) = parse_wire(&format!("{},{}", ws.view_mod, wk.key))
        {
            entries.push((mods, key, format!("ws {}", wk.tag)));
        }
        if !ws.move_mod.is_empty()
            && let Ok((mods, key)) = parse_wire(&format!("{},{}", ws.move_mod, wk.key))
        {
            entries.push((mods, key, format!("move-ws {}", wk.tag)));
        }
    }

    let mut lines = Vec::with_capacity(entries.len() + 4);
    lines.push("{".to_string());
    lines.push("  \"bindings\": [".to_string());
    for (idx, (mods, key, action)) in entries.iter().enumerate() {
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

const MARKER_BEGIN: &str = "<!-- BEGIN:neuzot-keymap -->";
const MARKER_END: &str = "<!-- END:neuzot-keymap -->";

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

fn splice_marker_section(doc: &str, generated: &str) -> Result<String, String> {
    let Some(begin_idx) = doc.find(MARKER_BEGIN) else {
        return Err(format!("Missing marker '{MARKER_BEGIN}'"));
    };
    let after_begin = begin_idx + MARKER_BEGIN.len();
    let Some(rel_end) = doc[after_begin..].find(MARKER_END) else {
        return Err(format!("Missing marker '{MARKER_END}'"));
    };
    let end_idx = after_begin + rel_end;
    let mut out = String::with_capacity(doc.len() + generated.len());
    out.push_str(&doc[..after_begin]);
    out.push('\n');
    out.push_str(generated.trim_end());
    out.push('\n');
    out.push_str(&doc[end_idx..]);
    Ok(out)
}

fn resolve_project_root() -> PathBuf {
    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if cwd.join("keymap.toml").exists() {
        return cwd;
    }
    if let Ok(home) = env::var("HOME") {
        let dev_root = Path::new(&home).join("Projects/neuzot/apps/neuzot-keymap");
        if dev_root.join("keymap.toml").exists() {
            return dev_root;
        }
    }
    cwd
}

fn config_root() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    run(&args, &resolve_project_root(), config_root().as_deref())
}

fn run(args: &[String], root: &Path, config: Option<&Path>) -> ExitCode {
    let check_only = args.iter().any(|a| a == "--check");
    let deploy = args.iter().any(|a| a == "--apply");
    let generate_comp_only = args.iter().any(|a| a == "generate-comp" || a == "--comp");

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

    let errors = validate(&spec);
    if !errors.is_empty() {
        eprintln!("Validation FAILED:");
        for err in errors {
            eprintln!("  - {err}");
        }
        return ExitCode::FAILURE;
    }

    println!(
        "Validation OK: {} bindings, {} workspaces (0 collisions).",
        spec.bindings.len(),
        spec.workspaces.count
    );

    if check_only {
        return ExitCode::SUCCESS;
    }

    let comp_keybinds_json = render_comp_keybinds_json(&spec);

    let out_dir = root.join("out");
    if let Err(e) = fs::create_dir_all(&out_dir) {
        eprintln!("Failed to create {}: {e}", out_dir.display());
        return ExitCode::FAILURE;
    }

    let out_path = out_dir.join("keybinds.json");
    if let Err(e) = fs::write(&out_path, &comp_keybinds_json) {
        eprintln!("Failed to write {}: {e}", out_path.display());
        return ExitCode::FAILURE;
    }

    let keymap_section = render_keymap_section(&spec);
    if !generate_comp_only {
        for (name, content) in [
            ("qmk_hooks.inc", render_qmk_hooks()),
            ("KEYMAP_SECTION.md", keymap_section.as_str()),
        ] {
            let path = out_dir.join(name);
            if let Err(e) = fs::write(&path, content) {
                eprintln!("Failed to write {}: {e}", path.display());
                return ExitCode::FAILURE;
            }
        }
        println!("Generated artifacts in {}", out_dir.display());
        if !deploy {
            return ExitCode::SUCCESS;
        }
    }

    let Some(config) = config else {
        eprintln!("No configuration directory available");
        return ExitCode::FAILURE;
    };
    let neuzot_dir = config.join("neuzot");
    if let Err(e) = fs::create_dir_all(&neuzot_dir) {
        eprintln!("Failed to create {}: {e}", neuzot_dir.display());
        return ExitCode::FAILURE;
    }
    let comp_dst = neuzot_dir.join("keybinds.json");
    if let Err(e) = fs::write(&comp_dst, &comp_keybinds_json) {
        eprintln!("Failed to write {}: {e}", comp_dst.display());
        return ExitCode::FAILURE;
    }
    if generate_comp_only {
        println!("Generated neuzot-comp keybinds:");
        println!("  - {}", out_path.display());
        println!("  - {}", comp_dst.display());
        return ExitCode::SUCCESS;
    }

    let guide_dst = neuzot_dir.join("KEYMAP.md");
    let updated_guide = if guide_dst.exists() {
        match fs::read_to_string(&guide_dst)
            .map_err(|e| e.to_string())
            .and_then(|doc| splice_marker_section(&doc, &keymap_section))
        {
            Ok(s) => s,
            Err(e) => {
                eprintln!("Failed to update {}: {e}", guide_dst.display());
                return ExitCode::FAILURE;
            }
        }
    } else {
        format!("# Neuzot 0S 단축키 가이드\n\n{MARKER_BEGIN}\n{keymap_section}\n{MARKER_END}\n")
    };

    if let Err(e) = fs::write(&guide_dst, updated_guide) {
        eprintln!("Failed to write {}: {e}", guide_dst.display());
        return ExitCode::FAILURE;
    }

    println!("Applied:");
    println!("  - {}", comp_dst.display());
    println!("  - {}", guide_dst.display());

    ExitCode::SUCCESS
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
        let errors = validate(&parse_toml(sample).unwrap());
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("Wire collision"));
    }

    #[test]
    fn rejects_missing_or_blank_actions() {
        for action in ["", "action = \"   \""] {
            let raw = format!("[[bindings]]\nid = \"a\"\nwire = \"SUPER,a\"\n{action}");
            let errors = validate(&parse_toml(&raw).unwrap());
            assert_eq!(errors.len(), 1);
            assert!(errors[0].contains("action"));
        }
    }

    #[test]
    fn splices_marker_section_preserving_manual_content() {
        let doc = "HEADER\n<!-- BEGIN:neuzot-keymap -->\nOLD\n<!-- END:neuzot-keymap -->\nFOOTER\n";
        let merged = splice_marker_section(doc, "NEW_BODY\n").unwrap();
        assert_eq!(
            merged,
            "HEADER\n<!-- BEGIN:neuzot-keymap -->\nNEW_BODY\n<!-- END:neuzot-keymap -->\nFOOTER\n"
        );
    }

    #[test]
    fn renders_neuzot_comp_keybinds_json_from_real_keymap() {
        let spec = parse_toml(KEYMAP).unwrap();
        assert!(validate(&spec).is_empty());
        let json = render_comp_keybinds_json(&spec);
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
        check("", "XF86Launch9", "toggle-fullscreen");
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

    #[test]
    fn cli_writes_only_the_requested_artifacts() {
        fn names(dir: &Path) -> Vec<String> {
            let mut files = fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect::<Vec<_>>();
            files.sort();
            files
        }

        let root = env::temp_dir().join(format!("neuzot-keymap-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("keymap.toml"), KEYMAP).unwrap();
        let out = root.join("out");
        let config = root.join("config");
        let dest = config.join("neuzot");
        let invoke = |args: &[String]| {
            assert_eq!(run(args, &root, Some(&config)), ExitCode::SUCCESS);
        };

        invoke(&["--check".into()]);
        assert!(!out.exists() && !config.exists());

        invoke(&["generate-comp".into()]);
        assert_eq!(names(&out), ["keybinds.json"]);
        assert_eq!(names(&config), ["neuzot"]);
        assert_eq!(names(&dest), ["keybinds.json"]);
        let json = fs::read(out.join("keybinds.json")).unwrap();
        assert_eq!(fs::read(dest.join("keybinds.json")).unwrap(), json);
        fs::remove_dir_all(&config).unwrap();
        fs::remove_dir_all(&out).unwrap();

        invoke(&[]);
        assert_eq!(
            names(&out),
            ["KEYMAP_SECTION.md", "keybinds.json", "qmk_hooks.inc"]
        );
        assert!(!config.exists());
        assert_eq!(fs::read(out.join("keybinds.json")).unwrap(), json);
        let qmk = fs::read_to_string(out.join("qmk_hooks.inc")).unwrap();
        assert!(qmk.contains("case KC_UP:") && qmk.contains("case KC_LEFT:"));
        let section = fs::read_to_string(out.join("KEYMAP_SECTION.md")).unwrap();
        assert!(section.contains("neuzot-comp 수신"));
        assert!(section.contains("SUPER,WheelUp"));

        invoke(&["--apply".into()]);
        assert_eq!(names(&config), ["neuzot"]);
        assert_eq!(names(&dest), ["KEYMAP.md", "keybinds.json"]);
        assert_eq!(fs::read(dest.join("keybinds.json")).unwrap(), json);
        let guide = dest.join("KEYMAP.md");
        assert!(fs::read_to_string(&guide).unwrap().contains(&section));
        let manual = format!("header\n{MARKER_BEGIN}\n{MARKER_END}\nfooter");
        fs::write(&guide, &manual).unwrap();
        fs::remove_file(dest.join("keybinds.json")).unwrap();
        invoke(&["--comp".into()]);
        assert_eq!(fs::read(dest.join("keybinds.json")).unwrap(), json);
        assert_eq!(fs::read_to_string(&guide).unwrap(), manual);
        invoke(&["--apply".into()]);
        let doc = fs::read_to_string(&guide).unwrap();
        assert!(doc.starts_with("header\n") && doc.ends_with("\nfooter"));
        assert!(doc.contains(section.trim_end()));
        fs::remove_dir_all(&root).unwrap();
    }
}
