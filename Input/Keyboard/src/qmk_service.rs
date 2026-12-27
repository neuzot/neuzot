use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{LEGACY_DIR, MANIFEST, USER_DIR, kbd_config_dir, via_hid};
use neuzot_config::paths;

mod adapter;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum KeymapSource {
    #[default]
    Qmk,
    Vial,
    ViaLive,
    ViaCache,
}

#[derive(Debug, Clone)]
pub struct KbdKey {
    pub code: String,
    pub label: String,
}

impl KbdKey {
    pub fn qmk(raw: &str) -> Self {
        Self { code: raw.into(), label: humanize_qmk_key(raw) }
    }
}

#[derive(Debug, Clone, Default)]
pub struct KbdRow {
    /// Column slot for each key. Empty slots between two keys are drawn as a
    /// wider gap (split keyboards, cluster gaps).
    pub slots: Vec<usize>,
}

#[derive(Debug, Clone)]
pub struct KbdLayer {
    pub index: usize,
    pub name: String,
    pub keys: Vec<KbdKey>,
    pub rows: Vec<KbdRow>,
}

#[derive(Debug, Clone, Default)]
pub struct KbdOption {
    pub id: String,
    pub name: String,
    pub connected: bool,
    pub active: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KbdGuideItem {
    pub trigger: String,
    pub desc: String,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PhysicalKey {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug, Clone, Default)]
pub struct KbdKeymapData {
    pub usb_id: Option<(u16, u16)>,
    pub source: KeymapSource,
    pub encoder: Option<usize>,
    pub keymap_path: PathBuf,
    pub split_gap: f32,
    pub keyboards: Vec<KbdOption>,
    pub layers: Vec<KbdLayer>,
    pub geometry: Vec<PhysicalKey>,
    pub guides: Vec<KbdGuideItem>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct Manifest {
    #[serde(default)]
    keyboards: Vec<KbdSpec>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct KbdSpec {
    #[serde(default)]
    pub(crate) id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    vendor: String,
    #[serde(default)]
    product: String,
    #[serde(default)]
    format: String,
    #[serde(default)]
    pub(crate) keymap: String,
    #[serde(default)]
    pub(crate) via_layout: String,
    #[serde(default)]
    pub(crate) layout_json: String,
    #[serde(default)]
    layout_name: String,
    #[serde(default)]
    split_gap: f32,
    #[serde(default)]
    flash: String,
    #[serde(default)]
    rows: Vec<RowSpec>,
    #[serde(default)]
    layer_names: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct RowSpec {
    #[serde(default)]
    keys: usize,
    #[serde(default)]
    split_after: Option<usize>,
    #[serde(default = "one_slot")]
    gap_slots: usize,
    #[serde(default)]
    indent: usize,
}

fn one_slot() -> usize {
    1
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ActiveKeyboard {
    active_id: String,
}

fn active_state_path() -> PathBuf {
    paths::state_path("kbd-active.json")
}

pub(crate) fn load_manifest(path: &Path) -> Result<Vec<KbdSpec>, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str::<Manifest>(&raw)
        .map(|m| m.keyboards)
        // A serde error can contain a private command or mapping.
        .map_err(|e| {
            format!(
                "{}: invalid manifest at {}:{}",
                path.display(),
                e.line(),
                e.column()
            )
        })
}

fn load_persisted_active() -> Option<String> {
    let raw = fs::read_to_string(active_state_path()).ok()?;
    let active = serde_json::from_str::<ActiveKeyboard>(&raw).ok()?;
    (!active.active_id.trim().is_empty()).then_some(active.active_id)
}

pub fn save_active_keyboard(id: &str) {
    let state = ActiveKeyboard {
        active_id: id.to_string(),
    };
    paths::atomic_write_json(&active_state_path(), &state);
}

/// Loads the keymap that should be shown right now.
///
/// Detection order: a connected, previously selected keyboard; the first
/// connected keyboard; the previously selected keyboard (even if unplugged);
/// then the first manifest entry. This keeps the panel useful while a board is
/// disconnected.
pub fn load_kbd_keymap() -> KbdKeymapData {
    load_keymap(None)
}

/// Loads a specific keyboard by manifest id (used by the selector pills).
pub fn load_keyboard_keymap(id: &str) -> KbdKeymapData {
    load_keymap(Some(id))
}

fn load_keymap(requested: Option<&str>) -> KbdKeymapData {
    let root = kbd_config_dir();
    let specs = load_manifest(&root.join(MANIFEST)).unwrap_or_default();
    let connected = connected_keyboard_ids(&specs);
    let active = requested
        .filter(|id| specs.iter().any(|s| s.id == *id))
        .map(str::to_owned)
        .unwrap_or_else(|| choose_active(&specs, &connected, load_persisted_active().as_deref()));
    build_keymap(&root, &specs, &active, &connected, |spec, layout| {
        via_hid::load_via_layers(&spec.id, &spec.vendor, &spec.product, layout)
    })
}

fn choose_active(specs: &[KbdSpec], connected: &[String], persisted: Option<&str>) -> String {
    if let Some(id) = persisted
        && connected.iter().any(|c| c == id)
    {
        return id.to_string();
    }
    if let Some(first) = connected.first() {
        return first.clone();
    }
    if let Some(id) = persisted
        && specs.iter().any(|s| s.id == id)
    {
        return id.to_string();
    }
    specs.first().map(|s| s.id.clone()).unwrap_or_default()
}

fn connected_keyboard_ids(specs: &[KbdSpec]) -> Vec<String> {
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir("/sys/class/input") else {
        return found;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("event") {
            continue;
        }
        let Ok(raw) = fs::read_to_string(entry.path().join("device/uevent")) else {
            continue;
        };
        let Some(product) = raw.lines().find_map(|line| line.strip_prefix("PRODUCT=")) else {
            continue;
        };
        let parts: Vec<&str> = product.split('/').collect();
        if parts.len() < 3 {
            continue;
        }
        let vendor = parse_hex_id(parts[1]);
        let product_id = parse_hex_id(parts[2]);
        let Some(vendor) = vendor else { continue };
        let Some(product_id) = product_id else {
            continue;
        };
        if let Some(spec) = specs.iter().find(|s| {
            parse_hex_id(&s.vendor) == Some(vendor) && parse_hex_id(&s.product) == Some(product_id)
        }) && !found.contains(&spec.id)
        {
            found.push(spec.id.clone());
        }
    }
    found
}

fn parse_hex_id(raw: &str) -> Option<u16> {
    u16::from_str_radix(raw.trim().trim_start_matches("0x"), 16).ok()
}

fn build_keymap(
    root: &Path,
    specs: &[KbdSpec],
    active_id: &str,
    connected: &[String],
    read_via: impl FnOnce(&KbdSpec, &QmkGeomLayout) -> Option<via_hid::ViaReadResult>,
) -> KbdKeymapData {
    let Some(spec) = specs
        .iter()
        .find(|s| s.id == active_id)
        .or_else(|| specs.first())
    else {
        return KbdKeymapData {
            keymap_path: root.join(MANIFEST),
            ..Default::default()
        };
    };
    let keymap_path = root.join(&spec.keymap);
    let adapter = adapter::for_model(&spec.id);
    let layout_file = if spec.via_layout.is_empty() { &spec.layout_json } else { &spec.via_layout };
    let layout = (!layout_file.is_empty())
        .then(|| fs::read_to_string(root.join(layout_file)).ok())
        .flatten();
    let qmk = layout.as_deref().and_then(|raw| qmk_layout(raw, &spec.layout_name));
    let via = qmk
        .as_ref()
        .filter(|_| !spec.via_layout.is_empty())
        .and_then(|layout| read_via(spec, layout));
    // The layer diagram and its guides must describe the same snapshot.
    let via_meta = via.as_ref().map(|v| (v.live, v.protocol_version));
    let raw = if via.is_none() {
        fs::read_to_string(&keymap_path).ok()
    } else {
        None
    };
    let mut layers = if let Some(via) = via {
        via.layers
            .into_iter()
            .enumerate()
            .map(|(index, keycodes)| KbdLayer {
                index,
                name: if index == 0 { "Base".into() } else { format!("L{index}") },
                keys: keycodes.into_iter().map(|kc| KbdKey {
                    code: format!("0x{kc:04X}"),
                    label: adapter.via_label(kc),
                }).collect(),
                rows: Vec::new(),
            })
            .collect()
    } else {
        match spec.format.as_str() {
            "vial_text" => raw.as_deref().map(parse_vial_text).unwrap_or_default(),
            _ => raw.as_deref().map(parse_qmk_keymap).unwrap_or_default(),
        }
    };
    for layer in &mut layers {
        if let Some(name) = spec.layer_names.get(layer.index) {
            layer.name = name.clone();
        }
        layer.rows = build_rows(&spec.rows, layer.keys.len());
        adapter.decorate(layer);
    }
    let guides = if let Some((live, ver)) = via_meta {
        build_via_guides(&layers, live, ver)
    } else {
        build_guides(root, spec, &keymap_path, raw.as_deref(), &layers)
    };
    let geometry = adapter.geometry(qmk.as_ref(), layout.as_deref(), raw.as_deref());
    let source = match via_meta {
        Some((true, _)) => KeymapSource::ViaLive,
        Some((false, _)) => KeymapSource::ViaCache,
        None if spec.format == "vial_text" => KeymapSource::Vial,
        None => KeymapSource::Qmk,
    };
    KbdKeymapData {
        usb_id: parse_hex_id(&spec.vendor).zip(parse_hex_id(&spec.product)),
        encoder: adapter.encoder(),
        keymap_path: match source {
            KeymapSource::ViaLive | KeymapSource::ViaCache => via_hid::cache_path(&spec.id),
            _ => keymap_path,
        },
        source,
        split_gap: spec.split_gap,
        keyboards: specs
            .iter()
            .map(|s| KbdOption {
                id: s.id.clone(),
                name: if s.name.is_empty() {
                    s.id.clone()
                } else {
                    s.name.clone()
                },
                connected: connected.iter().any(|c| c == &s.id),
                active: s.id == spec.id,
            })
            .collect(),
        layers,
        geometry,
        guides,
    }
}

#[derive(Debug, Deserialize)]
struct MatrixSize {
    rows: usize,
    cols: usize,
}

#[derive(Debug, Deserialize)]
struct QmkGeomFile {
    matrix_size: Option<MatrixSize>,
    #[serde(default)]
    layouts: HashMap<String, QmkGeomLayout>,
}

#[derive(Debug, Deserialize)]
pub(super) struct QmkGeomLayout {
    #[serde(skip)]
    pub(super) size: Option<[usize; 2]>,
    #[serde(default)]
    pub(super) layout: Vec<QmkGeomKey>,
}

#[derive(Debug, Deserialize)]
pub(super) struct QmkGeomKey {
    #[serde(default)]
    pub(super) matrix: Option<[usize; 2]>,
    #[serde(default)]
    x: Option<f32>,
    #[serde(default)]
    y: Option<f32>,
    #[serde(default = "unit_one")]
    w: f32,
    #[serde(default = "unit_one")]
    h: f32,
}

fn unit_one() -> f32 {
    1.0
}

// HID coordinates and the diagram must use the same ordered layout.
pub(super) fn qmk_layout(raw: &str, name: &str) -> Option<QmkGeomLayout> {
    let mut file: QmkGeomFile = serde_json::from_str(raw).ok()?;
    let mut layout = if !name.is_empty() {
        file.layouts.remove(name)?
    } else if file.layouts.len() == 1 {
        file.layouts.into_values().next()?
    } else {
        file.layouts.remove("LAYOUT")?
    };
    layout.size = file.matrix_size.map(|m| [m.rows, m.cols]);
    Some(layout)
}

fn build_rows(specs: &[RowSpec], key_count: usize) -> Vec<KbdRow> {
    let mut rows = Vec::new();
    let mut consumed = 0usize;
    for spec in specs {
        if consumed >= key_count {
            break;
        }
        let count = spec.keys.min(key_count - consumed);
        if count == 0 {
            continue;
        }
        let split_after = spec.split_after.unwrap_or(usize::MAX);
        let gap_slots = spec.gap_slots.max(1);
        let slots = (0..count)
            .map(|i| spec.indent + i + if i >= split_after { gap_slots } else { 0 })
            .collect();
        rows.push(KbdRow { slots });
        consumed += count;
    }
    if consumed < key_count {
        let start = rows
            .last()
            .and_then(|r| r.slots.last())
            .map(|s| s + 2)
            .unwrap_or(0);
        let slots = (0..(key_count - consumed)).map(|i| start + i).collect();
        rows.push(KbdRow { slots });
    }
    rows
}

fn display_layer_name(raw: &str) -> String {
    let name = raw.trim().trim_start_matches('_');
    if name.is_empty() {
        return raw.trim().to_string();
    }
    let mut chars = name.chars();
    let first = chars.next().unwrap_or_default().to_ascii_uppercase();
    format!("{}{}", first, chars.as_str().to_ascii_lowercase())
}

fn parse_layer_enum(raw: &str) -> HashMap<String, (usize, String)> {
    let mut map = HashMap::new();
    for marker in ["enum layers", "enum layer_names"] {
        let Some(pos) = raw.find(marker) else {
            continue;
        };
        let Some(open_rel) = raw[pos..].find('{') else {
            continue;
        };
        let body_start = pos + open_rel + 1;
        let Some(body_len) = raw[body_start..].find('}') else {
            continue;
        };
        let body = &raw[body_start..body_start + body_len];
        let mut next = 0usize;
        for item in body.split(',') {
            let item = item.trim();
            if item.is_empty() {
                continue;
            }
            let mut parts = item.splitn(2, '=');
            let name = parts.next().unwrap_or("").trim();
            if name.is_empty() {
                continue;
            }
            let index = parts
                .next()
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(next);
            next = index + 1;
            map.insert(name.to_string(), (index, display_layer_name(name)));
        }
        break;
    }
    map
}

fn parse_layer_token(names: &HashMap<String, (usize, String)>, token: &str) -> (usize, String) {
    let token = token.trim();
    if let Some((index, name)) = names.get(token) {
        return (*index, name.clone());
    }
    if let Ok(index) = token.parse::<usize>() {
        return (index, format!("Layer {index}"));
    }
    let fallback = match token {
        "_BASE" => "Base",
        "_NAV" => "Nav",
        "_NUM" => "Num",
        "_FN" => "Fn",
        "_SYS" => "Sys",
        "_LOWER" => "Lower",
        "_RAISE" => "Raise",
        other => other.trim_start_matches('_'),
    };
    (0, fallback.to_string())
}

pub fn parse_qmk_keymap(raw: &str) -> Vec<KbdLayer> {
    let cleaned = strip_c_comments(raw);
    let layer_names = parse_layer_enum(&cleaned);
    let mut layers = Vec::new();
    let bytes = cleaned.as_bytes();
    let start = cleaned.find("keymaps").unwrap_or(0);
    let mut i = start;

    while i < bytes.len() {
        if bytes[i] == b'[' {
            let start_num = i + 1;
            if let Some(rel_end) = cleaned[start_num..].find(']') {
                let token = cleaned[start_num..start_num + rel_end].trim();
                let after = cleaned[start_num + rel_end + 1..].trim_start();
                if let Some(after_eq) = after.strip_prefix('=') {
                    let after_eq = after_eq.trim_start();
                    let ident: String = after_eq
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect();
                    if ident.starts_with("LAYOUT")
                        && let Some(open_rel) = after_eq.find('(')
                    {
                        let body_start = cleaned.len() - after_eq.len() + open_rel + 1;
                        if let Some((keys_raw, consumed)) =
                            extract_balanced_parens(&cleaned[body_start..])
                        {
                            let keys = split_top_level_commas(keys_raw)
                                .iter()
                                .map(|tok| tok.trim())
                                .filter(|tok| !tok.is_empty())
                                .map(KbdKey::qmk)
                                .collect::<Vec<_>>();
                            if !keys.is_empty() {
                                let (index, name) = parse_layer_token(&layer_names, token);
                                layers.push(KbdLayer {
                                    index,
                                    name,
                                    keys,
                                    rows: Vec::new(),
                                });
                            }
                            i = body_start + consumed;
                            continue;
                        }
                    }
                }
            }
        }
        i += 1;
    }

    layers.sort_by_key(|l| l.index);
    layers
}

/// Parses Vial's text export (`layer N:` + one physical row per line).
fn strip_md_token(cell: &str) -> &str {
    let mut s = cell.trim();
    loop {
        if let Some(inner) = s.strip_prefix("**").and_then(|v| v.strip_suffix("**")) {
            s = inner.trim();
        } else if let Some(inner) = s.strip_prefix('`').and_then(|v| v.strip_suffix('`')) {
            s = inner.trim();
        } else {
            break;
        }
    }
    s
}

pub fn parse_vial_text(raw: &str) -> Vec<KbdLayer> {
    let mut layers = Vec::new();
    let mut current: Option<KbdLayer> = None;
    let mut in_code_fence = false;

    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("```") {
            in_code_fence = !in_code_fence;
            continue;
        }
        if in_code_fence {
            continue;
        }

        if trimmed.starts_with('#') {
            let heading = trimmed.trim_start_matches('#').trim();
            if let Some(rest) = heading
                .strip_prefix("Layer ")
                .or_else(|| heading.strip_prefix("layer "))
                && let Some(index) = rest
                    .split(|c: char| !c.is_ascii_digit())
                    .next()
                    .and_then(|s| s.parse::<usize>().ok())
            {
                layers.extend(current.take());
                let name = rest.trim_start_matches(|c: char| c.is_ascii_digit())
                    .trim_start_matches([' ', '-', '—', ':']).trim();
                current = Some(KbdLayer {
                    index,
                    name: if name.is_empty() { format!("Layer {index}") } else { name.into() },
                    keys: Vec::new(),
                    rows: Vec::new(),
                });
            }
            continue;
        }

        if trimmed.starts_with('|') && trimmed.ends_with('|') {
            let cells: Vec<&str> = trimmed.trim_matches('|').split('|').collect();
            if let Some(lead) = cells.first().map(|c| strip_md_token(c))
                && let Some(num) = lead.strip_prefix('R')
                && !num.is_empty()
                && num.chars().all(|c| c.is_ascii_digit())
                && let Some(layer) = current.as_mut()
            {
                for cell in &cells[1..] {
                    let tok = strip_md_token(cell);
                    if !tok.is_empty() {
                        layer.keys.push(KbdKey::qmk(tok));
                    }
                }
            }
            continue;
        }

        let line = raw_line.split('#').next().unwrap_or("").trim();
        if line.is_empty()
            || line.starts_with("layout:")
            || line.starts_with("- layout:")
            || line.starts_with('>')
        {
            continue;
        }
        if let Some(rest) = line.strip_prefix("layer ")
            && let Some(index) = rest
                .strip_suffix(':')
                .and_then(|s| s.trim().parse::<usize>().ok())
        {
            layers.extend(current.take());
            current = Some(KbdLayer {
                index,
                name: format!("Layer {index}"),
                keys: Vec::new(),
                rows: Vec::new(),
            });
            continue;
        }
        if let Some(layer) = current.as_mut() {
            layer.keys.extend(line.split_whitespace().map(KbdKey::qmk));
        }
    }
    layers.extend(current);
    layers.sort_by_key(|l| l.index);
    layers
}
fn strip_c_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.char_indices().peekable();
    while let Some((_, ch)) = chars.next() {
        if ch == '/' {
            if let Some(&(_, '/')) = chars.peek() {
                chars.next();
                for (_, c2) in chars.by_ref() {
                    if c2 == '\n' {
                        out.push('\n');
                        break;
                    }
                }
                continue;
            }
            if let Some(&(_, '*')) = chars.peek() {
                chars.next();
                while let Some((_, c2)) = chars.next() {
                    if c2 == '*' && matches!(chars.peek(), Some(&(_, '/'))) {
                        chars.next();
                        break;
                    }
                }
                continue;
            }
        }
        out.push(ch);
    }
    out
}

fn extract_balanced_parens(s: &str) -> Option<(&str, usize)> {
    let mut depth = 1usize;
    let mut chars = s.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if ch == '/' {
            if let Some(&(_, '/')) = chars.peek() {
                chars.next();
                for (_, c2) in chars.by_ref() {
                    if c2 == '\n' {
                        break;
                    }
                }
                continue;
            }
            if let Some(&(_, '*')) = chars.peek() {
                chars.next();
                while let Some((_, c2)) = chars.next() {
                    if c2 == '*' && matches!(chars.peek(), Some(&(_, '/'))) {
                        chars.next();
                        break;
                    }
                }
                continue;
            }
        }
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&s[..idx], idx + 1));
                }
            }
            _ => {}
        }
    }
    None
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (idx, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(&s[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    if start <= s.len() {
        out.push(&s[start..]);
    }
    out
}

pub fn humanize_qmk_key(raw: &str) -> String {
    let k = raw.trim();
    match k {
        "XXXXXXX" | "KC_NO" => "·".to_string(),
        "_______" | "KC_TRNS" => "▽".to_string(),
        "KR_EN" | "KC_LNG1" => "한영".to_string(),
        "QK_BOOT" => "Boot".to_string(),
        "KC_ESC" => "Esc".to_string(),
        "KC_BSPC" => "Bsp".to_string(),
        "KC_SPC" => "Spc".to_string(),
        "KC_ENT" => "Ent".to_string(),
        "KC_TAB" => "Tab".to_string(),
        "KC_CAPS" => "Caps".to_string(),
        "KC_PSCR" => "PrtSc".to_string(),
        "KC_SCRL" => "ScrLk".to_string(),
        "KC_PAUS" => "Pause".to_string(),
        "KC_LSFT" => "Sft".to_string(),
        "KC_RSFT" => "RSft".to_string(),
        "KC_LCTL" => "Ctl".to_string(),
        "KC_RCTL" => "RCtl".to_string(),
        "KC_LALT" => "Alt".to_string(),
        "KC_RALT" => "RAlt".to_string(),
        "KC_LGUI" => "LGui".to_string(),
        "KC_RGUI" => "RGui".to_string(),
        "RSFT_T(KC_SPC)" | "RSFT_T (KC_SPC)" => "Spc/S".to_string(),
        "KC_COLN" => ":".to_string(),
        "KC_MPLY" => "Play".to_string(),
        "KC_PRINT_SCREEN" => "PrtSc".to_string(),
        "KC_QUOTE" => "'".to_string(),
        "MS_BTN4" => "MB4".to_string(),
        "MS_BTN5" => "MB5".to_string(),
        "KC_EQL" => "=".to_string(),
        "KC_MINS" | "KC_MINUS" => "-".to_string(),
        "KC_GRV" => "`".to_string(),
        "KC_LBRC" => "[".to_string(),
        "KC_RBRC" => "]".to_string(),
        "KC_LCBR" => "{".to_string(),
        "KC_RCBR" => "}".to_string(),
        "KC_LPRN" => "(".to_string(),
        "KC_RPRN" => ")".to_string(),
        "KC_LT" => "<".to_string(),
        "KC_GT" => ">".to_string(),
        "KC_EXLM" => "!".to_string(),
        "KC_QUES" => "?".to_string(),
        "KC_PIPE" => "|".to_string(),
        "KC_TILD" => "~".to_string(),
        "KC_BSLS" => "\\".to_string(),
        "KC_SCLN" => ";".to_string(),
        "KC_QUOT" => "'".to_string(),
        "KC_COMM" => ",".to_string(),
        "KC_DOT" => ".".to_string(),
        "KC_SLASH" | "KC_SLSH" => "/".to_string(),
        "KC_UP" => "↑".to_string(),
        "KC_DOWN" => "↓".to_string(),
        "KC_LEFT" => "←".to_string(),
        "KC_RIGHT" | "KC_RGHT" => "→".to_string(),
        "KC_PGUP" => "PgU".to_string(),
        "KC_PGDN" => "PgD".to_string(),
        "KC_HOME" => "Hom".to_string(),
        "KC_END" => "End".to_string(),
        "KC_DEL" => "Del".to_string(),
        "KC_INS" => "Ins".to_string(),
        "KC_MUTE" => "Mute".to_string(),
        "KC_VOLD" => "Vol-".to_string(),
        "KC_VOLU" => "Vol+".to_string(),
        "KC_MYCM" => "PC".to_string(),
        "KC_EXEC" => "Exec".to_string(),
        "MS_UP" => "M↑".to_string(),
        "MS_DOWN" => "M↓".to_string(),
        "MS_LEFT" => "M←".to_string(),
        "MS_RGHT" => "M→".to_string(),
        "MS_WHLU" => "Wh↑".to_string(),
        "MS_WHLD" => "Wh↓".to_string(),
        "MS_BTN1" => "LMB".to_string(),
        "MS_BTN2" => "RMB".to_string(),
        "MS_ACL0" => "Acl0".to_string(),
        "RM_TOGG" => "RGB".to_string(),
        "RM_NEXT" => "Mod".to_string(),
        "RM_HUEU" => "H+".to_string(),
        "RM_HUED" => "H-".to_string(),
        "RM_SATU" => "S+".to_string(),
        "RM_SATD" => "S-".to_string(),
        "RM_VALU" => "V+".to_string(),
        "RM_VALD" => "V-".to_string(),
        "S(KC_1)" => "!".to_string(),
        "S(KC_2)" => "@".to_string(),
        "S(KC_3)" => "#".to_string(),
        "S(KC_4)" => "$".to_string(),
        "S(KC_5)" => "%".to_string(),
        "S(KC_6)" => "^".to_string(),
        "S(KC_7)" => "&".to_string(),
        "S(KC_8)" => "*".to_string(),
        "S(KC_9)" => "(".to_string(),
        "S(KC_0)" => ")".to_string(),
        "S(KC_MINS)" => "_".to_string(),
        "S(KC_EQL)" => "+".to_string(),
        "S(KC_LBRC)" => "{".to_string(),
        "S(KC_RBRC)" => "}".to_string(),
        "S(KC_BSLS)" => "|".to_string(),
        "S(KC_SCLN)" => ":".to_string(),
        "S(KC_QUOT)" => "\"".to_string(),
        "S(KC_GRV)" => "~".to_string(),
        "S(KC_COMM)" => "<".to_string(),
        "S(KC_DOT)" => ">".to_string(),
        "S(KC_SLSH)" => "?".to_string(),
        "RSFT(KC_TAB)" => "Sft+Tab".to_string(),
        "RSFT_T(KC_ENT)" => "Ent/Sft".to_string(),
        "A(KC_F4)" => "Alt+F4".to_string(),
        "G(KC_UP)" => "Gui+↑".to_string(),
        "G(KC_DOWN)" => "Gui+↓".to_string(),
        "G(KC_LEFT)" => "Gui+←".to_string(),
        "G(KC_RIGHT)" => "Gui+→".to_string(),
        "G(KC_HOME)" => "Gui+Hom".to_string(),
        "G(KC_END)" => "Gui+End".to_string(),
        "G(MS_WHLU)" => "Gui+Wh↑".to_string(),
        "G(MS_WHLD)" => "Gui+Wh↓".to_string(),
        _ => {
            if let Some(inner) = k.strip_prefix("MO(").and_then(|s| s.strip_suffix(')')) {
                return format!("L{}", inner.trim());
            }
            if let Some(inner) = k.strip_prefix("LT(").and_then(|s| s.strip_suffix(')')) {
                let parts: Vec<&str> = inner.split(',').collect();
                if parts.len() == 2 {
                    return format!("{}/L{}", humanize_qmk_key(parts[1]), parts[0].trim());
                }
            }
            if let Some(rest) = k.strip_prefix("KC_") {
                return rest.to_string();
            }
            k.to_string()
        }
    }
}

fn build_via_guides(layers: &[KbdLayer], live: bool, protocol_version: u16) -> Vec<KbdGuideItem> {
    let mut guides = Vec::new();
    let mut transitions: Vec<String> = Vec::new();
    for layer in layers {
        for key in layer.keys.iter().map(|k| k.label.as_str()) {
            let entry = if let Some(inner) = key
                .strip_prefix("TO(")
                .or_else(|| key.strip_prefix("MO("))
                .or_else(|| key.strip_prefix("DF("))
                .or_else(|| key.strip_prefix("TG("))
                .or_else(|| key.strip_prefix("OSL("))
                .or_else(|| key.strip_prefix("TT("))
                .and_then(|s| s.strip_suffix(')'))
            {
                let target = inner
                    .parse::<usize>()
                    .ok()
                    .and_then(|idx| layers.iter().find(|l| l.index == idx))
                    .map(|l| l.name.clone())
                    .unwrap_or_else(|| format!("L{inner}"));
                let kind = key.split('(').next().unwrap_or("");
                Some(format!("{kind}({target})"))
            } else if key == "TL↑" || key == "TL↓" {
                Some(format!("{key} (Tri-Layer)"))
            } else {
                None
            };
            if let Some(e) = entry
                && !transitions.contains(&e)
            {
                transitions.push(e);
            }
        }
    }
    if !transitions.is_empty() {
        guides.push(KbdGuideItem {
            trigger: "레이어 전환".to_string(),
            desc: transitions.join(" · "),
        });
    }
    guides.extend(extract_layer_summary_guides(layers));
    guides.push(KbdGuideItem {
        trigger: "VIA EEPROM".to_string(),
        desc: if live {
            format!("실시간 HID 동기화 (VIA v{protocol_version})")
        } else {
            format!("이전 읽기 캐시 (VIA v{protocol_version})")
        },
    });
    guides
}

fn build_guides(
    root: &Path,
    spec: &KbdSpec,
    keymap_path: &Path,
    raw: Option<&str>,
    layers: &[KbdLayer],
) -> Vec<KbdGuideItem> {
    let mut guides = Vec::new();

    if let Some(raw_src) = raw {
        if spec.format == "vial_text" {
            if let Some(item) = extract_layer_switch_guide(layers, raw_src, false) {
                guides.push(item);
            }
            guides.extend(extract_layer_summary_guides(layers));
        } else {
            let combined = collect_qmk_sources(root, keymap_path, raw_src);
            if let Some(item) = extract_layer_switch_guide(layers, raw_src, true) {
                guides.push(item);
            }
            guides.extend(extract_layer_summary_guides(layers));
            guides.extend(extract_qmk_overrides(&combined));
            if let Some(item) = extract_qmk_combos(&combined) {
                guides.push(item);
            }
            if let Some(item) = extract_qmk_encoders(raw_src, layers) {
                guides.push(item);
            }
        }
    }

    if let Some(flash_cmd) = format_flash_guide(&spec.flash) {
        guides.push(KbdGuideItem {
            trigger: "적용 · 플래시".to_string(),
            desc: flash_cmd,
        });
    }

    guides
}

fn collect_qmk_sources(kbd_root: &Path, keymap_path: &Path, raw: &str) -> String {
    let mut combined = String::from(raw);
    let mut visited = Vec::new();
    let parent = keymap_path.parent();

    for line in raw.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("#include") else {
            continue;
        };
        let rest = rest.trim();
        let Some(inc) = rest.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
            continue;
        };
        if visited.iter().any(|v| v == inc) {
            continue;
        }
        visited.push(inc.to_string());

        let candidates = [
            parent.map(|p| p.join(inc)),
            Some(kbd_root.join("common").join(inc)),
            Some(kbd_root.join(inc)),
        ];
        for cand in candidates.into_iter().flatten() {
            if let Ok(header) = fs::read_to_string(&cand) {
                combined.push('\n');
                combined.push_str(&header);
                break;
            }
        }
    }
    combined
}

