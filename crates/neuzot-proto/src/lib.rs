pub mod browser;
pub mod command;
pub mod desktop;
pub mod drawer;
use serde::{Deserialize, Serialize};

pub const BUS_STORE: &str = "org.neuzot.Store";
pub const PATH_STORE: &str = "/org/neuzot/Store";

/// User-session clipboard API. Binary payloads travel over D-Bus file descriptors;
/// these shared types describe only the metadata returned by the API.
pub const BUS_CLIPBOARD: &str = "org.neuzot.Clipboard";
pub const PATH_CLIPBOARD: &str = "/org/neuzot/Clipboard";
pub const IFACE_CLIPBOARD: &str = "org.neuzot.Clipboard";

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

/// One advertised clipboard format and the byte length of its payload.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClipboardFormatInfo {
    pub mime_type: String,
    pub size_bytes: u64,
}

/// Metadata for the current regular clipboard selection.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClipboardSnapshot {
    /// Increments whenever the current selection is set, cleared, or restored.
    pub revision: u64,
    pub formats: Vec<ClipboardFormatInfo>,
}

/// Notification metadata for a current clipboard change shared across sessions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClipboardChanged {
    pub snapshot: ClipboardSnapshot,
    /// Opaque registered session token that imported the selection; `None` for
    /// changes initiated through the application-facing `SetCurrent` method.
    pub origin_session_id: Option<String>,
}

/// A persisted clipboard-history item. Payload bytes are read separately by MIME type.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClipboardHistoryEntry {
    pub id: u64,
    pub preview: String,
    pub pinned: bool,
    pub copied_at: i64,
    pub formats: Vec<ClipboardFormatInfo>,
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
    Floating,
    CenterTile,
    Tile,
    Scroller,
}

/// Signed UI steps corresponding to libinput's normalized -1.0..=1.0.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(try_from = "i8", into = "i8")]
pub struct PointerSpeed(i8);

impl TryFrom<i8> for PointerSpeed {
    type Error = &'static str;

    fn try_from(value: i8) -> Result<Self, Self::Error> {
        if (-100..=100).contains(&value) {
            Ok(Self(value))
        } else {
            Err("pointer speed must be between -100 and 100")
        }
    }
}

impl From<PointerSpeed> for i8 {
    fn from(speed: PointerSpeed) -> Self {
        speed.0
    }
}

impl PointerSpeed {
    pub fn step(current: Option<Self>, increase: bool) -> Self {
        let value = current.map_or(0, |speed| speed.0);
        Self((value + if increase { 10 } else { -10 }).clamp(-100, 100))
    }

    pub fn normalized(self) -> f64 {
        f64::from(self.0) / 100.0
    }
}

/// None keeps the device's own libinput default, not a guessed generic value.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct PointerSettings {
    pub mouse_speed: Option<PointerSpeed>,
    pub touchpad_speed: Option<PointerSpeed>,
    pub touchpad_tap: Option<bool>,
    pub touchpad_natural_scroll: Option<bool>,
}

/// Read-only capability summary. Do not expose device identity or input data.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct PointerCapabilities {
    pub native: bool,
    pub mouse_speed: bool,
    pub touchpad_speed: bool,
    pub touchpad_tap: bool,
    pub touchpad_natural_scroll: bool,
}

/// Shared compositor appearance, layout and pointing device preferences.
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
    pub pointer: PointerSettings,
}

impl Default for CompSettings {
    fn default() -> Self {
        Self {
            decoration_mode: WindowDecorationMode::ServerSide,
            default_layout: CompLayoutMode::Floating,
            gap_inner: 8,
            gap_outer: 8,
            master_ratio: 0.52,
            blur_enabled: true,
            blur_radius: 8,
            blur_passes: 2,
            corner_radius: 12,
            shadows_enabled: true,
            unfocused_opacity: 0.86,
            pointer: PointerSettings::default(),
        }
    }
}

#[cfg(test)]
mod pointer_tests {
    use super::*;

    #[test]
    fn pointer_speed_is_checked_and_steps_clamp_at_the_edge() {
        let low = PointerSpeed::try_from(-100).unwrap();
        let high = PointerSpeed::try_from(100).unwrap();
        assert_eq!(low.normalized(), -1.0);
        assert_eq!(high.normalized(), 1.0);
        assert!(PointerSpeed::try_from(101).is_err());
        assert!(PointerSpeed::try_from(-101).is_err());
        assert_eq!(PointerSpeed::step(Some(low), false), low);
        assert_eq!(PointerSpeed::step(Some(high), true), high);
        assert_eq!(PointerSettings::default().mouse_speed, None);
    }
}
