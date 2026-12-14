use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const CATEGORY_ORDER: &[(&str, &str)] = &[
    ("focus", "1. 포커싱 & 뷰 이동 (우메타 RGUI + 방향키 중심)"),
    (
        "tile_move",
        "2. 타일 이동 · 크기 조절 · 태그 이동 (좌메타 LGUI + 방향키 중심)",
    ),
    ("window_state", "3. 창 상태 제어"),
    ("layout", "4. 레이아웃 전환"),
    ("apps", "5. 앱 · 셸 실행"),
    ("system", "6. OS / WM 시스템 제어"),
    ("media", "7. 미디어 · 볼륨 · 스크린샷"),
];

#[derive(Debug, Default, Clone)]
struct Meta {
    name: String,
    keyboard: String,
    wm: String,
    env_root: String,
}

#[derive(Debug, Default, Clone)]
struct Binding {
    category: String,
    id: String,
    kind: String,
    bind_group: String,
    physical: String,
    wire: String,
    dispatcher: String,
    arg: String,
    desc: String,
}

#[derive(Debug, Default, Clone)]
struct Workspaces {
    count: usize,
    start_key: usize,
    skip_view_start_key: bool,
    view_mod: String,
    move_mod: String,
    multi_view_mod: String,
}

#[derive(Debug, Default, Clone)]
struct LayoutItem {
    key: String,
    layout: String,
    desc: String,
}

#[derive(Debug, Default, Clone)]
struct WorkspaceKey {
    key: String,
    tag: usize,
}

#[derive(Debug, Default, Clone)]
struct Spec {
    meta: Meta,
    workspaces: Workspaces,
    bindings: Vec<Binding>,
    layout_select: Vec<LayoutItem>,
    workspace_keys: Vec<WorkspaceKey>,
}

