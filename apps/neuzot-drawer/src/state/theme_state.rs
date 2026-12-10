use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use neuzot_proto::{CompSettings, COMP_SETTINGS_REL_PATH};
use crate::theme::{self, Theme, ThemeMode};
use crate::config::UiConfig;

fn comp_settings_path() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return Some(PathBuf::from(xdg).join(COMP_SETTINGS_REL_PATH));
        }
    }
    std::env::var("HOME")
        .ok()
        .map(|h| PathBuf::from(h).join(".config").join(COMP_SETTINGS_REL_PATH))
}

pub fn load_comp_settings() -> CompSettings {
    let Some(path) = comp_settings_path() else {
        return CompSettings::default();
    };
    fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<CompSettings>(&raw).ok())
        .unwrap_or_default()
}

pub fn save_comp_settings(settings: &CompSettings) {
    let Some(path) = comp_settings_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(settings) {
        let _ = fs::write(&path, json);
    }
}

pub struct ThemeState {
    pub theme: Theme,
    pub accent_override: Option<String>,
    pub system_color_scheme_dark: bool,
    pub ui_config: UiConfig,
    pub comp_settings: CompSettings,
    pub ui_config_mtime: Option<SystemTime>,
    pub colors_css_mtime: Option<SystemTime>,
    pub last_hot_reload: Instant,
}

impl ThemeState {
    pub fn new(
        theme: Theme,
        accent_override: Option<String>,
        system_color_scheme_dark: bool,
        ui_config: UiConfig,
        ui_config_mtime: Option<SystemTime>,
        colors_css_mtime: Option<SystemTime>,
        last_hot_reload: Instant,
    ) -> Self {
        let mut st = Self {
            theme,
            accent_override,
            system_color_scheme_dark,
            ui_config,
            comp_settings: load_comp_settings(),
            ui_config_mtime,
            colors_css_mtime,
            last_hot_reload,
        };
        st.apply_ui_colors_override();
        st
    }

    pub fn reload(&mut self, mode: ThemeMode) {
        self.theme = Theme::from_mode_with_accent(mode, self.accent_override.as_deref());
        self.apply_ui_colors_override();
    }

    pub fn disable_custom_colors_for_system_theme(&mut self) -> bool {
        if !self.ui_config.colors.use_custom_colors {
            return false;
        }
        self.ui_config.colors.use_custom_colors = false;
        true
    }

    pub fn apply_ui_colors_override(&mut self) {
        if self.theme.mode != ThemeMode::Default || !self.ui_config.colors.use_custom_colors {
            return;
        }
        let c = &self.ui_config.colors;
        if let Some((r, g, b, a)) = theme::parse_css_color(&c.bg_base) {
            self.theme.bg_base = theme::srgb_hex_to_linear(r, g, b, a);
        }
        if let Some((r, g, b, a)) = theme::parse_css_color(&c.bg_elevated) {
            self.theme.bg_elevated = theme::srgb_hex_to_linear(r, g, b, a);
        }
        if let Some((r, g, b, a)) = theme::parse_css_color(&c.bg_surface_high) {
            self.theme.bg_surface_high = theme::srgb_hex_to_linear(r, g, b, a);
        }
        if let Some((r, g, b, a)) = theme::parse_css_color(&c.bg_chat) {
            self.theme.bg_chat_olive = theme::srgb_hex_to_linear(r, g, b, a);
        }
        if let Some((r, g, b, a)) = theme::parse_css_color(&c.border_color) {
            self.theme.hairline_border = theme::srgb_hex_to_linear(r, g, b, a);
        }
        if let Some((r, g, b, a)) = theme::parse_css_color(&c.accent_color) {
            self.theme.accent = theme::srgb_hex_to_linear(r, g, b, a);
        }
        if let Some((r, g, b, a)) = theme::parse_css_color(&c.success_color) {
            self.theme.success = theme::srgb_hex_to_linear(r, g, b, a);
            self.theme.text_success = glyphon::Color::rgb(r, g, b);
        }
        if let Some((r, g, b, a)) = theme::parse_css_color(&c.warning_color) {
            self.theme.warning = theme::srgb_hex_to_linear(r, g, b, a);
        }
        if let Some((r, g, b, a)) = theme::parse_css_color(&c.danger_color) {
            self.theme.danger = theme::srgb_hex_to_linear(r, g, b, a);
            self.theme.text_danger = glyphon::Color::rgb(r, g, b);
        }
        if let Some((r, g, b, _)) = theme::parse_css_color(&c.text_primary) {
            self.theme.text_primary = glyphon::Color::rgb(r, g, b);
        }
        if let Some((r, g, b, _)) = theme::parse_css_color(&c.text_secondary) {
            self.theme.text_secondary = glyphon::Color::rgb(r, g, b);
        }
        if let Some((r, g, b, _)) = theme::parse_css_color(&c.text_accent) {
            self.theme.text_accent = glyphon::Color::rgb(r, g, b);
        }
    }