fn extract_layer_switch_guide(
    layers: &[KbdLayer],
    raw: &str,
    is_qmk: bool,
) -> Option<KbdGuideItem> {
    let enum_map = if is_qmk {
        parse_layer_enum(raw)
    } else {
        HashMap::new()
    };
    let resolve_layer_name = |token: &str| -> String {
        let t = token.trim();
        if let Some((_, name)) = enum_map.get(t) {
            return name.clone();
        }
        if let Ok(idx) = t.parse::<usize>() {
            if let Some(layer) = layers.iter().find(|l| l.index == idx) {
                return layer.name.clone();
            }
            return format!("L{idx}");
        }
        display_layer_name(t)
    };

    let cleaned = if is_qmk {
        strip_c_comments(raw)
    } else {
        raw.to_string()
    };

    let mut entries: Vec<String> = Vec::new();
    for kind in ["MO", "TO", "TG", "TT", "OSL", "LT"] {
        let needle = format!("{kind}(");
        let mut cursor = 0;
        while let Some(pos) = cleaned[cursor..].find(&needle) {
            let abs = cursor + pos;
            if abs > 0 {
                let prev = cleaned.as_bytes()[abs - 1];
                if prev.is_ascii_alphanumeric() || prev == b'_' {
                    cursor = abs + needle.len();
                    continue;
                }
            }
            let open = abs + needle.len();
            if let Some((inner, end)) = extract_balanced_parens(&cleaned[open..]) {
                let parts = split_top_level_commas(inner);
                let formatted = if kind == "LT" && parts.len() == 2 {
                    let target = resolve_layer_name(parts[0]);
                    let tap = humanize_qmk_key(parts[1]);
                    format!("{tap} 홀드 → {target}")
                } else if let Some(first) = parts.first() {
                    let target = resolve_layer_name(first);
                    let verb = match kind {
                        "MO" => "홀드",
                        "TO" => "전환",
                        "TG" => "토글",
                        "TT" => "탭/홀드",
                        "OSL" => "원샷",
                        _ => "",
                    };
                    format!("{kind}({target}) {verb}")
                } else {
                    String::new()
                };
                if !formatted.is_empty() && !entries.contains(&formatted) {
                    entries.push(formatted);
                }
                cursor = open + end;
            } else {
                cursor = abs + needle.len();
            }
        }
    }

    if entries.is_empty() {
        return None;
    }
    Some(KbdGuideItem {
        trigger: "레이어 전환".to_string(),
        desc: entries.join(" · "),
    })
}