enum Section {
    None,
    Meta,
    Workspaces,
    QmkWire,
    Binding(Binding),
    LayoutSelect(LayoutItem),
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
        Section::Binding(mut b) => {
            if b.kind.is_empty() {
                b.kind = "bind".into();
            }
            spec.bindings.push(b);
        }
        Section::LayoutSelect(item) => spec.layout_select.push(item),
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
        if line == "[meta]" {
            flush_section(&mut spec, &mut sec);
            sec = Section::Meta;
            continue;
        }
        if line == "[workspaces]" {
            flush_section(&mut spec, &mut sec);
            sec = Section::Workspaces;
            continue;
        }
        if line == "[qmk_wire]" {
            flush_section(&mut spec, &mut sec);
            sec = Section::QmkWire;
            continue;
        }
        if line == "[[bindings]]" {
            flush_section(&mut spec, &mut sec);
            sec = Section::Binding(Binding::default());
            continue;
        }
        if line == "[[layout_select]]" {
            flush_section(&mut spec, &mut sec);
            sec = Section::LayoutSelect(LayoutItem::default());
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
            Section::Meta => match key {
                "name" => spec.meta.name = val,
                "keyboard" => spec.meta.keyboard = val,
                "wm" => spec.meta.wm = val,
                "env_root" => spec.meta.env_root = val,
                _ => {}
            },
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
                "multi_view_mod" => spec.workspaces.multi_view_mod = val,
                _ => {}
            },
            Section::QmkWire => {}
            Section::Binding(b) => match key {
                "category" => b.category = val,
                "id" => b.id = val,
                "kind" => b.kind = val,
                "physical" => b.physical = val,
                "wire" => b.wire = val,
                "dispatcher" => b.dispatcher = val,
                "bind_group" => b.bind_group = val,
                "arg" => b.arg = val,
                "desc" => b.desc = val,
                _ => {}
            },
            Section::LayoutSelect(item) => match key {
                "key" => item.key = val,
                "layout" => item.layout = val,
                "desc" => item.desc = val,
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

fn normalize_wire(kind: &str, wire: &str) -> Result<String, String> {
    let mut parts = wire.split(',').map(str::trim);
    let Some(raw_mods) = parts.next() else {
        return Err(format!("Invalid wire spec: '{wire}'"));
    };
    let Some(raw_key) = parts.next() else {
        return Err(format!("Invalid wire spec (expected 'MODS,KEY'): '{wire}'"));
    };
    if parts.next().is_some() || raw_key.is_empty() {
        return Err(format!("Invalid wire spec (expected 'MODS,KEY'): '{wire}'"));
    }
    let mut mods: Vec<String> = raw_mods
        .split('+')
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_uppercase)
        .collect();
    mods.sort();
    Ok(format!(
        "{kind}:{},{key}",
        mods.join("+"),
        key = raw_key.to_lowercase()
    ))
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

        match normalize_wire(&b.kind, &b.wire) {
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
        let entries = [
            ("ws_view", &ws.view_mod),
            ("ws_move", &ws.move_mod),
            ("ws_multi", &ws.multi_view_mod),
        ];
        for (label, m) in entries {
            if m.is_empty() || (label == "ws_view" && i == 0 && ws.skip_view_start_key) {
                continue;
            }
            let wire = format!("{m},{key}");
            if let Ok(norm) = normalize_wire("bind", &wire) {
                let tag_id = format!("{label}_{}", i + 1);
                if let Some(prev) = seen_wires.insert(norm, tag_id.clone()) {
                    errors.push(format!(
                        "Workspace collision on '{wire}': '{prev}' vs '{tag_id}'"
                    ));
                }
            }
        }
    }

    let mut seen_layout_keys = HashSet::new();
    for item in &spec.layout_select {
        if !seen_layout_keys.insert(item.key.clone()) {
            errors.push(format!("Duplicate layout_select key: '{}'", item.key));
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

fn render_bind_conf(spec: &Spec) -> String {
    let mut lines = vec![
        "# Generated by neuzot-keymap (Rust) — DO NOT EDIT DIRECTLY".to_string(),
        format!("# Keyboard: {} | WM: {}", spec.meta.keyboard, spec.meta.wm),
        String::new(),
    ];

    let mut grouped: BTreeMap<&str, Vec<&Binding>> = BTreeMap::new();
    for b in &spec.bindings {
        grouped.entry(b.category.as_str()).or_default().push(b);
    }

    for (cat, title) in CATEGORY_ORDER {
        let Some(items) = grouped.get(cat) else {
            continue;
        };
        lines.push(format!("# {title}"));
        let mut prev_group: Option<&str> = None;
        for b in items {
            let prefix = if b.kind == "axis" { "axisbind" } else { "bind" };
            let same_group =
                !b.bind_group.is_empty() && prev_group.map(|g| g == b.bind_group).unwrap_or(false);
            if !same_group {
                lines.push(format!("# [{}] {}", b.physical, b.desc));
            }
            lines.push(format!("{prefix}={},{},{}", b.wire, b.dispatcher, b.arg));
            prev_group = if b.bind_group.is_empty() {
                None
            } else {
                Some(b.bind_group.as_str())
            };
        }
        lines.push(String::new());
    }

    let ws = &spec.workspaces;
    if ws.count > 0 {
        lines.push("# 8. 워크스페이스(태그) 직접 접근 (_NUM 0~8 -> Tag 1~9)".into());
        for i in 0..ws.count {
            if i == 0 && ws.skip_view_start_key {
                continue;
            }
            lines.push(format!(
                "bind={},{},view,{}",
                ws.view_mod,
                ws.start_key + i,
                i + 1
            ));
        }
        lines.push(String::new());
        for i in 0..ws.count {
            lines.push(format!(
                "bind={},{},tag,{}",
                ws.move_mod,
                ws.start_key + i,
                i + 1
            ));
        }
        lines.push(String::new());
        for i in 0..ws.count {
            lines.push(format!(
                "bind={},{},toggleview,{}",
                ws.multi_view_mod,
                ws.start_key + i,
                i + 1
            ));
        }
        lines.push(String::new());
    }

    if !spec.workspace_keys.is_empty() {
        lines
            .push("# 9. Corne V4 40% 전용 워크스페이스 직접 접근 (넘패드 물리 위치 그대로)".into());
        lines.push(
            "# 하단(n/m/,) = Tag 1~3 | 홈로우(h/j/k) = Tag 4~6 | 상단(y/u/i) = Tag 7~9".into(),
        );
        for wk in &spec.workspace_keys {
            lines.push(format!("bind={},{},view,{}", ws.view_mod, wk.key, wk.tag));
        }
        lines.push(String::new());
        for wk in &spec.workspace_keys {
            lines.push(format!("bind={},{},tag,{}", ws.move_mod, wk.key, wk.tag));
        }
        lines.push(String::new());
    }

    lines.join("\n")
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

fn parse_wire_to_comp(wire: &str) -> Option<(Vec<String>, String)> {
    let (raw_mods, raw_key) = wire.split_once(',')?;
    let key = raw_key.trim();
    if key.is_empty() {
        return None;
    }
    let mods: Vec<String> = raw_mods
        .split('+')
        .map(str::trim)
        .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case("NONE"))
        .map(str::to_ascii_lowercase)
        .collect();
    Some((mods, key.to_string()))
}

fn map_binding_to_comp_action(dispatcher: &str, arg: &str) -> Option<String> {
    let d = dispatcher.trim();
    let a = arg.trim();
    match d {
        "focusdir" => match a.to_ascii_lowercase().as_str() {
            "left" | "right" | "up" | "down" => {
                Some(format!("focus-dir {}", a.to_ascii_lowercase()))
            }
            _ => None,
        },
        "move_client" if matches!(a, "up" | "down" | "left" | "right") => {
            Some(format!("move-tile {a}"))
        }
        "viewtoleft" => Some("ws prev".into()),
        "viewtoright" => Some("ws next".into()),
        "viewtoleft_have_client" => Some("ws prev-used".into()),
        "viewtoright_have_client" => Some("ws next-used".into()),
        "tagtoleft" => Some("move-ws prev".into()),
        "tagtoright" => Some("move-ws next".into()),
        "killclient" => Some("close".to_string()),
        "togglefloating" => Some("toggle-floating".to_string()),
        "togglemaximizescreen" => Some("toggle-maximized".into()),
        "togglefullscreen" | "togglefakefullscreen" => Some("toggle-fullscreen".to_string()),
        "reload_config" => Some("reload".to_string()),
        "quit" => Some("quit".to_string()),
        "switch_layout" => Some("layout next".to_string()),
        "setlayout" if !a.is_empty() => Some(format!("layout {a}")),
        "overcircle" => match a.to_ascii_lowercase().as_str() {
            "next" => Some("focus next".to_string()),
            "prev" => Some("focus prev".to_string()),
            _ => None,
        },
        "view" => a
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=9).contains(n))
            .map(|n| format!("ws {n}")),
        "tag" => a
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=9).contains(n))
            .map(|n| format!("move-ws {n}")),
        "spawn" if !a.is_empty() => Some(format!("spawn {a}")),
        // The shared keymap also generates Mango bindings. Only Neuzot can
        // handle these height shortcuts directly in the compositor.
        "spawn_shell" if a == "$HOME/.config/mango/scripts/smart_window_adjust.sh up" => {
            Some("resize-focused height 50".into())
        }
        "spawn_shell" if a == "$HOME/.config/mango/scripts/smart_window_adjust.sh down" => {
            Some("resize-focused height -50".into())
        }
        "spawn_shell" if !a.is_empty() => Some(format!("spawn {a}")),
        _ => None,
    }
}

