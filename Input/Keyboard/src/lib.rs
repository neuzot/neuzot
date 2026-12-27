//! Keyboard selection, physical layouts, and firmware keymaps.

mod qmk_service;
mod settings;
mod via_hid;
pub mod xremap;

pub use qmk_service::{
    KbdGuideItem, KbdKey, KbdKeymapData, KbdLayer, KbdOption, KbdRow, KeymapSource, PhysicalKey,
    humanize_qmk_key, load_kbd_keymap, load_keyboard_keymap, parse_qmk_keymap, parse_vial_text,
    save_active_keyboard,
};
pub use settings::settings_cli;

use std::path::{Path, PathBuf};

const USER_DIR: &str = "Config/Input/Keyboard/KBD";
const LEGACY_DIR: &str = ".local/src/KBD";
const MANIFEST: &str = "keyboards.json";

/// Choose the whole tree together. A partially staged directory without its
/// manifest must not shadow the working keymaps, shared headers or remaps.
fn keyboard_root(home: &Path) -> PathBuf {
    let user = home.join(USER_DIR);
    if user.join(MANIFEST).is_file() {
        user
    } else {
        home.join(LEGACY_DIR)
    }
}

/// Keyboard manifests, layouts, shared QMK sources and xremap rules.
pub fn kbd_config_dir() -> PathBuf {
    keyboard_root(&neuzot_config::paths::home_dir())
}

pub fn manifest_path() -> PathBuf {
    kbd_config_dir().join(MANIFEST)
}
