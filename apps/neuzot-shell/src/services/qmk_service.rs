use std::fs;
use std::path::PathBuf;

use crate::paths;

#[derive(Debug, Clone)]
pub struct KbdLayer {
    pub index: usize,
    pub name: String,
    pub keys: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct KbdKeymapData {
    pub source: String,
    pub layers: Vec<KbdLayer>,
}

fn resolve_kbd_file(rel: &str) -> Option<PathBuf> {
    let candidates = [
        paths::kbd_config_dir().join(rel),
        paths::home_dir().join(".config/KBD").join(rel),
    ];
    candidates.into_iter().find(|p| p.exists())
}

pub fn resolve_qmk_keymap_path() -> Option<PathBuf> {
    resolve_kbd_file("crkbd/keymap.c")
}

pub fn load_kbd_keymap() -> KbdKeymapData {
    let qmk_path = resolve_qmk_keymap_path();
    let layers = qmk_path
        .as_ref()
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|raw| parse_qmk_keymap(&raw))
        .unwrap_or_default();

    KbdKeymapData {
        source: "QMK · Corne v4".to_string(),
        layers,
    }
}

fn layer_display_name(idx: usize) -> &'static str {
    match idx {
        0 => "Base",
        1 => "Nav",
        2 => "Num",
        _ => "Layer",
    }
}

fn parse_layer_token(token: &str) -> Option<(usize, String)> {
    let t = token.trim();
    if let Ok(idx) = t.parse::<usize>() {
        return Some((idx, layer_display_name(idx).to_string()));
    }
    match t {
        "_BASE" => Some((0, "Base".to_string())),
        "_NAV" => Some((1, "Nav".to_string())),
        "_NUM" => Some((2, "Num".to_string())),
        _ => None,
    }
}

pub fn parse_qmk_keymap(raw: &str) -> Vec<KbdLayer> {
    let cleaned_file = strip_c_comments(raw);
    let raw = cleaned_file.as_str();
    let mut layers = Vec::new();
    let bytes = raw.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] == b'[' {
            let start_num = i + 1;
            if let Some(rel_end) = raw[start_num..].find(']') {
                let num_str = raw[start_num..start_num + rel_end].trim();
                if let Some((layer_idx, layer_name)) = parse_layer_token(num_str) {
                    let after = raw[start_num + rel_end + 1..].trim_start();
                    if let Some(after_eq) = after.strip_prefix('=') {
                        let after_eq = after_eq.trim_start();
                        if after_eq.starts_with("LAYOUT_split_3x6_3_ex2") {
                            if let Some(open_rel) = after_eq.find('(') {
                                let body_start = raw.len() - after_eq.len() + open_rel + 1;
                                if let Some((keys_raw, consumed)) =
                                    extract_balanced_parens(&raw[body_start..])
                                {
                                    let tokens = split_top_level_commas(keys_raw);
                                    let raw_keys = tokens
                                        .iter()
                                        .map(|tok| tok.trim().to_string())
                                        .filter(|tok| !tok.is_empty())
                                        .collect::<Vec<_>>();
                                    let keys = raw_keys
                                        .iter()
                                        .map(|tok| humanize_qmk_key(tok))
                                        .collect::<Vec<_>>();
                                    if keys.len() == 46 {
                                        layers.push(KbdLayer {
                                            index: layer_idx,
                                            name: layer_name,
                                            keys,
                                        });
                                    }
                                    i = body_start + consumed;
                                    continue;
                                }
                            }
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
        "TG(1)" => "한영T".to_string(),
        "QK_BOOT" => "Boot".to_string(),
        "KC_ESC" => "Esc".to_string(),
        "KC_BSPC" => "Bsp".to_string(),
        "KC_SPC" => "Spc".to_string(),
        "KC_ENT" => "Ent".to_string(),
        "KC_TAB" => "Tab".to_string(),
        "KC_CAPS" => "Caps".to_string(),
        "KC_PSCR" => "PrtSc".to_string(),
        "KC_LSFT" => "Sft".to_string(),
        "KC_RSFT" => "RSft".to_string(),
        "KC_LCTL" => "Ctl".to_string(),
        "KC_RCTL" => "RCtl".to_string(),
        "KC_LALT" => "Alt".to_string(),
        "KC_RALT" => "RAlt".to_string(),
        "KC_LGUI" => "LGui".to_string(),
        "KC_RGUI" => "RGui".to_string(),
        "TH_LALT" => "Alt".to_string(),
        "TH_RALT" => "한영/Alt".to_string(),
        "RSFT_T(KC_SPC)" | "RSFT_T (KC_SPC)" => "Spc/S".to_string(),
        "KC_COLN" => ":".to_string(),
        "KC_MPLY" => "Play".to_string(),
        "KC_PRINT_SCREEN" => "PrtSc".to_string(),
        "KC_QUOTE" => "'".to_string(),
        "MS_BTN4" => "MB4".to_string(),
        "MS_BTN5" => "MB5".to_string(),
        "KC_EQL" => "=".to_string(),
        "KC_MINS" => "-".to_string(),
        "KC_GRV" => "`".to_string(),
        "KC_LBRC" => "[".to_string(),
        "KC_RBRC" => "]".to_string(),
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
        "RSFT(KC_TAB)" => "S-Tab".to_string(),
        "RSFT_T(KC_ENT)" => "Ent/S".to_string(),
        "A(KC_F4)" => "A+F4".to_string(),
        "G(KC_UP)" => "S+↑".to_string(),
        "G(KC_DOWN)" => "S+↓".to_string(),
        "G(KC_LEFT)" => "S+←".to_string(),
        "G(KC_RIGHT)" => "S+→".to_string(),
        "G(KC_HOME)" => "S+Hom".to_string(),
        "G(KC_END)" => "S+End".to_string(),
        "G(MS_WHLU)" => "S+Wh↑".to_string(),
        "G(MS_WHLD)" => "S+Wh↓".to_string(),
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
        assert_eq!(layers[0].keys[0], "Esc");
        assert_eq!(layers[0].keys[45], "Spc/L2");
    }

    #[test]
    fn load_live_kbd_keymap_has_base_layer() {
        let data = load_kbd_keymap();
        assert!(data.layers.iter().any(|l| l.index == 0), "missing base layer");
    }
}
