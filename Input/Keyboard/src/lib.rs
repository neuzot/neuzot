//! Keyboard selection, physical layouts, and firmware keymaps.

mod qmk_service;
mod via_hid;
pub mod xremap;

pub use qmk_service::{
    KbdGuideItem, KbdKey, KbdKeymapData, KbdLayer, KbdOption, KbdRow, KeymapSource, PhysicalKey,
    humanize_qmk_key, load_kbd_keymap, load_keyboard_keymap, manifest_path, parse_qmk_keymap,
    parse_vial_text, save_active_keyboard,
};

/// Keyboard manifests, layouts and shared QMK sources live in this directory.
pub fn kbd_config_dir() -> std::path::PathBuf {
    neuzot_config::paths::home_dir().join(".local/src/KBD")
}