fn extract_layer_summary_guides(layers: &[KbdLayer]) -> Vec<KbdGuideItem> {
    let mut out = Vec::new();
    for layer in layers {
        if layer.index == 0 {
            continue;
        }
        let mut tags: Vec<&'static str> = Vec::new();
        let labels = || layer.keys.iter().map(|k| k.label.as_str());
        let has_fn = labels()
            .any(|k| k.starts_with('F') && k[1..].parse::<u8>().is_ok());
        let has_num = labels()
            .filter(|k| k.len() == 1 && k.chars().all(|c| c.is_ascii_digit()))
            .count()
            >= 5;
        let has_nav = labels()
            .any(|k| matches!(k, "↑" | "↓" | "←" | "→"));
        let has_mouse = labels()
            .any(|k| matches!(k, "M↑" | "M↓" | "M←" | "M→" | "LMB" | "RMB"));
        let has_media = labels()
            .any(|k| matches!(k, "Vol+" | "Vol-" | "Play" | "Mute"));
        let has_wireless = labels().any(|k| {
            matches!(
                k,
                "BT1" | "BT2" | "BT3" | "2G4" | "USB" | "BATQ" | "HS_BATQ"
            )
        });
        let has_rgb = labels()
            .any(|k| matches!(k, "RGB" | "H+" | "H-" | "S+" | "S-" | "V+" | "V-"));
        let has_boot = labels().any(|k| k == "Boot");

        if has_fn {
            tags.push("F1~F12");
        }
        if has_num {
            tags.push("숫자패드");
        }
        if has_nav {
            tags.push("방향키");
        }
        if has_mouse {
            tags.push("마우스");
        }
        if has_media {
            tags.push("볼륨/미디어");
        }
        if has_wireless {
            tags.push("무선/배터리");
        }
        if has_rgb {
            tags.push("RGB");
        }
        if has_boot {
            tags.push("부트로더");
        }

        if !tags.is_empty() {
            out.push(KbdGuideItem {
                trigger: format!("레이어 {}", layer.name),
                desc: tags.join(" · "),
            });
        }
    }
    out
}

