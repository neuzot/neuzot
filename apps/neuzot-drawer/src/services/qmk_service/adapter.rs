//! Model-specific presentation. Never infer a key's input from the painted legend.
use super::{KbdLayer, PhysicalKey, QmkGeomLayout};
use crate::services::via_hid::decode_via_keycode;

pub(super) fn for_model(id: &str) -> &'static dyn KeyboardAdapter {
    match id {
        "gmk70" => &Gmk70,
        "m0110" => &M0110,
        "corne" => &Corne,
        _ => &Generic,
    }
}

pub(super) trait KeyboardAdapter {
    fn encoder(&self) -> Option<usize> {
        None
    }

    fn via_label(&self, kc: u16) -> String {
        decode_via_keycode(kc)
    }

    fn decorate(&self, _layer: &mut KbdLayer) {}

    fn geometry(
        &self,
        layout: Option<&QmkGeomLayout>,
        _json: Option<&str>,
        _map: Option<&str>,
    ) -> Vec<PhysicalKey> {
        let Some(layout) = layout else { return vec![] };
        let mut keys = vec![];
        for key in &layout.layout {
            let (Some(x), Some(y)) = (key.x, key.y) else {
                return vec![];
            };
            keys.push(PhysicalKey {
                x,
                y,
                w: key.w.max(0.5),
                h: key.h.max(0.5),
            });
        }
        let left = keys.iter().map(|k| k.x).fold(f32::INFINITY, f32::min);
        let top = keys.iter().map(|k| k.y).fold(f32::INFINITY, f32::min);
        for key in &mut keys {
            key.x -= left;
            key.y -= top;
        }
        keys
    }
}

struct Generic;
impl KeyboardAdapter for Generic {}

struct Gmk70;
impl KeyboardAdapter for Gmk70 {
    fn encoder(&self) -> Option<usize> {
        Some(0)
    }

    fn via_label(&self, kc: u16) -> String {
        match kc {
            0x7e00..=0x7e02 => format!("BT{}", kc - 0x7e00 + 1),
            0x7e03 => "2G4".into(),
            0x7e04 | 0x7e05 => "USB".into(),
            0x7e07 => "Bat".into(),
            0x7e09 => "Fn".into(),
            _ => decode_via_keycode(kc),
        }
    }

    fn decorate(&self, layer: &mut KbdLayer) {
        shared_thumb_keys(layer);
    }
}

fn shared_thumb_keys(layer: &mut KbdLayer) {
    for key in &mut layer.keys {
        match key.code.as_str() {
            "TH_LALT" => key.label = "Alt".into(),
            "TH_RALT" => key.label = "한영/Alt".into(),
            _ => {}
        }
    }
}

struct Corne;
impl KeyboardAdapter for Corne {
    fn decorate(&self, layer: &mut KbdLayer) {
        shared_thumb_keys(layer);
        // The layer number is programmable. A number pad is not a Hangul layer.
        if !matches!(layer.name.to_lowercase().as_str(), "hangul" | "한글" | "두벌식") {
            return;
        }
        for key in &mut layer.keys {
            if key.label.len() == 1
                && let Some(i) = "QWERTYUIOPASDFGHJKLZXCVBNM".find(&key.label)
                && let Some(c) = "ㅂㅈㄷㄱㅅㅛㅕㅑㅐㅔㅁㄴㅇㄹㅎㅗㅓㅏㅣㅋㅌㅊㅍㅠㅜㅡ"
                    .chars()
                    .nth(i)
            {
                key.label = c.to_string();
            }
        }
    }
}

struct M0110;
impl KeyboardAdapter for M0110 {
    fn geometry(&self, _: Option<&QmkGeomLayout>, json: Option<&str>, map: Option<&str>) -> Vec<PhysicalKey> {
        json.zip(map)
            .and_then(|(json, map)| vial_geometry(json, map))
            .unwrap_or_default()
    }
}

