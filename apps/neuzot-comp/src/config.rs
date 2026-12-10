use std::{
    fs,
    path::PathBuf,
    time::SystemTime,
};

use neuzot_proto::{CompLayoutMode, CompSettings, WindowDecorationMode, COMP_SETTINGS_REL_PATH};
use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as XdgDecoMode;
use tracing::{info, warn};

use crate::layout::{LayoutConfig, LayoutMode};

pub fn comp_settings_path() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return Some(PathBuf::from(xdg).join(COMP_SETTINGS_REL_PATH));
        }
    }
    std::env::var("HOME")
        .ok()
        .map(|h| PathBuf::from(h).join(".config").join(COMP_SETTINGS_REL_PATH))
}

pub fn load_comp_settings() -> (CompSettings, Option<SystemTime>) {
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
                warn!(path = %path.display(), %err, "Invalid comp.json; falling back to defaults");
                (CompSettings::default(), mtime)
            }
        },
        Err(_) => (CompSettings::default(), None),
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

    #[test]
    fn decoration_policy_resolution() {
        assert_eq!(
            resolve_decoration_mode(WindowDecorationMode::ServerSide, Some(XdgDecoMode::ClientSide)),
            XdgDecoMode::ServerSide
        );
        assert_eq!(
            resolve_decoration_mode(WindowDecorationMode::ClientSide, Some(XdgDecoMode::ServerSide)),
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
}