fn render_comp_keybinds_json(spec: &Spec) -> String {
    let mut entries: Vec<(Vec<String>, String, String)> = Vec::new();

    for b in &spec.bindings {
        let Some((mods, mut key)) = parse_wire_to_comp(&b.wire) else {
            continue;
        };
        if b.kind == "axis" {
            key = match key.as_str() {
                "UP" => "WheelUp".into(),
                "DOWN" => "WheelDown".into(),
                _ => continue,
            };
        }
        let Some(action) = map_binding_to_comp_action(&b.dispatcher, &b.arg) else {
            continue;
        };
        entries.push((mods, key, action));
    }

    let ws = &spec.workspaces;
    if ws.count > 0 {
        for i in 0..ws.count {
            let tag = i + 1;
            let key_num = ws.start_key + i;
            if !(i == 0 && ws.skip_view_start_key)
                && !ws.view_mod.is_empty()
                && let Some((mods, key)) = parse_wire_to_comp(&format!("{},{key_num}", ws.view_mod))
            {
                entries.push((mods, key, format!("ws {tag}")));
            }
            if !ws.move_mod.is_empty()
                && let Some((mods, key)) = parse_wire_to_comp(&format!("{},{key_num}", ws.move_mod))
            {
                entries.push((mods, key, format!("move-ws {tag}")));
            }
        }
    }

    for wk in &spec.workspace_keys {
        if !ws.view_mod.is_empty()
            && let Some((mods, key)) = parse_wire_to_comp(&format!("{},{}", ws.view_mod, wk.key))
        {
            entries.push((mods, key, format!("ws {}", wk.tag)));
        }
        if !ws.move_mod.is_empty()
            && let Some((mods, key)) = parse_wire_to_comp(&format!("{},{}", ws.move_mod, wk.key))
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

fn render_keymodes_toml(spec: &Spec) -> String {
    let mut lines = vec![
        "# Generated by neuzot-keymap (Rust) — DO NOT EDIT DIRECTLY".to_string(),
        "# MangoWC 레이아웃 선택 키모드 (Meta + N 진입 → 1키 선택 후 자동 복귀)".to_string(),
        String::new(),
        "[bind.layout_select]".to_string(),
    ];
    for item in &spec.layout_select {
        lines.push(format!(
            "{} = \"spawn_shell,{}/bin/select-layout {}\"",
            item.key, spec.meta.env_root, item.layout
        ));
    }
    lines.push("Escape = \"setkeymode,default\"".into());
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
        lines.push("| 기능 | 단축키 | Mango 수신 |".into());
        lines.push("| :--- | :--- | :--- |".into());
        for b in items {
            lines.push(format!("| {} | `{}` | `{}` |", b.desc, b.physical, b.wire));
        }
        lines.push(String::new());
    }

    if !spec.layout_select.is_empty() {
        lines.push("## 레이아웃 즉시 선택 (`F17` → 1키)".into());
        lines.push(String::new());
        lines.push("| 기능 | 단축키 | 레이아웃 |".into());
        lines.push("| :--- | :--- | :--- |".into());
        for item in &spec.layout_select {
            lines.push(format!(
                "| {} | `F17 → {}` | `{}` |",
                item.desc, item.key, item.layout
            ));
        }
        lines.push(String::new());
    }

    let ws = &spec.workspaces;
    if ws.count > 0 {
        lines.push("## 워크스페이스 (태그 1~9)".into());
        lines.push(String::new());
        lines.push("| 기능 | 단축키 |".into());
        lines.push("| :--- | :--- |".into());
        if ws.skip_view_start_key {
            lines.push(format!(
                "| 태그 2~{} 보기 | `{} + 1~{}` |",
                ws.count,
                ws.view_mod,
                ws.start_key + ws.count - 1
            ));
        } else {
            lines.push(format!(
                "| 태그 1~{} 보기 | `{} + {}~{}` |",
                ws.count,
                ws.view_mod,
                ws.start_key,
                ws.start_key + ws.count - 1
            ));
        }
        lines.push(format!(
            "| 창을 태그 1~{}로 이동 | `{} + {}~{}` |",
            ws.count,
            ws.move_mod,
            ws.start_key,
            ws.start_key + ws.count - 1
        ));
        lines.push(format!(
            "| 여러 태그 동시 보기 토글 (1~{}) | `{} + {}~{}` |",
            ws.count,
            ws.multi_view_mod,
            ws.start_key,
            ws.start_key + ws.count - 1
        ));
        for wk in &spec.workspace_keys {
            lines.push(format!(
                "| 태그 {} 이동 (Corne 넘패드) | `{} + {}` |",
                wk.tag, ws.view_mod, wk.key
            ));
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
    let check_only = args.iter().any(|a| a == "--check");
    let apply = args.iter().any(|a| a == "--apply");
    let generate_comp_only = args.iter().any(|a| a == "generate-comp" || a == "--comp");

    let root = resolve_project_root();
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
        "Validation OK: {} bindings, {} workspaces, {} layouts (0 collisions).",
        spec.bindings.len(),
        spec.workspaces.count,
        spec.layout_select.len()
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

    if generate_comp_only {
        let out_path = out_dir.join("keybinds.json");
        if let Err(e) = fs::write(&out_path, &comp_keybinds_json) {
            eprintln!("Failed to write {}: {e}", out_path.display());
            return ExitCode::FAILURE;
        }
        let Some(config) = config_root() else {
            eprintln!("No configuration directory available");
            return ExitCode::FAILURE;
        };
        let neuzot_dir = config.join("neuzot");
        if let Err(e) = fs::create_dir_all(&neuzot_dir) {
            eprintln!("Failed to create {}: {e}", neuzot_dir.display());
            return ExitCode::FAILURE;
        }
        let dst = neuzot_dir.join("keybinds.json");
        if let Err(e) = fs::write(&dst, &comp_keybinds_json) {
            eprintln!("Failed to write {}: {e}", dst.display());
            return ExitCode::FAILURE;
        }
        println!("Generated neuzot-comp keybinds:");
        println!("  - {}", out_path.display());
        println!("  - {}", dst.display());
        return ExitCode::SUCCESS;
    }

    let bind_conf = render_bind_conf(&spec);
    let keymodes_toml = render_keymodes_toml(&spec);
    let qmk_hooks = render_qmk_hooks().to_string();
    let keymap_section = render_keymap_section(&spec);

    let outputs = [
        ("bind.conf", bind_conf.as_str()),
        ("keymodes.toml", keymodes_toml.as_str()),
        ("qmk_hooks.inc", qmk_hooks.as_str()),
        ("KEYMAP_SECTION.md", keymap_section.as_str()),
        ("keybinds.json", comp_keybinds_json.as_str()),
    ];
    for (name, content) in outputs {
        let p = out_dir.join(name);
        if let Err(e) = fs::write(&p, content) {
            eprintln!("Failed to write {}: {e}", p.display());
            return ExitCode::FAILURE;
        }
    }
    println!("Generated artifacts in {}", out_dir.display());

    if apply {
        let Some(config) = config_root() else {
            eprintln!("No configuration directory available");
            return ExitCode::FAILURE;
        };
        let mango_dir = config.join("mango");
        let neuzot_dir = config.join("neuzot");
        if let Err(e) = fs::create_dir_all(&mango_dir).and_then(|_| fs::create_dir_all(&neuzot_dir))
        {
            eprintln!("Failed to create config dirs: {e}");
            return ExitCode::FAILURE;
        }

        let bind_dst = mango_dir.join("bind.conf");
        let modes_dst = mango_dir.join("keymodes.toml");
        if let Err(e) =
            fs::write(&bind_dst, &bind_conf).and_then(|_| fs::write(&modes_dst, &keymodes_toml))
        {
            eprintln!("Failed to deploy mango configs: {e}");
            return ExitCode::FAILURE;
        }

        let comp_dst = neuzot_dir.join("keybinds.json");
        if let Err(e) = fs::write(&comp_dst, &comp_keybinds_json) {
            eprintln!("Failed to write {}: {e}", comp_dst.display());
            return ExitCode::FAILURE;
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
        println!("  - {}", bind_dst.display());
        println!("  - {}", modes_dst.display());
        println!("  - {}", comp_dst.display());
        println!("  - {}", guide_dst.display());
    }

    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_wire_sorts_modifiers_case_insensitively() {
        assert_eq!(
            normalize_wire("bind", "SHIFT+SUPER,Up").unwrap(),
            normalize_wire("bind", "super+shift,up").unwrap()
        );
    }

    #[test]
    fn detects_duplicate_wire_collision() {
        let sample = r#"
[meta]
name = "test"
[[bindings]]
category = "focus"
id = "a"
wire = "SUPER+SHIFT,Up"
dispatcher = "viewtoleft"
[[bindings]]
category = "focus"
id = "b"
wire = "SHIFT+SUPER,up"
dispatcher = "tagtoleft"
"#;
        let spec = parse_toml(sample).unwrap();
        let errs = validate(&spec);
        assert_eq!(errs.len(), 1);
        assert!(errs[0].contains("Wire collision"));
    }

    #[test]
    fn parses_real_keymap_toml_without_collisions() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("keymap.toml");
        let raw = fs::read_to_string(path).unwrap();
        let spec = parse_toml(&raw).unwrap();
        assert!(validate(&spec).is_empty());
        assert_eq!(spec.workspaces.count, 9);
        assert_eq!(spec.layout_select.len(), 9);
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
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("keymap.toml");
        let raw = fs::read_to_string(path).unwrap();
        let spec = parse_toml(&raw).unwrap();
        let json = render_comp_keybinds_json(&spec);

        assert!(json.starts_with("{\n  \"bindings\": [\n"));
        assert!(
            json.contains("\"mods\": [\"super\"], \"key\": \"Up\", \"action\": \"focus-dir up\"")
        );
        assert!(json.contains("\"mods\": [\"alt\"], \"key\": \"F4\", \"action\": \"close\""));
        assert!(json.contains("\"mods\": [\"super\"], \"key\": \"r\", \"action\": \"reload\""));
        assert!(json.contains(
            "\"mods\": [\"super\", \"shift\"], \"key\": \"Escape\", \"action\": \"quit\""
        ));
        assert!(json.contains("\"mods\": [\"super\"], \"key\": \"space\", \"action\": \"spawn neuzot-drawer ipc locus toggle\""));
        assert!(json.contains("\"mods\": [\"super\"], \"key\": \"1\", \"action\": \"ws 1\""));
        assert!(json.contains(
            "\"mods\": [\"super\", \"shift\"], \"key\": \"1\", \"action\": \"move-ws 1\""
        ));
        assert!(json.contains("\"mods\": [\"super\"], \"key\": \"9\", \"action\": \"ws 9\""));
        assert!(!json.contains("\"key\": \"n\", \"action\": \"ws 1\""));
        for action in ["ws prev", "ws next-used", "move-ws next", "move-tile left"] {
            assert!(json.contains(&format!("\"action\": \"{action}\"")));
        }
        assert_eq!(
            map_binding_to_comp_action("spawn_shell", "echo hello").as_deref(),
            Some("spawn echo hello")
        );
        assert!(json.contains("WheelUp") && json.contains("WheelDown"));
        assert!(json.contains("\"key\": \"Up\", \"action\": \"resize-focused height 50\""));
        assert!(json.contains("\"key\": \"Down\", \"action\": \"resize-focused height -50\""));
        assert!(!json.contains("smart_window_adjust.sh"));
    }
}
