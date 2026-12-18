use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use crate::config::UiConfig;
use crate::theme::{Theme, ThemeMode};
use neuzot_proto::{COMP_SETTINGS_REL_PATH, CompSettings};

fn comp_settings_path() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return Some(PathBuf::from(xdg).join(COMP_SETTINGS_REL_PATH));
    }
    std::env::var("HOME").ok().map(|h| {
        PathBuf::from(h)
            .join(".config")
            .join(COMP_SETTINGS_REL_PATH)
    })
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

/// Persist an explicit Pointer edit or leave both the old file and UI state untouched.
pub fn try_save_pointer_settings(settings: &CompSettings) -> std::io::Result<()> {
    let path = comp_settings_path().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotFound, "compositor config directory unavailable")
    })?;
    let content = serde_json::to_vec_pretty(settings).map_err(std::io::Error::other)?;
    write_settings(&path, &content)
}

pub(crate) fn write_settings(path: &std::path::Path, content: &[u8]) -> std::io::Result<()> {
    use std::io::{self, Write};
    use std::os::unix::fs::OpenOptionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);

    // Follow a linked config instead of replacing the user's link with a regular file.
    let resolved;
    let path = match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            resolved = fs::canonicalize(path)?;
            resolved.as_path()
        }
        Ok(_) => path,
        Err(error) if error.kind() == io::ErrorKind::NotFound => path,
        Err(error) => return Err(error),
    };
    let parent = path.parent().ok_or_else(|| io::Error::other("missing config parent"))?;
    fs::create_dir_all(parent)?;
    let staged = parent.join(format!(
        ".neuzot-settings-{}-{}.tmp",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed),
    ));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staged)?;
    let result = (|| {
        file.write_all(content)?;
        if let Ok(existing) = fs::metadata(path) {
            file.set_permissions(existing.permissions())?;
        }
        file.sync_all()?;
        fs::rename(&staged, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(staged);
    }
    result
}

pub struct ThemeState {
    pub theme: Theme,
    // The sidebar switch remembers the last dark style for this session.
    pub last_dark_mode: ThemeMode,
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
            last_dark_mode: ThemeMode::Dark,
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

    pub fn scheme_label(&self) -> &'static str {
        let lang = self.ui_config.language;
        if self.theme.is_light > 0.5 {
            lang.pick("밝게", "Light")
        } else {
            lang.pick("어둡게", "Dark")
        }
    }

    pub fn menu_theme_label(&self) -> String {
        let lang = self.ui_config.language;
        // The system-derived theme may be light or dark. Keep it distinct from
        // the two fixed themes when cycling through the menu.
        let suffix = if self.theme.mode == ThemeMode::Default {
            lang.pick(" (자동)", " (Auto)")
        } else {
            ""
        };
        format!("{}: {}{suffix}", lang.pick("테마", "Theme"), self.scheme_label())
    }

    pub fn opposite_mode(&self) -> ThemeMode {
        if self.theme.is_light < 0.5 {
            ThemeMode::Light
        } else if self.theme.mode == ThemeMode::Default {
            // The system-derived style can itself be light.
            ThemeMode::Dark
        } else {
            self.last_dark_mode
        }
    }

    /// A Store observation never persists settings or runs a system command.
    pub fn observe(&mut self, value: neuzot_proto::desktop::Appearance) {
        let (mode, accent) = crate::theme::shell_preference();
        if mode != ThemeMode::Default && (mode == ThemeMode::Light) != value.light {
            // A newer fixed preference was saved after the Store sampled this frame.
            return;
        }
        self.accent_override = accent;
        self.theme.apply_appearance(mode, value, &self.ui_config.colors);
    }

    pub fn reload(&mut self, mode: ThemeMode) {
        if self.theme.is_light < 0.5 {
            self.last_dark_mode = self.theme.mode;
        }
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
        self.theme.apply_colors(&self.ui_config.colors);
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
            crate::theme::srgb_hex_to_linear(0x12, 0x34, 0x56, 1.0)
        );
    }
}
