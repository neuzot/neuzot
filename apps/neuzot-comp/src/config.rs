use std::{fs, path::PathBuf, time::SystemTime};

use neuzot_input::shortcuts::{self, config_root};
pub use neuzot_input::shortcuts::{keybinds_path, KeyBinding};
use neuzot_proto::{CompSettings, WindowDecorationMode, COMP_SETTINGS_REL_PATH};
use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as XdgDecoMode;
use tracing::{info, warn};

use crate::layout::LayoutConfig;

pub fn comp_settings_path() -> Option<PathBuf> {
    config_root().map(|root| root.join(COMP_SETTINGS_REL_PATH))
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

#[cfg(test)]
pub fn parse_keybinds_json(raw: &str) -> Result<Vec<KeyBinding>, String> {
    shortcuts::parse(raw, |_, _| {})
}

pub fn load_keybinds(previous: &[KeyBinding]) -> (Vec<KeyBinding>, Option<SystemTime>) {
    let Some(path) = keybinds_path() else {
        return (Vec::new(), None);
    };
    let mtime = fs::metadata(&path).and_then(|m| m.modified()).ok();
    match shortcuts::load(&path, |index, reason| {
        warn!(index, reason, "Skipping keybind");
    }) {
        Ok(bindings) => {
            info!(path = %path.display(), count = bindings.len(), "Loaded keybinds");
            (bindings, mtime)
        }
        Err(err) => {
            warn!(path = %path.display(), %err, "Cannot load keybinds.json, retaining previous bindings");
            (previous.to_vec(), mtime)
        }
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
    use crate::{ipc::IpcCommand, layout::FocusDirection};
    use neuzot_input::shortcuts::Modifier;
    use smithay::input::keyboard::Keysym;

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

        assert_eq!(parsed[0].mods, [Modifier::Super]);
        assert_eq!(parsed[0].key, Keysym::f);
        assert_eq!(parsed[0].wheel_down, None);
        assert_eq!(parsed[0].action, IpcCommand::ToggleFullscreen);
        assert_eq!(parsed[1].mods, [Modifier::Super, Modifier::Shift]);
        assert_eq!(parsed[1].key, Keysym::space);
        assert_eq!(parsed[1].wheel_down, None);
        assert_eq!(parsed[1].action, IpcCommand::ToggleFloating);
        assert_eq!(parsed[2].action, IpcCommand::FocusDir(FocusDirection::Left));
        assert_eq!(
            parsed[3].action,
            IpcCommand::Spawn("neuzot-drawer toggle".to_string())
        );
        assert_eq!(parsed[4].key, Keysym::Return);
        assert_eq!(parsed[4].action, IpcCommand::SpawnTerminal);
    }

    #[test]
    fn first_valid_assignment_wins_for_aliases_and_wheel_directions() {
        let raw = r#"{"bindings":[
            {"mods":["ctrl","logo"],"key":"Return","action":"ws 10"},
            {"mods":["mod4","control","ctrl"],"key":"Enter","action":"spawn-terminal"},
            {"mods":["ctrl","super"],"key":"Return","action":"quit"},
            {"key":"WheelUp","action":"ws prev"},
            {"key":"WheelDown","action":"ws next"}
        ]}"#;
        let keys = parse_keybinds_json(raw).unwrap();
        assert_eq!(keys.len(), 3);
        assert_eq!(keys[0].mods, [Modifier::Super, Modifier::Ctrl]);
        assert_eq!(keys[0].action, IpcCommand::SpawnTerminal);
        assert_eq!(keys[1].wheel_down, Some(false));
        assert_eq!(keys[2].wheel_down, Some(true));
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