fn humanize_qmk_mod_expr(expr: &str) -> String {
    let e = expr.trim();
    match e {
        "MOD_MASK_SHIFT" => "Shift".to_string(),
        "MOD_MASK_CTRL" => "Ctrl".to_string(),
        "MOD_MASK_ALT" => "Alt".to_string(),
        "MOD_MASK_GUI" => "Gui".to_string(),
        _ => {
            if let Some(inner) = e.strip_prefix("MOD_BIT(").and_then(|s| s.strip_suffix(')')) {
                return match inner.trim() {
                    "KC_LSFT" => "LSft".to_string(),
                    "KC_RSFT" => "RSft".to_string(),
                    "KC_LCTL" => "LCtl".to_string(),
                    "KC_RCTL" => "RCtl".to_string(),
                    "KC_LALT" => "LAlt".to_string(),
                    "KC_RALT" => "RAlt".to_string(),
                    "KC_LGUI" => "LGui".to_string(),
                    "KC_RGUI" => "RGui".to_string(),
                    other => humanize_qmk_key(other),
                };
            }
            e.to_string()
        }
    }
}

fn extract_qmk_overrides(combined_raw: &str) -> Vec<KbdGuideItem> {
    let cleaned = strip_c_comments(combined_raw);

    // Collect active override identifiers from `key_overrides[] = { &foo, ... };`
    let mut active_names: Vec<String> = Vec::new();
    if let Some(arr_pos) = cleaned.find("key_overrides")
        && let Some(brace_rel) = cleaned[arr_pos..].find('{')
        && let Some(end_rel) = cleaned[arr_pos + brace_rel..].find('}')
    {
        let body = &cleaned[arr_pos + brace_rel + 1..arr_pos + brace_rel + end_rel];
        for item in body.split(',') {
            let name = item.trim().trim_start_matches('&').trim();
            if !name.is_empty() && name != "NULL" {
                active_names.push(name.to_string());
            }
        }
    }

    // Parse `const key_override_t <name> = ko_make_basic(mods, trigger, replacement);`
    let mut parsed: Vec<(String, String, String, String)> = Vec::new();
    let mut cursor = 0;
    while let Some(pos) = cleaned[cursor..].find("ko_make_basic(") {
        let abs = cursor + pos;
        let open = abs + "ko_make_basic(".len();
        let Some((inner, end)) = extract_balanced_parens(&cleaned[open..]) else {
            break;
        };
        let parts = split_top_level_commas(inner);
        if parts.len() >= 3 {
            // Find variable name right before `=`
            let prefix = &cleaned[..abs];
            let var_name = prefix
                .rsplit('=')
                .nth(1)
                .and_then(|lhs| lhs.split_whitespace().last())
                .unwrap_or("")
                .trim_start_matches('*')
                .to_string();
            let is_active = active_names.is_empty() || active_names.iter().any(|n| n == &var_name);
            if is_active {
                parsed.push((
                    var_name,
                    humanize_qmk_mod_expr(parts[0]),
                    humanize_qmk_key(parts[1]),
                    humanize_qmk_key(parts[2]),
                ));
            }
        }
        cursor = open + end;
    }

    if parsed.is_empty() {
        return Vec::new();
    }

    // Group by trigger key while preserving declaration order
    let mut group_order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for (_, mods, trigger, repl) in parsed {
        if !groups.contains_key(&trigger) {
            group_order.push(trigger.clone());
        }
        groups.entry(trigger).or_default().push((mods, repl));
    }

    let mut guides = Vec::new();
    let mut singles = Vec::new();
    for trigger in group_order {
        let Some(entries) = groups.remove(&trigger) else {
            continue;
        };
        if entries.len() == 1 {
            let (mods, repl) = &entries[0];
            singles.push(format!("{mods}+{trigger} → {repl}"));
        } else {
            let desc = entries
                .iter()
                .map(|(mods, repl)| format!("{mods}→{repl}"))
                .collect::<Vec<_>>()
                .join("  ");
            guides.push(KbdGuideItem {
                trigger: format!("{trigger} 키 조합"),
                desc,
            });
        }
    }

    if !singles.is_empty() {
        guides.insert(
            0,
            KbdGuideItem {
                trigger: "키 오버라이드".to_string(),
                desc: singles.join(" · "),
            },
        );
    }

    guides
}

