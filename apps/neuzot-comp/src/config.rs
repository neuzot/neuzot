use std::{fs, path::PathBuf, time::SystemTime};

use neuzot_proto::{CompLayoutMode, CompSettings, WindowDecorationMode, COMP_SETTINGS_REL_PATH};
use smithay::{
    input::keyboard::{xkb, Keysym, ModifiersState},
    reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as XdgDecoMode,
};
use tracing::{info, warn};

use crate::{
    ipc::{parse_ipc_command, IpcCommand},
    layout::{LayoutConfig, LayoutMode},
};

pub const KEYBINDS_REL_PATH: &str = "neuzot/keybinds.json";

fn config_root() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return Some(PathBuf::from(xdg));
        }
    }
    std::env::var("HOME")
        .ok()
        .map(|h| PathBuf::from(h).join(".config"))
}

pub fn comp_settings_path() -> Option<PathBuf> {
    config_root().map(|root| root.join(COMP_SETTINGS_REL_PATH))
}

pub fn keybinds_path() -> Option<PathBuf> {
    config_root().map(|root| root.join(KEYBINDS_REL_PATH))
}

pub fn load_comp_settings(previous: Option<&CompSettings>) -> (CompSettings, Option<SystemTime>) {
    let Some(path) = comp_settings_path() else {
        return (CompSettings::default(), None);
    };
    let mtime = fs::metadata(&path).and_then(|m| m.modified()).ok();
    match fs::read_to_string(&path) {
        Ok(raw) => match serde_json::from_str::<CompSettings>(&raw) {
            Ok(cfg) => {
                info!(path = %path.display(), deco = ?cfg.decoration_mode, "Loaded comp settings");
                (cfg, mtime)
            }
            Err(err) => {
                warn!(path = %path.display(), %err, "Invalid comp.json; retaining previous settings");
                (previous.cloned().unwrap_or_default(), mtime)
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (CompSettings::default(), None),
        Err(_) => (previous.cloned().unwrap_or_default(), mtime),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyMods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub logo: bool,
}

impl KeyMods {
    pub fn matches(&self, mods: &ModifiersState) -> bool {
        self.ctrl == mods.ctrl
            && self.alt == mods.alt
            && self.shift == mods.shift
            && self.logo == mods.logo
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyBinding {
    pub mods: KeyMods,
    pub key: Keysym,
    pub wheel_down: Option<bool>,
    pub action: IpcCommand,
}

pub fn parse_key_name(name: &str) -> Option<Keysym> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return None;
    }

    let alias = match trimmed.to_ascii_lowercase().as_str() {
        "enter" | "return" => Some(Keysym::Return),
        "esc" | "escape" => Some(Keysym::Escape),
        "space" => Some(Keysym::space),
        "tab" => Some(Keysym::Tab),
        "backspace" => Some(Keysym::BackSpace),
        "delete" | "del" => Some(Keysym::Delete),
        "left" => Some(Keysym::Left),
        "right" => Some(Keysym::Right),
        "up" => Some(Keysym::Up),
        "down" => Some(Keysym::Down),
        _ => None,
    };
    if alias.is_some() {
        return alias;
    }

    let exact = xkb::keysym_from_name(trimmed, xkb::KEYSYM_NO_FLAGS);
    if exact != Keysym::NoSymbol {
        return Some(exact);
    }

    let ci = xkb::keysym_from_name(trimmed, xkb::KEYSYM_CASE_INSENSITIVE);
    if ci != Keysym::NoSymbol {
        return Some(ci);
    }

    None
}

pub fn parse_keybinds_json(raw: &str) -> Result<Vec<KeyBinding>, String> {
    let root: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("invalid keybinds json: {e}"))?;
    let Some(arr) = root.get("bindings").and_then(|v| v.as_array()) else {
        return Err("keybinds.json missing \"bindings\" array".to_string());
    };

    let mut bindings = Vec::new();
    'binding: for (idx, item) in arr.iter().enumerate() {
        let mut mods = KeyMods::default();
        if let Some(raw_mods) = item.get("mods") {
            let Some(mod_arr) = raw_mods.as_array() else {
                warn!(index = idx, "Invalid modifier list");
                continue;
            };
            for m in mod_arr {
                match m
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "super" | "logo" | "mod4" | "meta" => mods.logo = true,
                    "ctrl" | "control" => mods.ctrl = true,
                    "alt" | "mod1" => mods.alt = true,
                    "shift" => mods.shift = true,
                    other => {
                        warn!(
                            index = idx,
                            modifier = other,
                            "Skipping invalid key combination"
                        );
                        continue 'binding;
                    }
                }
            }
        }

        let Some(key_str) = item.get("key").and_then(|v| v.as_str()) else {
            warn!(index = idx, "Skipping keybind missing \"key\"");
            continue;
        };
        let wheel_down = match key_str {
            "WheelUp" => Some(false),
            "WheelDown" => Some(true),
            _ => None,
        };
        let Some(key) = wheel_down
            .map(|_| Keysym::NoSymbol)
            .or_else(|| parse_key_name(key_str))
        else {
            warn!(
                index = idx,
                key = key_str,
                "Skipping keybind with unknown key"
            );
            continue;
        };

        let Some(action_str) = item.get("action").and_then(|v| v.as_str()) else {
            warn!(index = idx, "Skipping keybind missing \"action\"");
            continue;
        };
        let action = match parse_ipc_command(action_str) {
            Ok(cmd) => cmd,
            Err(err) => {
                warn!(index = idx, action = action_str, %err, "Skipping keybind with invalid action");
                continue;
            }
        };

        bindings.push(KeyBinding {
            mods,
            key,
            wheel_down,
            action,
        });
    }

    Ok(bindings)
}

