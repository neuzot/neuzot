use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct UiColors {
    pub use_custom_colors: bool,
    pub bg_base: String,
    pub bg_elevated: String,
    pub bg_surface_high: String,
    pub bg_chat: String,
    pub border_color: String,
    pub accent_color: String,
    pub success_color: String,
    pub warning_color: String,
    pub danger_color: String,
    pub text_primary: String,
    pub text_secondary: String,
    pub text_accent: String,
}

impl Default for UiColors {
    fn default() -> Self {
        Self {
            use_custom_colors: false,
            bg_base: "rgba(20, 19, 28, 0.58)".to_string(),
            bg_elevated: "rgba(232, 226, 248, 0.08)".to_string(),
            bg_surface_high: "rgba(32, 30, 44, 0.90)".to_string(),
            bg_chat: "rgba(22, 21, 30, 0.56)".to_string(),
            border_color: "rgba(232, 226, 248, 0.15)".to_string(),
            accent_color: "#D0BCFF".to_string(),
            success_color: "#81C995".to_string(),
            warning_color: "#FDD663".to_string(),
            danger_color: "#F28B82".to_string(),
            text_primary: "#E6E0E9".to_string(),
            text_secondary: "#CAC4D0".to_string(),
            text_accent: "#D0BCFF".to_string(),
        }
    }
}

pub const UI_CONFIG_SCHEMA: u32 = 1;

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct KeymapUiConfig {
    pub margin_x: f32,
    pub margin_bottom: f32,
    pub height_scale: f32,
    pub plate_pad: f32,
    pub bezel_thickness: f32,
    pub bezel_radius: f32,
    pub key_gap: f32,
    pub key_radius: f32,
    pub noise_strength: f32,
    pub layer_bar_gap: f32,
    pub layer_font_size: f32,
    pub bezel_color: String,
    pub plate_color: String,
    pub alpha_top: String,
    pub alpha_skirt: String,
    pub mod_top: String,
    pub mod_skirt: String,
    pub accent_top: String,
    pub accent_skirt: String,
    pub legend_color: String,
    pub legend_mod: String,
    pub legend_accent: String,
}

impl Default for KeymapUiConfig {
    fn default() -> Self {
        Self {
            margin_x: 50.0,
            margin_bottom: 16.0,
            height_scale: 1.5,
            plate_pad: 7.0,
            bezel_thickness: 5.0,
            bezel_radius: 9.0,
            key_gap: 2.2,
            key_radius: 4.8,
            noise_strength: 0.75,
            layer_bar_gap: 2.0,
            layer_font_size: 11.5,
            bezel_color: "#E8C4B8".to_string(),
            plate_color: "#2F2725".to_string(),
            alpha_top: "#3B3737".to_string(),
            alpha_skirt: "#282525".to_string(),
            mod_top: "#322F2F".to_string(),
            mod_skirt: "#222020".to_string(),
            accent_top: "#E8C4B8".to_string(),
            accent_skirt: "#BA9D93".to_string(),
            legend_color: "#E8C4B8".to_string(),
            legend_mod: "#DAB8AD".to_string(),
            legend_accent: "#2F2725".to_string(),
        }
    }
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct SystemUiConfig {
    pub sub_bar_h: f32,
    pub sub_body_gap: f32,
    pub sub_pad_x: f32,
    pub row_step: f32,
    pub shortcut_col_gap: f32,
    pub shortcut_row_step: f32,
}

impl Default for SystemUiConfig {
    fn default() -> Self {
        Self {
            sub_bar_h: 28.0,
            sub_body_gap: 8.0,
            sub_pad_x: 0.0,
            row_step: 36.0,
            shortcut_col_gap: 10.0,
            shortcut_row_step: 46.0,
        }
    }
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct UiConfig {
    pub schema_version: u32,
    pub inner_pad: f32,
    pub header_h: f32,
    pub title_font_size: f32,
    pub pill_font_size: f32,
    pub focus_w: f32,
    pub tabs_gap: f32,
    pub tabs_h: f32,
    pub tab_font_size: f32,
    pub body_gap: f32,
    pub input_h: f32,
    pub input_font_size: f32,
    pub input_padding: f32,
    pub input_gap: f32,
    pub input_radius: f32,
    pub send_w: f32,
    pub send_h: f32,
    pub send_font_size: f32,
    pub send_radius: f32,
    pub output_font_size: f32,
    pub output_padding: f32,
    pub feed_max_width: f32,
    pub feed_align: f32,
    pub user_bubble_ratio: f32,
    pub output_radius: f32,
    pub chat_margin_y: f32,
    pub drawer_bg_alpha: f32,
    pub chat_bg_alpha: f32,
    pub input_bg_alpha: f32,
    pub output_bg_alpha: f32,
    pub ai_hero_words: Vec<String>,
    pub ai_hero_loop_refresh: bool,
    pub colors: UiColors,
    pub keymap: KeymapUiConfig,
    pub system: SystemUiConfig,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            schema_version: UI_CONFIG_SCHEMA,
            inner_pad: 14.0,
            header_h: 30.0,
            title_font_size: 16.0,
            pill_font_size: 14.0,
            focus_w: 72.0,
            tabs_gap: 12.0,
            tabs_h: 36.0,
            tab_font_size: 14.5,
            body_gap: 14.0,
            input_h: 88.0,
            input_font_size: 13.0,
            input_padding: 14.0,
            input_gap: 8.0,
            input_radius: 14.0,
            send_w: 78.0,
            send_h: 52.0,
            send_font_size: 15.0,
            send_radius: 14.0,
            output_font_size: 12.0,
            output_padding: 14.0,
            feed_max_width: 860.0,
            feed_align: 0.99,
            user_bubble_ratio: 0.78,
            output_radius: 14.0,
            chat_margin_y: 10.0,
            drawer_bg_alpha: 0.90,
            chat_bg_alpha: 0.88,
            input_bg_alpha: 0.45,
            output_bg_alpha: 0.42,
            ai_hero_words: vec!["Welcome to the Matrix, Neo.".to_string()],
            ai_hero_loop_refresh: true,
            colors: UiColors::default(),
            keymap: KeymapUiConfig::default(),
            system: SystemUiConfig::default(),
        }
    }
}