    pub fn should_poll_hot_reload(&mut self, now: Instant) -> bool {
        if now.duration_since(self.last_hot_reload) < Duration::from_millis(500) {
            return false;
        }
        self.last_hot_reload = now;
        true
    }

    pub fn ui_config_mtime_changed(&self, mtime: SystemTime) -> bool {
        self.ui_config_mtime != Some(mtime)
    }

    pub fn colors_css_mtime_changed(&self, mtime: SystemTime) -> bool {
        self.colors_css_mtime != Some(mtime)
    }

    pub fn apply_reloaded_ui_config(&mut self, cfg: UiConfig, mtime: SystemTime) {
        let was_custom = self.ui_config.colors.use_custom_colors;
        self.ui_config_mtime = Some(mtime);
        self.ui_config = cfg;
        if self.ui_config.colors.use_custom_colors {
            self.apply_ui_colors_override();
        } else if was_custom {
            self.reload(self.theme.mode);
        }
    }

    pub fn apply_colors_css_mtime(&mut self, mtime: SystemTime) -> bool {
        self.colors_css_mtime = Some(mtime);
        if self.theme.mode == ThemeMode::Default {
            self.reload(ThemeMode::Default);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_theme_state(mode: ThemeMode, use_custom_colors: bool) -> (ThemeState, Instant) {
        let clock = Instant::now;
        let base = clock();
        let mut ui_config = UiConfig::default();
        ui_config.colors.use_custom_colors = use_custom_colors;
        let state = ThemeState::new(
            Theme::from_mode(mode),
            None,
            true,
            ui_config,
            None,
            None,
            base,
        );
        (state, base)
    }

    #[test]
    fn should_poll_hot_reload_throttles_within_500ms() {
        let (mut state, base) = test_theme_state(ThemeMode::Default, false);
        assert!(!state.should_poll_hot_reload(base + Duration::from_millis(499)));
        assert_eq!(state.last_hot_reload, base);

        let next = base + Duration::from_millis(500);
        assert!(state.should_poll_hot_reload(next));
        assert_eq!(state.last_hot_reload, next);
    }

    #[test]
    fn disable_custom_colors_returns_true_only_when_changed() {
        let (mut state, _) = test_theme_state(ThemeMode::Default, true);
        assert!(state.disable_custom_colors_for_system_theme());
        assert!(!state.ui_config.colors.use_custom_colors);
        assert!(!state.disable_custom_colors_for_system_theme());
    }

    #[test]
    fn apply_reloaded_ui_config_updates_mtime_and_overrides_colors() {
        let (mut state, _) = test_theme_state(ThemeMode::Default, false);
        let mut cfg = UiConfig::default();
        cfg.colors.use_custom_colors = true;
        cfg.colors.accent_color = "#123456".to_string();
        let mtime = SystemTime::UNIX_EPOCH + Duration::from_secs(42);

        state.apply_reloaded_ui_config(cfg, mtime);

        assert_eq!(state.ui_config_mtime, Some(mtime));
        assert_eq!(
            state.theme.accent,
            theme::srgb_hex_to_linear(0x12, 0x34, 0x56, 1.0)
        );
    }
}