fn resolve_custom_keycode_action(cleaned: &str, keycode: &str) -> String {
    let case_pat = format!("case {keycode}:");
    let Some(start) = cleaned.find(&case_pat) else {
        return humanize_qmk_key(keycode);
    };
    let rest = &cleaned[start + case_pat.len()..];
    let end = rest
        .find("\n        case ")
        .or_else(|| rest.find("return false;"))
        .unwrap_or(rest.len().min(600));
    let block = &rest[..end];

    let mut taps: Vec<String> = Vec::new();
    for func in ["tap_code16(", "tap_code("] {
        let mut c = 0;
        while let Some(p) = block[c..].find(func) {
            let open = c + p + func.len();
            if let Some((inner, e)) = extract_balanced_parens(&block[open..]) {
                let k = humanize_qmk_key(inner);
                if !taps.contains(&k) {
                    taps.push(k);
                }
                c = open + e;
            } else {
                break;
            }
        }
    }

    if taps.len() == 2 && (block.contains("lsft_held") || block.contains("rsft_held")) {
        format!("{} (Sft:{})", taps[1], taps[0])
    } else if !taps.is_empty() {
        taps.join("/")
    } else {
        humanize_qmk_key(keycode)
    }
}

fn extract_qmk_combos(combined_raw: &str) -> Option<KbdGuideItem> {
    let cleaned = strip_c_comments(combined_raw);

    // Parse combo arrays: `const uint16_t PROGMEM foo_combo[] = {KC_A, KC_B, COMBO_END};`
    let mut arrays: HashMap<String, Vec<String>> = HashMap::new();
    for line in cleaned.lines() {
        let l = line.trim();
        if !l.contains("[]") || !l.contains("COMBO_END") {
            continue;
        }
        let Some(eq) = l.find('=') else { continue };
        let lhs = l[..eq].trim();
        let Some(arr_name) = lhs
            .strip_suffix("[]")
            .and_then(|s| s.split_whitespace().last())
        else {
            continue;
        };
        let Some(open) = l[eq..].find('{') else {
            continue;
        };
        let Some(close) = l[eq + open..].find('}') else {
            continue;
        };
        let keys: Vec<String> = l[eq + open + 1..eq + open + close]
            .split(',')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty() && *s != "COMBO_END")
            .map(humanize_qmk_key)
            .collect();
        if !keys.is_empty() {
            arrays.insert(arr_name.to_string(), keys);
        }
    }

    // Parse `COMBO(arr_name, target)`
    let mut entries: Vec<String> = Vec::new();
    let mut cursor = 0;
    while let Some(pos) = cleaned[cursor..].find("COMBO(") {
        let abs = cursor + pos;
        let open = abs + "COMBO(".len();
        let Some((inner, end)) = extract_balanced_parens(&cleaned[open..]) else {
            break;
        };
        let parts = split_top_level_commas(inner);
        if parts.len() == 2
            && let Some(keys) = arrays.get(parts[0].trim())
        {
            let target_raw = parts[1].trim();
            let target = if target_raw.starts_with("CMB_") {
                resolve_custom_keycode_action(&cleaned, target_raw)
            } else {
                humanize_qmk_key(target_raw)
            };
            entries.push(format!("{} → {target}", keys.join("+")));
        }
        cursor = open + end;
    }

    if entries.is_empty() {
        None
    } else {
        Some(KbdGuideItem {
            trigger: "콤보".to_string(),
            desc: entries.join(" · "),
        })
    }
}

