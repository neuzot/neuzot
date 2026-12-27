//! The CLI and keyboard loader resolve the same files without opening HID devices.
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};

pub(super) const USER_DIR: &str = "Config/Input/Keyboard/KBD";
pub(super) const LEGACY_DIR: &str = ".local/src/KBD";
pub(super) const MANIFEST: &str = "keyboards.json";

/// Switch the entire tree only when its manifest is present. Independent
/// xremap rules have their own selection policy in xremap.rs.
pub(super) fn keyboard_root(home: &Path) -> PathBuf {
    let user = home.join(USER_DIR);
    if user.join(MANIFEST).is_file() {
        user
    } else {
        home.join(LEGACY_DIR)
    }
}

pub fn kbd_config_dir() -> PathBuf {
    keyboard_root(&neuzot_config::paths::home_dir())
}

pub fn manifest_path() -> PathBuf {
    kbd_config_dir().join(MANIFEST)
}

#[derive(Deserialize)]
struct Manifest {
    #[serde(default)]
    keyboards: Vec<KbdSpec>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct KbdSpec {
    pub id: String,
    pub name: String,
    vendor: String,
    product: String,
    pub format: String,
    pub keymap: Option<PathBuf>,
    pub via_layout: Option<PathBuf>,
    pub layout_json: Option<PathBuf>,
    pub layout_name: String,
    pub split_gap: f32,
    pub flash: String,
    pub rows: Vec<RowSpec>,
    pub layer_names: Vec<String>,
}

#[derive(Deserialize)]
pub(super) struct RowSpec {
    #[serde(default)]
    pub keys: usize,
    #[serde(default)]
    pub split_after: Option<usize>,
    #[serde(default = "one_slot")]
    pub gap_slots: usize,
    #[serde(default)]
    pub indent: usize,
}

fn one_slot() -> usize {
    1
}

impl KbdSpec {
    pub fn usb_id(&self) -> Option<(u16, u16)> {
        usb_id(&self.vendor, &self.product)
    }
}

pub(super) fn usb_id(vendor: &str, product: &str) -> Option<(u16, u16)> {
    let hex = |raw: &str| u16::from_str_radix(raw.trim().trim_start_matches("0x"), 16).ok();
    Some((hex(vendor)?, hex(product)?))
}

pub(super) fn load_manifest(path: &Path) -> Result<Vec<KbdSpec>, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    // A serde error can contain a private command or mapping.
    let mut manifest: Manifest = serde_json::from_str(&raw).map_err(|e| {
        format!("{}: invalid manifest at {}:{}", path.display(), e.line(), e.column())
    })?;
    let root = path.parent().unwrap_or(Path::new(""));
    for board in &mut manifest.keyboards {
        for field in [&mut board.keymap, &mut board.layout_json, &mut board.via_layout] {
            *field = field
                .take()
                .filter(|p| !p.as_os_str().is_empty())
                .map(|p| root.join(p));
        }
    }
    Ok(manifest.keyboards)
}
