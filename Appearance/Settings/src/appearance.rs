use neuzot_config::paths;
use std::io;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum ThemeMode {
    #[default]
    #[serde(rename = "dark", alias = "default", alias = "auto")]
    Default,
    #[serde(rename = "basic_dark", alias = "basic-dark", alias = "basic")]
    Dark,
    #[serde(rename = "light")]
    Light,
}

impl ThemeMode {
    pub fn toggle(self) -> Self {
        match self {
            Self::Default => Self::Dark,
            Self::Dark => Self::Light,
            Self::Light => Self::Default,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "DARK",
            Self::Dark => "BASIC DARK",
            Self::Light => "LIGHT",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "dark",
            Self::Dark => "basic_dark",
            Self::Light => "light",
        }
    }

    pub fn parse_or_default(s: &str) -> Self {
        Self::parse(s).unwrap_or_default()
    }

    fn parse(s: &str) -> Option<Self> {
        serde_json::from_value(serde_json::Value::String(s.trim().to_ascii_lowercase())).ok()
    }
}

/// The absence of the whole group enables import from drawer.state. Within
/// the group, an absent override means inherit, even after a reset.
#[derive(Clone, Debug, Default, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct AppearanceSettings {
    pub mode: ThemeMode,
    pub accent: Option<String>,
    pub font_size: Option<f32>,
    pub icon_theme: Option<String>,
    pub icon_size: Option<f32>,
}

pub(crate) fn invalid(key: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("invalid appearance: {key}"))
}

impl AppearanceSettings {
    pub(crate) fn legacy() -> io::Result<Self> {
        match std::fs::read_to_string(paths::state_path("drawer.state")) {
            Ok(raw) => Self::from_drawer(&raw.split_whitespace().collect::<Vec<_>>()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn from_drawer(parts: &[&str]) -> io::Result<Self> {
        let mut settings = Self::default();
        if parts.len() >= 3 {
            settings.font_size = parts[0].parse::<f32>().ok()
                .filter(|v| v.is_finite()).map(|v| v.clamp(16., 32.));
        }
        if let Some(mode) = parts.get(3) {
            settings.mode = ThemeMode::parse(mode).ok_or_else(|| invalid("mode"))?;
        }
        settings.accent = parts.get(4).copied().filter(|s| *s != "none").map(str::to_owned);
        settings.validate()?;
        Ok(settings)
    }

    pub(crate) fn validate(&self) -> io::Result<()> {
        if self.accent.as_deref().is_some_and(|s| parse_hex_rgba(s).is_none()) {
            return Err(invalid("accent"));
        }
        if self.font_size.is_some_and(|v| !(16.0..=32.0).contains(&v)) {
            return Err(invalid("font_size"));
        }
        if self.icon_size.is_some_and(|v| !(12.0..=28.0).contains(&v)) {
            return Err(invalid("icon_size"));
        }
        if let Some(name) = &self.icon_theme
            && (name.trim().is_empty() || matches!(name.as_str(), "." | "..")
                || name.contains('/') || name.chars().any(char::is_control)
                || !icon_theme_available(name))
        {
            return Err(invalid("icon_theme"));
        }
        Ok(())
    }
}

pub fn parse_css_color(s: &str) -> Option<(u8, u8, u8, f32)> {
    let t = s.trim().trim_end_matches(';').trim();
    if t.starts_with('#') {
        return parse_hex_rgba(t);
    }
    let (inner, alpha) = if let Some(inner) = t.strip_prefix("rgba(") {
        (inner, true)
    } else {
        (t.strip_prefix("rgb(")?, false)
    };
    let mut parts = inner.strip_suffix(')')?.split(',').map(str::trim);
    let r = parts.next()?.parse::<u8>().ok()?;
    let g = parts.next()?.parse::<u8>().ok()?;
    let b = parts.next()?.parse::<u8>().ok()?;
    let a = if alpha { parts.next()?.parse::<f32>().ok()? } else { 1. };
    (parts.next().is_none() && (0.0..=1.0).contains(&a)).then_some((r, g, b, a))
}

pub fn parse_hex_rgba(s: &str) -> Option<(u8, u8, u8, f32)> {
    let hex = s.trim().strip_prefix('#')?;
    if !matches!(hex.len(), 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    let a = if hex.len() >= 8 {
        (u8::from_str_radix(&hex[6..8], 16).ok()? as f32) / 255.0
    } else {
        1.0
    };
    Some((r, g, b, a))
}

pub fn next_icon_theme(current: &str) -> std::io::Result<&'static str> {
    let themes = ["breeze", "breeze-dark", "Breeze_Light", "Adwaita"];
    let idx = themes
        .iter()
        .position(|t| t.eq_ignore_ascii_case(current))
        .map(|i| (i + 1) % themes.len())
        .unwrap_or(0);
    themes.into_iter().cycle().skip(idx).take(themes.len())
        .find(|name| !name.eq_ignore_ascii_case(current) && icon_theme_available(name))
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "icon_theme"))
}

fn icon_theme_available(name: &str) -> bool {
    let roots = [
        paths::data_home().join("icons"),
        paths::home_dir().join(".local/share/flatpak/exports/share/icons"),
        "/var/lib/flatpak/exports/share/icons".into(),
        "/usr/local/share/icons".into(),
        "/usr/share/icons".into(),
    ];
    roots.iter().any(|dir| dir.join(name).is_dir())
}
