use serde::{Deserialize, Serialize};

pub const BUS_STORE: &str = "org.neuzot.Store";
pub const PATH_STORE: &str = "/org/neuzot/Store";

pub const BUS_TRAY: &str = "org.neuzot.Tray";
pub const PATH_TRAY: &str = "/org/neuzot/Tray";

pub const BUS_NOTIFY: &str = "org.freedesktop.Notifications";
pub const PATH_NOTIFY: &str = "/org/freedesktop/Notifications";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Space {
    pub id: i64,
    pub name: String,
    pub intent: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoreObject {
    pub id: i64,
    pub title: String,
    pub backing_path: String,
    pub mime_type: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub spaces: Vec<String>,
    pub last_used_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NotificationRecord {
    pub id: u32,
    pub timestamp_unix: u64,
    pub app_name: String,
    pub summary: String,
    pub body: String,
    pub urgency: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrayItem {
    pub bus_name: String,
    pub object_path: String,
    pub full_id: String,
}

/// Relative path under `$XDG_CONFIG_HOME` (typically `~/.config/neuzot/comp.json`).
pub const COMP_SETTINGS_REL_PATH: &str = "neuzot/comp.json";

/// Window decoration policy negotiated via `zxdg_decoration_manager_v1`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum WindowDecorationMode {
    /// Compositor-managed (borderless in tiling layouts).
    #[default]
    ServerSide,
    /// Allow clients to draw their own CSD titlebars.
    ClientSide,
    /// Honor each client's requested decoration preference.
    Auto,
}

/// Tiling layout mode shared between `neuzot-comp` and `neuzot-drawer` settings UI.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CompLayoutMode {
    #[default]
    CenterTile,
    Tile,
    Scroller,
}

/// Shared compositor appearance & layout settings (`System > Appearance`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CompSettings {
    pub decoration_mode: WindowDecorationMode,
    pub default_layout: CompLayoutMode,
    pub gap_inner: i32,
    pub gap_outer: i32,
    pub master_ratio: f32,
    pub blur_enabled: bool,
    pub blur_radius: u32,
    pub blur_passes: u32,
    pub corner_radius: u32,
    pub shadows_enabled: bool,
    pub unfocused_opacity: f32,
}

impl Default for CompSettings {
    fn default() -> Self {
        Self {
            decoration_mode: WindowDecorationMode::ServerSide,
            default_layout: CompLayoutMode::CenterTile,
            gap_inner: 8,
            gap_outer: 8,
            master_ratio: 0.52,
            blur_enabled: true,
            blur_radius: 8,
            blur_passes: 2,
            corner_radius: 12,
            shadows_enabled: true,
            unfocused_opacity: 0.86,
        }
    }
}