fn extract_qmk_encoders(raw: &str, layers: &[KbdLayer]) -> Option<KbdGuideItem> {
    let cleaned = strip_c_comments(raw);
    let enc_pos = cleaned.find("encoder_map")?;
    let body_start = cleaned[enc_pos..].find('{')? + enc_pos;
    let body_end = cleaned[body_start..].find("};")? + body_start;
    let body = &cleaned[body_start..body_end];
    let enum_map = parse_layer_enum(raw);

    let mut entries = Vec::new();
    let mut cursor = 0;
    while let Some(rel) = body[cursor..].find("ENCODER_CCW_CW(") {
        let abs = cursor + rel;
        let open = abs + "ENCODER_CCW_CW(".len();
        let Some((inner, end)) = extract_balanced_parens(&body[open..]) else {
            break;
        };
        let parts = split_top_level_commas(inner);
        if parts.len() == 2 {
            let ccw = humanize_qmk_key(parts[0]);
            let cw = humanize_qmk_key(parts[1]);
            if ccw != "▽" || cw != "▽" {
                let layer_label = body[..abs]
                    .rfind('[')
                    .and_then(|lb| {
                        let rb = body[lb..abs].find(']')?;
                        let tok = body[lb + 1..lb + rb].trim();
                        if let Some((_, name)) = enum_map.get(tok) {
                            return Some(name.clone());
                        }
                        if let Ok(idx) = tok.parse::<usize>()
                            && let Some(l) = layers.iter().find(|l| l.index == idx)
                        {
                            return Some(l.name.clone());
                        }
                        Some(display_layer_name(tok))
                    })
                    .unwrap_or_else(|| "Base".to_string());
                entries.push(format!("{layer_label}: {ccw}/{cw}"));
            }
        }
        cursor = open + end;
    }

    if entries.is_empty() {
        None
    } else {
        Some(KbdGuideItem {
            trigger: "엔코더".to_string(),
            desc: entries.join(" · "),
        })
    }
}