pub fn load_keybinds(previous: &[KeyBinding]) -> (Vec<KeyBinding>, Option<SystemTime>) {
    let Some(path) = keybinds_path() else {
        return (Vec::new(), None);
    };
    let mtime = fs::metadata(&path).and_then(|m| m.modified()).ok();
    match fs::read_to_string(&path) {
        Ok(raw) => match parse_keybinds_json(&raw) {
            Ok(bindings) => {
                info!(path = %path.display(), count = bindings.len(), "Loaded keybinds");
                (bindings, mtime)
            }
            Err(err) => {
                warn!(path = %path.display(), %err, "Invalid keybinds.json; retaining previous bindings");
                (previous.to_vec(), mtime)
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vec::new(), None),
        Err(_) => (previous.to_vec(), mtime),
    }
}

pub fn resolve_decoration_mode(
    policy: WindowDecorationMode,
    client_requested: Option<XdgDecoMode>,
) -> XdgDecoMode {
    match policy {
        WindowDecorationMode::ServerSide => XdgDecoMode::ServerSide,
        WindowDecorationMode::ClientSide => XdgDecoMode::ClientSide,
        WindowDecorationMode::Auto => client_requested.unwrap_or(XdgDecoMode::ServerSide),
    }
}

pub fn to_layout_mode(mode: CompLayoutMode) -> LayoutMode {
    match mode {
        CompLayoutMode::Floating => LayoutMode::Floating,
        CompLayoutMode::CenterTile => LayoutMode::CenterTile,
        CompLayoutMode::Tile => LayoutMode::Tile,
        CompLayoutMode::Scroller => LayoutMode::Scroller,
    }
}

pub fn to_layout_config(settings: &CompSettings) -> LayoutConfig {
    LayoutConfig {
        gap_inner: settings.gap_inner.clamp(0, 64),
        gap_outer: settings.gap_outer.clamp(0, 64),
        master_ratio: settings.master_ratio.clamp(0.25, 0.8),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::FocusDirection;

    #[test]
    fn decoration_policy_resolution() {
        assert_eq!(
            resolve_decoration_mode(
                WindowDecorationMode::ServerSide,
                Some(XdgDecoMode::ClientSide)
            ),
            XdgDecoMode::ServerSide
        );
        assert_eq!(
            resolve_decoration_mode(
                WindowDecorationMode::ClientSide,
                Some(XdgDecoMode::ServerSide)
            ),
            XdgDecoMode::ClientSide
        );
        assert_eq!(
            resolve_decoration_mode(WindowDecorationMode::Auto, Some(XdgDecoMode::ClientSide)),
            XdgDecoMode::ClientSide
        );
        assert_eq!(
            resolve_decoration_mode(WindowDecorationMode::Auto, None),
            XdgDecoMode::ServerSide
        );
    }

    #[test]
    fn browser_action_is_available_as_a_keyboard_binding() {
        let raw = r#"{"bindings":[{"mods":["super"],"key":"t","action":"browser focused open-tab"}]}"#;
        let keys = parse_keybinds_json(raw).unwrap();
        assert_eq!(keys[0].action, IpcCommand::Browser(None, neuzot_proto::browser::BrowserCommand::OpenTab));
    }

    #[test]
    fn parses_keybinds_json_cleanly() {
        let raw = r#"{
            "bindings": [
                { "mods": ["super"], "key": "f", "action": "toggle-fullscreen" },
                { "mods": ["logo", "shift"], "key": "space", "action": "toggle-floating" },
                { "mods": ["super", "alt"], "key": "left", "action": "focus-dir left" },
                { "mods": ["super"], "key": "d", "action": "spawn neuzot-drawer toggle" },
                { "mods": ["ctrl"], "key": "Return", "action": "spawn-terminal" },
                { "mods": ["super"], "key": "x", "action": "invalid-action" }
            ]
        }"#;

        let parsed = parse_keybinds_json(raw).expect("valid json");
        assert_eq!(parsed.len(), 5);

        assert_eq!(
            parsed[0],
            KeyBinding {
                mods: KeyMods {
                    logo: true,
                    ..Default::default()
                },
                wheel_down: None,
                key: Keysym::f,
                action: IpcCommand::ToggleFullscreen,
            }
        );
        assert_eq!(
            parsed[1],
            KeyBinding {
                mods: KeyMods {
                    logo: true,
                    shift: true,
                    ..Default::default()
                },
                wheel_down: None,
                key: Keysym::space,
                action: IpcCommand::ToggleFloating,
            }
        );
        assert_eq!(parsed[2].action, IpcCommand::FocusDir(FocusDirection::Left));
        assert_eq!(
            parsed[3].action,
            IpcCommand::Spawn("neuzot-drawer toggle".to_string())
        );
        assert_eq!(parsed[4].key, Keysym::Return);
        assert_eq!(parsed[4].action, IpcCommand::SpawnTerminal);
    }

    #[test]
    fn invalid_modifiers_cannot_become_plain_letter_shortcuts() {
        let raw = r#"{"bindings":[{"mods":["supr"],"key":"q","action":"close"},{"mods":"super","key":"t","action":"spawn-terminal"},{"mods":[null],"key":"e","action":"quit"}]}"#;
        assert!(parse_keybinds_json(raw).unwrap().is_empty());
    }

    #[test]
    fn rejects_malformed_keybinds_json() {
        assert!(parse_keybinds_json("not json").is_err());
        assert!(parse_keybinds_json("{}").is_err());
    }
}

#[cfg(test)]
mod pointer_config_tests {
    use super::*;

    #[test]
    fn old_settings_keep_device_defaults_and_invalid_speed_is_rejected() {
        let old: CompSettings = serde_json::from_str(r#"{"gap_inner":7}"#).unwrap();
        assert_eq!(old.gap_inner, 7);
        assert_eq!(old.pointer, neuzot_proto::PointerSettings::default());
        let current: CompSettings = serde_json::from_str(
            r#"{"pointer":{"mouse_speed":-100,"touchpad_speed":100,"touchpad_tap":false}}"#,
        ).unwrap();
        assert_eq!(current.pointer.mouse_speed.unwrap().normalized(), -1.0);
        assert_eq!(current.pointer.touchpad_speed.unwrap().normalized(), 1.0);
        assert_eq!(current.pointer.touchpad_tap, Some(false));
        assert!(serde_json::from_str::<CompSettings>(r#"{"pointer":{"mouse_speed":101}}"#).is_err());
        assert!(serde_json::from_str::<CompSettings>(r#"{"pointer":{"touchpad_speed":-101}}"#).is_err());
        assert_eq!(serde_json::from_value::<CompSettings>(serde_json::to_value(&current).unwrap()).unwrap(), current);
    }
}
