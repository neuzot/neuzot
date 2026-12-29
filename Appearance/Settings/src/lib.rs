//! Owns the ui.json schema and edits. Hosts apply accepted values to their
//! renderer and mirror selected changes to the desktop after a successful save.
mod appearance;
mod document;
mod edit;
mod fields;
mod schema;
mod sections;

pub use appearance::{
    AppearanceSettings, ThemeMode, next_icon_theme, parse_css_color, parse_hex_rgba,
};
pub use document::{
    load_ui_config, read_ui_config, save_ui_changes, save_ui_config, ui_config_path, update_ui_config,
};
pub use edit::AppearanceEdit;
pub use fields::{UiColorField, UiNumField, UiNumUnit};
pub use schema::{KeymapUiConfig, SystemUiConfig, UI_CONFIG_SCHEMA, UiColors, UiConfig};
pub use sections::{AppearanceControl, AppearanceSection};