fn format_flash_guide(flash: &str) -> Option<String> {
    let trimmed = flash.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut compact = trimmed.to_owned();
    for dir in [USER_DIR, LEGACY_DIR] {
        compact = compact
            .replace(&format!("$HOME/{dir}/"), "")
            .replace(&format!("~/{dir}/"), "");
    }
    Some(compact)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_qmk_keymap_extracts_layers_and_humanizes_keys() {
        let mut keys = vec!["KC_A"; 46];
        keys[0] = "KC_ESC";
        keys[45] = "LT(2, KC_SPC)";
        let src = format!(
            "/* header */\nconst uint16_t keymaps[][MATRIX_ROWS][MATRIX_COLS] = {{\n    [_BASE] = LAYOUT_split_3x6_3_ex2(\n        {}\n    )\n}};\n",
            keys.join(", ")
        );
        let layers = parse_qmk_keymap(&src);
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].index, 0);
        assert_eq!(layers[0].keys[0].label, "Esc");
        assert_eq!(layers[0].keys[45].label, "Spc/L2");
    }

    #[test]
    fn extract_qmk_overrides_ignores_commented_entries() {
        let src = r#"
const key_override_t sft_bspc = ko_make_basic(MOD_MASK_SHIFT, KC_BSPC, KC_DEL);
const key_override_t lalt_dot = ko_make_basic(MOD_BIT(KC_LALT), KC_DOT, KC_LCBR);
// const key_override_t rctl_dot = ko_make_basic(MOD_BIT(KC_RCTL), KC_DOT, KC_RBRC);
const key_override_t ralt_dot = ko_make_basic(MOD_BIT(KC_RALT), KC_DOT, KC_RCBR);
const key_override_t *key_overrides[] = {
    &sft_bspc,
    &lalt_dot,
    // &rctl_dot,
    &ralt_dot,
};
"#;
        let guides = extract_qmk_overrides(src);
        assert_eq!(guides.len(), 2);
        assert_eq!(guides[0].trigger, "키 오버라이드");
        assert!(guides[0].desc.contains("Shift+Bsp → Del"));
        assert_eq!(guides[1].trigger, ". 키 조합");
        assert!(guides[1].desc.contains("LAlt→{"));
        assert!(guides[1].desc.contains("RAlt→}"));
        assert!(!guides[1].desc.contains("RCtl"));
    }

    #[test]
    fn extract_qmk_combos_resolves_custom_handlers() {
        let src = r#"
const uint16_t PROGMEM comm_dot_combo[] = {KC_COMM, KC_DOT, COMBO_END};
const uint16_t PROGMEM boot_combo[] = {KC_P, KC_ENT, COMBO_END};
combo_t key_combos[] = {
    COMBO(comm_dot_combo, CMB_COMM_DOT),
    COMBO(boot_combo, QK_BOOT),
};
case CMB_COMM_DOT:
    if (lsft_held || rsft_held) { tap_code16(KC_EXLM); } else { tap_code16(KC_QUES); }
    return false;
"#;
        let guide = extract_qmk_combos(src).expect("combo guide");
        assert!(
            guide.desc.contains(",+. → ? (Sft:!)"),
            "got: {}",
            guide.desc
        );
        assert!(guide.desc.contains("P+Ent → Boot"), "got: {}", guide.desc);
    }

    #[test]
    fn vial_uses_the_actual_layer_heading_and_retains_keycodes() {
        let layers = parse_vial_text("## Layer 1 — Nav\n| R0 | KC_LALT | TH_LALT |");
        assert_eq!(layers[0].name, "Nav");
        assert_eq!(layers[0].keys[0].code, "KC_LALT");
        assert_eq!(layers[0].keys[1].code, "TH_LALT");
    }

    #[test]
    fn missing_manifest_has_no_fabricated_keyboard() {
        let root = Path::new("empty");
        let data = build_keymap(root, &[], "corne", &[], |_, _| unreachable!());
        assert!(data.keyboards.is_empty());
        assert!(data.layers.is_empty() && data.guides.is_empty() && data.geometry.is_empty());
        assert_eq!(data.keymap_path, root.join(MANIFEST));
    }

    #[test]
    fn keyboard_snapshots_stay_in_state() {
        assert_eq!(active_state_path(), paths::state_path("kbd-active.json"));
        assert_eq!(
            via_hid::cache_path("gmk70"),
            paths::state_path("via-cache-gmk70.json")
        );
    }

    #[test]
    fn relative_includes_and_shared_headers_use_the_selected_tree() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("KBD");
        fs::create_dir_all(root.join("board")).unwrap();
        fs::create_dir(root.join("common")).unwrap();
        fs::write(root.join("common/shared.h"), "shared").unwrap();
        fs::write(dir.path().join("external.h"), "outside").unwrap();
        let raw = "#include \"shared.h\"\n#include \"../../external.h\"";
        let combined = collect_qmk_sources(&root, &root.join("board/keymap.c"), raw);
        assert_eq!(combined, format!("{raw}\nshared\noutside"));
    }

    #[test]
    fn configured_keyboards_load_layers_rows_and_guides_without_hardware() {
        let dir = tempfile::tempdir().unwrap();
        let qmk = dir.path().join("keymap.c");
        let vial = dir.path().join("vial.md");
        let via = dir.path().join("via.json");
        let manifest = dir.path().join("keyboards.json");
        fs::write(&qmk, "[0] = LAYOUT(KC_A, MO(1)), [1] = LAYOUT(KC_F1, KC_F2)").unwrap();
        fs::write(
            &vial,
            "## Layer 0 — Base\n| R0 | KC_B | KC_C |\n## Layer 1 — Fn\n| R0 | KC_F3 | KC_F4 |",
        )
        .unwrap();
        fs::write(
            &via,
            r#"{"layouts":{"LAYOUT":{"layout":[{"matrix":[0,0]},{"matrix":[0,1]}]}}}"#,
        )
        .unwrap();
        paths::atomic_write_json(
            &manifest,
            &serde_json::json!({
                "keyboards": [
                    {"id": "corne", "keymap": "keymap.c"},
                    {"id": "m0110", "format": "vial_text", "keymap": vial},
                    {"id": "gmk70", "via_layout": "via.json"}
                ]
            }),
        );
        let specs = load_manifest(&manifest).unwrap();
        let connected = ["m0110".to_string(), "gmk70".to_string()];
        assert_eq!(choose_active(&specs, &connected, Some("corne")), "m0110");
        assert_eq!(choose_active(&specs, &connected, Some("gmk70")), "gmk70");
        assert_eq!(choose_active(&specs, &[], Some("m0110")), "m0110");
        assert_eq!(choose_active(&specs, &[], None), "corne");

        for (id, source, first_key) in [
            ("corne", KeymapSource::Qmk, "A"),
            ("m0110", KeymapSource::Vial, "B"),
            ("gmk70", KeymapSource::ViaCache, "BT1"),
            ("gmk70", KeymapSource::ViaLive, "BT1"),
        ] {
            let data = build_keymap(dir.path(), &specs, id, &connected, |spec, layout| {
                assert_eq!(spec.id, "gmk70");
                assert_eq!(layout.layout.len(), 2);
                Some(via_hid::ViaReadResult {
                    live: source == KeymapSource::ViaLive,
                    protocol_version: 12,
                    layers: vec![vec![0x7e00, 0x5221], vec![4, 5]],
                })
            });
            assert_eq!(data.source, source);
            assert!(data.keyboards.iter().any(|k| k.active && k.id == id));
            assert_eq!(data.layers.len(), 2);
            assert_eq!(data.layers[0].index, 0);
            assert_eq!(data.layers[0].keys[0].label, first_key);
            assert_eq!(data.layers[0].rows[0].slots, [0, 1]);
            assert!(!data.guides.is_empty(), "{id} has no dynamic guides");
            if matches!(source, KeymapSource::ViaCache | KeymapSource::ViaLive) {
                assert_eq!(data.keymap_path, via_hid::cache_path(id));
                assert!(data.guides.iter().any(|g| g.trigger == "VIA EEPROM"));
            }
        }
    }

    #[test]
    #[ignore = "requires a configured GMK70 with HID access or a cached VIA snapshot"]
    fn load_gmk70_via_live_or_cached_if_configured() {
        let data = load_keyboard_keymap("gmk70");
        assert!(data.guides.iter().any(|g| g.trigger == "VIA EEPROM"));
    }

    #[test]
    #[ignore = "reads the user's keyboard configuration and may open HID devices"]
    fn load_live_kbd_keymap_has_base_layer() {
        let data = load_kbd_keymap();
        assert!(
            data.layers.iter().any(|l| l.index == 0),
            "missing base layer"
        );
        assert!(
            !data.guides.is_empty(),
            "live keymap should produce dynamic guides"
        );
    }

    #[test]
    #[ignore = "requires three configured keyboards and may open HID devices"]
    fn load_all_configured_keyboards_parses_corne_m0110_and_gmk70() {
        for id in ["corne", "m0110", "gmk70"] {
            let data = load_keyboard_keymap(id);
            assert!(data.keyboards.iter().any(|k| k.active && k.id == id));
            assert!(!data.layers.is_empty(), "{id} has no parsed layers");
            assert!(!data.guides.is_empty(), "{id} has no dynamic guides");
            assert!(!data.layers[0].rows.is_empty(), "{id} has no row layout");
            let expected_keys: usize = data.layers[0].rows.iter().map(|r| r.slots.len()).sum();
            assert!(
                data.layers[0].keys.len() >= expected_keys,
                "{id} base layer has {} keys, expected at least {expected_keys}",
                data.layers[0].keys.len()
            );
        }
    }
}
