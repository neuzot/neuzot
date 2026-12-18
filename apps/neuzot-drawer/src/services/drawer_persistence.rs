use crate::paths;
use crate::state::drawer::{DRAWER_WIDTH, DrawerSide};
use crate::theme::ThemeMode;

#[derive(Debug, Clone, PartialEq)]
pub struct PersistedDrawerState {
    pub font_size: f32,
    pub drawer_width: u32,
    pub width_preset: u8,
    pub theme_mode: ThemeMode,
    pub accent_override: Option<String>,
    pub side: DrawerSide,
}

pub fn detect_system_font_size() -> f32 {
    if let Ok(out) = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "font-name"])
        .output()
        && out.status.success()
    {
        let s = String::from_utf8_lossy(&out.stdout);
        let cleaned = s.trim().trim_matches('\'');
        if let Some(last) = cleaned.split_whitespace().last()
            && let Ok(sz) = last.parse::<f32>()
            && sz >= 16.0
        {
            return sz.clamp(16.0, 32.0);
        }
    }

    let gtk_ini = paths::config_home().join("gtk-3.0/settings.ini");
    if let Ok(raw) = std::fs::read_to_string(gtk_ini) {
        for line in raw.lines() {
            if let Some(val) = line.trim().strip_prefix("gtk-font-name=")
                && let Some(last) = val.split_whitespace().last()
                && let Ok(sz) = last.parse::<f32>()
                && sz >= 16.0
            {
                return sz.clamp(16.0, 32.0);
            }
        }
    }

    20.0
}

pub fn load_persisted_drawer_state() -> PersistedDrawerState {
    let default_font = detect_system_font_size();
    let path = paths::rice_state_file("drawer.state");
    let Ok(raw) = std::fs::read_to_string(&path) else {
        // Use the wide preset on first launch when it fits in one third of the output.
        let wide = crate::comp_ipc::query_monitors_json().is_some_and(|data| {
            data["monitors"].as_array().is_some_and(|outputs| outputs.iter().any(|o| {
                o["active"] == true && o["width"].as_u64().is_some_and(|width| width >= 3 * 1400)
            }))
        });
        return PersistedDrawerState {
            font_size: default_font,
            drawer_width: DRAWER_WIDTH,
            width_preset: if wide { 2 } else { 0 },
            theme_mode: ThemeMode::Default,
            accent_override: None,
            side: DrawerSide::Right,
        };
    };
    parse_persisted_drawer_state(&raw, default_font)
}

pub fn parse_persisted_drawer_state(raw: &str, default_font: f32) -> PersistedDrawerState {
    let parts: Vec<&str> = raw.split_whitespace().collect();
    if parts.len() >= 3 {
        let font_size = parts[0]
            .parse::<f32>()
            .unwrap_or(default_font)
            .clamp(16.0, 32.0);
        let drawer_width = parts[1]
            .parse::<u32>()
            .unwrap_or(DRAWER_WIDTH)
            .clamp(360, 1400);
        let width_preset = parts[2].parse::<u8>().unwrap_or(0).min(2);
        let (theme_mode, accent_override) = crate::theme::saved_appearance(&parts);
        let side = parts
            .get(5)
            .map(|s| DrawerSide::from_str(s))
            .unwrap_or(DrawerSide::Right);
        return PersistedDrawerState {
            font_size,
            drawer_width,
            width_preset,
            theme_mode,
            accent_override,
            side,
        };
    }
    PersistedDrawerState {
        font_size: default_font,
        drawer_width: DRAWER_WIDTH,
        width_preset: 0,
        theme_mode: ThemeMode::Default,
        accent_override: None,
        side: DrawerSide::Right,
    }
}

pub fn format_persisted_drawer_state(state: &PersistedDrawerState) -> String {
    format!(
        "{:.2} {} {} {} {} {}\n",
        state.font_size,
        state.drawer_width,
        state.width_preset.min(2),
        state.theme_mode.as_str(),
        state.accent_override.as_deref().unwrap_or("none"),
        state.side.as_str(),
    )
}

pub fn save_persisted_drawer_state(state: &PersistedDrawerState) {
    let path = paths::rice_state_file("drawer.state");
    let content = format_persisted_drawer_state(state);
    if let Err(error) = crate::state::theme_state::write_settings(&path, content.as_bytes()) {
        eprintln!("[drawer] could not save settings: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_persisted_state_clamps_and_parses_accent() {
        let s = parse_persisted_drawer_state("22.00 600 1 basic_dark #ebdbb2", 20.0);
        assert_eq!(s.font_size, 22.0);
        assert_eq!(s.drawer_width, 600);
        assert_eq!(s.width_preset, 1);
        assert_eq!(s.theme_mode, ThemeMode::Dark);
        assert_eq!(s.accent_override.as_deref(), Some("#ebdbb2"));

        let s2 = parse_persisted_drawer_state("99.0 100 9 light none", 20.0);
        assert_eq!(s2.font_size, 32.0);
        assert_eq!(s2.drawer_width, 360);
        assert_eq!(s2.width_preset, 2);
        assert_eq!(s2.theme_mode, ThemeMode::Light);
        assert_eq!(s2.accent_override, None);
        assert_eq!(s2.side, DrawerSide::Right);

        let s3 = parse_persisted_drawer_state("22.00 600 1 basic_dark #ebdbb2 right grid", 20.0);
        assert_eq!(s3.font_size, 22.0);
        assert_eq!(s3.drawer_width, 600);
        assert_eq!(s3.theme_mode, ThemeMode::Dark);
        assert_eq!(s3.accent_override.as_deref(), Some("#ebdbb2"));
        assert_eq!(s3.side, DrawerSide::Right);
        let s4 = parse_persisted_drawer_state("22.00 600 1 basic_dark #ebdbb2 left list", 20.0);
        assert_eq!(s4.font_size, 22.0);
        assert_eq!(s4.drawer_width, 600);
        assert_eq!(s4.theme_mode, ThemeMode::Dark);
        assert_eq!(s4.accent_override.as_deref(), Some("#ebdbb2"));
        assert_eq!(s4.side, DrawerSide::Left);
    }

    #[test]
    fn format_and_parse_round_trip() {
        let original = PersistedDrawerState {
            font_size: 24.5,
            drawer_width: 520,
            width_preset: 1,
            theme_mode: ThemeMode::Light,
            accent_override: Some("#89b4fa".to_string()),
            side: DrawerSide::Left,
        };
        let formatted = format_persisted_drawer_state(&original);
        let parsed = parse_persisted_drawer_state(&formatted, 20.0);
        assert_eq!(parsed, original);
    }
}

