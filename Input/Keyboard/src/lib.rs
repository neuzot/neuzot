//! Keyboard selection, physical layouts, and firmware keymaps.

mod manifest;
mod qmk_service;
mod settings;
mod via_hid;
pub mod xremap;

pub use manifest::{kbd_config_dir, manifest_path};
pub use qmk_service::{
    KbdGuideItem, KbdKey, KbdKeymapData, KbdLayer, KbdOption, KbdRow, KeymapSource, PhysicalKey,
    humanize_qmk_key, load_kbd_keymap, load_keyboard_keymap, parse_qmk_keymap, parse_vial_text,
    select_keyboard,
};
pub use settings::settings_cli;