pub fn ui_config_path() -> PathBuf {
    crate::paths::rice_config_file("ui.json")
}

pub fn save_ui_config(cfg: &UiConfig) -> Option<SystemTime> {
    let path = ui_config_path();
    // Never downgrade a file written by a newer build: we only loaded defaults
    // because its schema was too new, so saving would destroy the user's data.
    if let Ok(raw) = std::fs::read_to_string(&path)
        && let Ok(existing) = serde_json::from_str::<UiConfig>(&raw)
        && existing.schema_version > UI_CONFIG_SCHEMA
    {
        eprintln!(
            "refusing to overwrite {} (schema v{} > supported v{})",
            path.display(),
            existing.schema_version,
            UI_CONFIG_SCHEMA
        );
        return std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    }
    crate::paths::atomic_write_json(&path, cfg);
    std::fs::metadata(&path).and_then(|m| m.modified()).ok()
}

pub fn load_ui_config() -> (UiConfig, Option<SystemTime>) {
    use std::sync::OnceLock;

    let path = ui_config_path();
    let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(_) => return (UiConfig::default(), mtime),
    };
    let cfg = match serde_json::from_str::<UiConfig>(&raw) {
        Ok(cfg) if cfg.schema_version <= UI_CONFIG_SCHEMA => cfg,
        Ok(cfg) => {
            // Warn once instead of silently resetting on every hot-reload poll.
            static WARNED: OnceLock<()> = OnceLock::new();
            WARNED.get_or_init(|| {
                eprintln!(
                    "{} has schema v{} (supported v{}); using defaults until it is migrated",
                    path.display(),
                    cfg.schema_version,
                    UI_CONFIG_SCHEMA
                );
            });
            UiConfig::default()
        }
        Err(e) => {
            static WARNED: OnceLock<()> = OnceLock::new();
            WARNED.get_or_init(|| {
                eprintln!(
                    "{} is invalid JSON ({}); using defaults until it is repaired",
                    path.display(),
                    e
                );
            });
            UiConfig::default()
        }
    };
    (cfg, mtime)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_config_defaults_and_partial_json_round_trip() {
        let def = UiConfig::default();
        assert_eq!(def.schema_version, UI_CONFIG_SCHEMA);

        let partial = r#"{"header_h": 42.0, "colors": {"use_custom_colors": true}}"#;
        let parsed: UiConfig = serde_json::from_str(partial).unwrap();
        assert_eq!(parsed.header_h, 42.0);
        assert_eq!(parsed.inner_pad, def.inner_pad);
        assert!(parsed.colors.use_custom_colors);
        assert_eq!(parsed.colors.accent_color, def.colors.accent_color);
    }
}