// Vial KLE stores alternative keys off to the side. Pack just the chosen
// variants, in the same order as the Markdown export. Unsupported ISO shapes
// fall back to the manifest rows rather than shifting every subsequent key.
fn vial_geometry(json: &str, map: &str) -> Option<Vec<PhysicalKey>> {
    let doc: serde_json::Value = serde_json::from_str(json).ok()?;
    let layouts = doc.get("layouts")?;
    let options = map
        .lines()
        .find_map(|line| line.trim().strip_prefix("- layout:"))?
        .trim()
        .trim_matches('`')
        .split_whitespace()
        .filter_map(|pair| pair.split_once('='))
        .collect::<std::collections::HashMap<_, _>>();
    let selected = layouts
        .get("labels")?
        .as_array()?
        .iter()
        .map(|label| {
            let name = label.as_str()?.to_lowercase().replace(' ', "_");
            options.get(name.as_str()).copied()
        })
        .collect::<Option<Vec<_>>>()?;
    let mut keys = Vec::new();
    for (y, row) in layouts.get("keymap")?.as_array()?.iter().enumerate() {
        let mut x = 0.;
        let mut width = 1.;
        let mut height = 1.;
        for item in row.as_array()? {
            if item.is_object() {
                width = item["w"].as_f64().unwrap_or(1.) as f32;
                height = item["h"].as_f64().unwrap_or(1.) as f32;
                continue;
            }
            let (w, h) = (width, height);
            (width, height) = (1., 1.);
            if let Some(choice) = item.as_str()?.lines().nth(3).filter(|v| !v.is_empty()) {
                let (group, option) = choice.split_once(',')?;
                if *selected.get(group.parse::<usize>().ok()?)? != option {
                    continue;
                }
            }
            if !(0.5..=16.).contains(&w) || h != 1. {
                return None;
            }
            keys.push(PhysicalKey { x, y: y as f32, w, h });
            x += w;
        }
    }
    Some(keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::qmk_service::{KbdKey, qmk_layout};

    #[test]
    fn board_quirks_never_leak_to_another_layout() {
        assert_eq!(for_model("gmk70").encoder(), Some(0));
        assert_eq!(for_model("gmk70").via_label(0x7e00), "BT1");
        assert_eq!(for_model("other").via_label(0x7e00), "0x7E00");
        assert_eq!(for_model("other").encoder(), None);
        let mut l = KbdLayer {
            index: 1,
            name: "Num".into(),
            keys: vec![KbdKey::qmk("KC_Q")],
            rows: vec![],
        };
        for_model("corne").decorate(&mut l);
        assert_eq!(l.keys[0].label, "Q");
        l.name = "Hangul".into();
        for_model("corne").decorate(&mut l);
        assert_eq!(l.keys[0].label, "ㅂ");
        assert_eq!(l.keys[0].code, "KC_Q");
    }

    #[test]
    fn hid_and_drawing_share_the_named_layout() {
        let json = r#"{"layouts":{"A":{"layout":[]},"B":{"layout":[{"x":3,"y":1,"w":2,"matrix":[1,4]}]}}}"#;
        assert!(qmk_layout(json, "").is_none());
        let layout = qmk_layout(json, "B").unwrap();
        assert_eq!(layout.layout[0].matrix, Some([1, 4]));
        let geom = Generic.geometry(Some(&layout), None, None);
        assert_eq!((geom[0].x, geom[0].w), (0., 2.));
    }

    #[test]
    fn m0110_keeps_only_selected_variants_and_physical_widths() {
        let json = r#"{"layouts":{"labels":["Split Backspace"],"keymap":[[{"w":2},"0,0\n\n\n0,0","0,0\n\n\n0,1","0,1\n\n\n0,1"],[{"w":7},"1,1"]]}}"#;
        let keys = vial_geometry(json, "- layout: `split_backspace=1`").unwrap();
        assert_eq!(keys.len(), 3);
        assert_eq!((keys[1].x, keys[2].w), (1., 7.));
        assert!(vial_geometry(json, "").is_none());
    }
}
