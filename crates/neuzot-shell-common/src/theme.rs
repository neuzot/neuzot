use glyphon::Color as TextColor;
use neuzot_proto::desktop::Appearance;

pub const ACCENT_PRESETS: [(&str, u8, u8, u8); 5] = [
    ("#9ab392", 0x9A, 0xB3, 0x92), // Olive
    ("#e4e4e4", 0xE4, 0xE4, 0xE4), // Silver
    ("#d97736", 0xD9, 0x77, 0x36), // Amber
    ("#d4a373", 0xD4, 0xA3, 0x73), // Sand
    ("#ebdbb2", 0xEB, 0xDB, 0xB2), // Cream
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Default,
    Dark,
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
        match s.trim().to_ascii_lowercase().as_str() {
            "basic_dark" | "basic-dark" | "basic" => Self::Dark,
            "light" => Self::Light,
            _ => Self::Default,
        }
    }
}

/// 시스템 설정(gsettings / GTK settings.ini)에서 다크/라이트 모드를 승계합니다.
pub fn detect_system_theme_mode() -> ThemeMode {
    if let Ok(out) = std::process::Command::new("timeout")
        .args([
            "-k",
            "0.1s",
            "0.5s",
            "gsettings",
            "get",
            "org.gnome.desktop.interface",
            "color-scheme",
        ])
        .output()
        && out.status.success()
    {
        let s = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
        if s.contains("prefer-dark") {
            return ThemeMode::Dark;
        }
        if s.contains("prefer-light") {
            return ThemeMode::Light;
        }
    }

    gtk_theme_mode()
}

fn gtk_theme_mode() -> ThemeMode {
    let gtk_ini = crate::paths::config_home().join("gtk-3.0/settings.ini");
    if let Ok(raw) = std::fs::read_to_string(gtk_ini) {
        let lower = raw.to_ascii_lowercase();
        if lower.contains("gtk-application-prefer-dark-theme=true")
            || lower
                .lines()
                .any(|l| l.trim_start().starts_with("gtk-theme-name") && l.contains("dark"))
        {
            return ThemeMode::Dark;
        }
        if lower.contains("gtk-application-prefer-dark-theme=false") {
            return ThemeMode::Light;
        }
    }

    ThemeMode::Dark
}

#[derive(Debug, Clone)]
pub struct Theme {
    pub mode: ThemeMode,
    /// 배경 베이스 (#141416 @ 80% / #F7F6F2 @ 84%)
    pub bg_base: [f32; 4],
    /// 활성 칩/캡슐 틴트 (Level 3: surface_container_high)
    pub bg_elevated: [f32; 4],
    /// 최상위 모달/드롭다운 틴트 (Level 4: surface_container_highest)
    pub bg_surface_high: [f32; 4],
    /// 채팅 입출력 프롬프트 (Level 1: surface_container_low)
    pub bg_chat_olive: [f32; 4],
    /// 기본 텍스트 (#EAE8E3 / #1C1C1E)
    pub text_primary: TextColor,
    /// 보조 텍스트 (#8E8E93 / #6E6E73)
    pub text_secondary: TextColor,
    /// 강조 텍스트 (accent)
    pub text_accent: TextColor,
    /// 헤어라인 보더 (rgba(255,255,255,0.08) / rgba(0,0,0,0.08))
    pub hairline_border: [f32; 4],
    /// 강조색 (#D97736 앰버 오렌지 / #5B7A67 세이지 그린)
    pub accent: [f32; 4],
    /// 시맨틱 성공 색상 (Success)
    pub success: [f32; 4],
    /// 시맨틱 경고 색상 (Warning)
    pub warning: [f32; 4],
    /// 시맨틱 위험/중지 색상 (Danger)
    pub danger: [f32; 4],
    /// 시맨틱 성공 텍스트
    pub text_success: TextColor,
    /// 시맨틱 위험 텍스트
    pub text_danger: TextColor,
    /// 상단 스펙큘러 광택 강도
    pub specular_strength: f32,
    /// 라이트 모드 여부 (셰이더 광택/그림자 톤 조정용)
    pub is_light: f32,
    /// 시스템 아이콘 테마 이름
    pub icon_theme: String,
    /// 시스템 아이콘 기본 크기 (px)
    pub icon_size: f32,
}

impl neuzot_ui::glass::GlassSurfaceTheme for Theme {
    fn specular_strength(&self) -> f32 {
        self.specular_strength
    }

    fn is_light(&self) -> f32 {
        self.is_light
    }
}

impl Theme {
    pub fn appearance(&self) -> Appearance {
        // The renderer stores linear channels. text_accent can be customized independently.
        let channel = |v: f32| {
            let s = if v <= 0.0031308 {
                12.92 * v
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            };
            (s * 255.0).round() as u8
        };
        let [r, g, b, _] = self.accent;
        Appearance {
            light: self.is_light > 0.5,
            accent: [r, g, b].map(channel),
        }
    }

    pub fn apply_appearance(
        &mut self,
        mode: ThemeMode,
        value: Appearance,
        colors: &crate::config::UiColors,
    ) {
        let mut next = Self::from_mode(if value.light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        });
        if mode == ThemeMode::Default {
            next.apply_system_palette();
            next.icon_theme.clone_from(&self.icon_theme);
            next.icon_size = self.icon_size;
            next.apply_colors(colors);
        }
        let [r, g, b] = value.accent;
        next.accent = srgb_hex_to_linear(r, g, b, next.accent[3]);
        if mode != ThemeMode::Default || !colors.use_custom_colors {
            next.text_accent = TextColor::rgb(r, g, b);
        }
        *self = next;
    }

    fn apply_system_palette(&mut self) {
        self.mode = ThemeMode::Default;
        apply_zed_theme_colors(self);
        apply_kitty_prompt_colors(self);
        apply_system_colors_css(self);
    }

    pub fn from_mode_with_accent(mode: ThemeMode, accent: Option<&str>) -> Self {
        Self::from_mode(mode).with_accent(accent)
    }

    /// Preview a saved or explicitly selected preference before the Store
    /// confirms automatic mode. Never run a color-scheme probe on the UI loop.
    pub fn from_local_preference(mode: ThemeMode, accent: Option<&str>) -> Self {
        match mode {
            ThemeMode::Default => Self::system_theme(gtk_theme_mode()).with_accent(accent),
            _ => Self::from_mode_with_accent(mode, accent),
        }
    }

    fn system_theme(mode: ThemeMode) -> Self {
        let mut base = Self::from_mode(mode);
        base.apply_system_palette();
        base.icon_theme = detect_system_icon_theme();
        base.icon_size = detect_system_icon_size();
        base
    }

    fn with_accent(mut self, accent: Option<&str>) -> Self {
        if let Some(hex) = accent
            && let Some((r, g, b, _)) = parse_hex_rgba(hex)
        {
            self.accent = srgb_hex_to_linear(r, g, b, 1.0);
            self.text_accent = TextColor::rgb(r, g, b);
        }
        self
    }

    pub fn from_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Default => Self::system_theme(detect_system_theme_mode()),
            ThemeMode::Dark => Self {
                mode,
                // Codely Dark (Blur): editor.background (#0000008C)
                bg_base: srgb_hex_to_linear(0x00, 0x00, 0x00, 0.55),
                // Neutral dark elevated & active surfaces (zero purple/blue cast)
                bg_elevated: srgb_hex_to_linear(0x22, 0x22, 0x22, 0.55),
                bg_surface_high: srgb_hex_to_linear(0x2C, 0x2C, 0x2C, 0.80),
                bg_chat_olive: srgb_hex_to_linear(0x1E, 0x1E, 0x1E, 0.55),
                text_primary: TextColor::rgb(0xEB, 0xDB, 0xB2),
                text_secondary: TextColor::rgb(0x9E, 0x98, 0x8E),
                text_accent: TextColor::rgb(0xEB, 0xDB, 0xB2),
                hairline_border: srgb_hex_to_linear(0x3A, 0x3A, 0x3A, 0.65),
                accent: srgb_hex_to_linear(0xEB, 0xDB, 0xB2, 1.0),
                success: srgb_hex_to_linear(0x81, 0xC9, 0x95, 0.92),
                warning: srgb_hex_to_linear(0xFD, 0xD6, 0x63, 0.92),
                danger: srgb_hex_to_linear(0xF2, 0x8B, 0x82, 0.92),
                text_success: TextColor::rgb(0x81, 0xC9, 0x95),
                text_danger: TextColor::rgb(0xF2, 0x8B, 0x82),
                specular_strength: 0.12,
                is_light: 0.0,
                icon_theme: "breeze-dark".to_string(),
                icon_size: 16.0,
            },
            ThemeMode::Light => Self {
                mode,
                bg_base: srgb_hex_to_linear(0xF7, 0xF6, 0xF2, 0.84),
                bg_elevated: srgb_hex_to_linear(0xFF, 0xFF, 0xFF, 0.90),
                bg_surface_high: srgb_hex_to_linear(0xFF, 0xFF, 0xFF, 0.96),
                bg_chat_olive: srgb_hex_to_linear(0xEB, 0xEE, 0xE6, 0.55),
                text_primary: TextColor::rgb(0x1C, 0x1C, 0x1E),
                text_secondary: TextColor::rgb(0x6E, 0x6E, 0x73),
                text_accent: TextColor::rgb(0x5B, 0x7A, 0x67),
                hairline_border: [0.0, 0.0, 0.0, 0.08],
                accent: srgb_hex_to_linear(0x5B, 0x7A, 0x67, 1.0),
                success: srgb_hex_to_linear(0x2E, 0x7D, 0x32, 0.92),
                warning: srgb_hex_to_linear(0xE6, 0x51, 0x00, 0.92),
                danger: srgb_hex_to_linear(0xC6, 0x28, 0x28, 0.92),
                text_success: TextColor::rgb(0x2E, 0x7D, 0x32),
                text_danger: TextColor::rgb(0xC6, 0x28, 0x28),
                specular_strength: 0.35,
                is_light: 1.0,
                icon_theme: "breeze".to_string(),
                icon_size: 16.0,
            },
        }
    }
}

/// sRGB 0..255 채널을 wgpu 리니어 색공간 [0.0..1.0]으로 변환합니다.
fn srgb_channel_to_linear(c: u8) -> f32 {
    let s = (c as f32) / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

pub fn srgb_hex_to_linear(r: u8, g: u8, b: u8, alpha: f32) -> [f32; 4] {
    [
        srgb_channel_to_linear(r),
        srgb_channel_to_linear(g),
        srgb_channel_to_linear(b),
        alpha,
    ]
}

fn parse_hex_rgb(s: &str) -> Option<(u8, u8, u8)> {
    let hex = s.trim().trim_end_matches(';').strip_prefix('#')?;
    if !hex.is_ascii() || hex.len() < 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some((r, g, b))
}

fn config_home() -> std::path::PathBuf {
    crate::paths::config_home()
}

fn detect_system_icon_theme() -> String {
    if let Ok(out) = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "icon-theme"])
        .output()
        && out.status.success()
    {
        let s = String::from_utf8_lossy(&out.stdout)
            .trim()
            .trim_matches('\'')
            .trim()
            .to_string();
        if !s.is_empty() {
            return s;
        }
    }
    let gtk_ini = config_home().join("gtk-3.0/settings.ini");
    if let Ok(raw) = std::fs::read_to_string(gtk_ini) {
        for line in raw.lines() {
            if let Some(val) = line.trim().strip_prefix("gtk-icon-theme-name=") {
                let v = val.trim();
                if !v.is_empty() {
                    return v.to_string();
                }
            }
        }
    }
    "breeze".to_string()
}

fn detect_system_icon_size() -> f32 {
    let gtk_ini = config_home().join("gtk-3.0/settings.ini");
    if let Ok(raw) = std::fs::read_to_string(gtk_ini) {
        for line in raw.lines() {
            if let Some(val) = line.trim().strip_prefix("gtk-icon-sizes=") {
                for entry in val.split(':') {
                    if let Some((_, dims)) = entry.split_once('=')
                        && let Some(first) = dims.split(',').next()
                        && let Ok(sz) = first.trim().parse::<f32>()
                    {
                        return sz.clamp(12.0, 28.0);
                    }
                }
            }
        }
    }
    if let Ok(out) = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "text-scaling-factor"])
        .output()
        && out.status.success()
        && let Ok(factor) = String::from_utf8_lossy(&out.stdout).trim().parse::<f32>()
    {
        return (16.0 * factor).clamp(12.0, 28.0);
    }
    16.0
}

pub fn parse_css_color(s: &str) -> Option<(u8, u8, u8, f32)> {
    let t = s.trim().trim_end_matches(';').trim();
    if let Some((r, g, b)) = parse_hex_rgb(t) {
        return Some((r, g, b, 1.0));
    }
    let inner = t
        .strip_prefix("rgba(")
        .or_else(|| t.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<&str> = inner.split(',').map(|p| p.trim()).collect();
    if parts.len() < 3 {
        return None;
    }
    let r = parts[0].parse::<u8>().ok()?;
    let g = parts[1].parse::<u8>().ok()?;
    let b = parts[2].parse::<u8>().ok()?;
    let a = parts
        .get(3)
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(1.0)
        .clamp(0.0, 1.0);
    Some((r, g, b, a))
}

pub fn colors_css_path() -> std::path::PathBuf {
    config_home().join("neuzot/colors.css")
}

fn apply_system_colors_css(theme: &mut Theme) {
    let css_path = colors_css_path();
    let Ok(raw) = std::fs::read_to_string(css_path) else {
        return;
    };
    for line in raw.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("@define-color ") {
            let mut parts = rest.splitn(2, char::is_whitespace);
            let name = parts.next().unwrap_or("").trim();
            let val = parts.next().unwrap_or("").trim();
            if let Some((r, g, b, a)) = parse_css_color(val) {
                let is_dark = theme.is_light < 0.5;
                match name {
                    "window_background" | "surface" if is_dark => {
                        theme.bg_base = srgb_hex_to_linear(r, g, b, 0.68);
                    }
                    "base_bg" if is_dark => {
                        theme.bg_base = srgb_hex_to_linear(r, g, b, a.clamp(0.55, 0.75));
                    }
                    "surface_container" if is_dark => {
                        theme.bg_chat_olive = srgb_hex_to_linear(r, g, b, 0.88);
                    }
                    "glass_panel" | "glass_sheet" | "base_bg_hover" if is_dark => {
                        theme.bg_elevated = srgb_hex_to_linear(r, g, b, a.clamp(0.06, 0.16));
                    }
                    "surface_container_highest" if is_dark => {
                        theme.bg_surface_high = srgb_hex_to_linear(r, g, b, 0.86);
                    }
                    "glass_border" | "border_glass" if is_dark => {
                        theme.hairline_border = srgb_hex_to_linear(r, g, b, a.clamp(0.10, 0.22));
                    }
                    "accent" | "primary" => {
                        theme.accent = srgb_hex_to_linear(r, g, b, 1.0);
                        theme.text_accent = TextColor::rgb(r, g, b);
                    }
                    "text_on_glass" | "text_main" if is_dark => {
                        theme.text_primary = TextColor::rgb(r, g, b);
                    }
                    "text_dim" | "on_surface_variant" if is_dark => {
                        theme.text_secondary = TextColor::rgb(r, g, b);
                    }
                    _ => {}
                }
            }
        }
    }
}

fn apply_kitty_prompt_colors(theme: &mut Theme) {
    let kitty_path = config_home().join("kitty/kitty.conf");
    let Ok(raw) = std::fs::read_to_string(kitty_path) else {
        return;
    };
    let mut opacity: f32 = 0.55;
    let mut color0: Option<(u8, u8, u8)> = None;
    let mut sel_bg: Option<(u8, u8, u8)> = None;
    let mut bg: Option<(u8, u8, u8)> = None;

    for line in raw.lines() {
        let t = line.split('#').next().unwrap_or("").trim();
        let line_clean = line.trim();
        if line_clean.is_empty() || line_clean.starts_with('#') {
            continue;
        }
        let mut parts = line_clean.split_whitespace();
        let key = parts.next().unwrap_or("");
        let val = parts.next().unwrap_or("");
        match key {
            "background_opacity" => {
                if let Ok(op) = val.parse::<f32>() {
                    opacity = op.clamp(0.1, 1.0);
                }
            }
            "color0" => {
                color0 = parse_hex_rgb(val);
            }
            "selection_background" => {
                sel_bg = parse_hex_rgb(val);
            }
            "background" => {
                bg = parse_hex_rgb(val);
            }
            _ => {}
        }
        let _ = t;
    }

    if theme.is_light < 0.5 {
        theme.bg_chat_olive = srgb_hex_to_linear(0x1A, 0x1D, 0x20, 0.88);
    } else if let Some((r, g, b)) = bg.or(color0).or(sel_bg) {
        theme.bg_chat_olive = srgb_hex_to_linear(r, g, b, opacity.min(0.25));
    }
}

fn parse_hex_rgba(s: &str) -> Option<(u8, u8, u8, f32)> {
    let hex = s.trim().strip_prefix('#')?;
    if !hex.is_ascii() || hex.len() < 6 {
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

fn apply_zed_theme_colors(theme: &mut Theme) {
    if theme.is_light > 0.5 {
        return;
    }
    let zed_dir = config_home().join("zed");
    let settings_raw = std::fs::read_to_string(zed_dir.join("settings.json")).unwrap_or_default();
    let target_name = settings_raw.lines().find_map(|line| {
        let t = line.trim();
        let rest = t.strip_prefix("\"dark\"")?;
        let val = rest.trim_start().strip_prefix(':')?.trim();
        let quoted = val.strip_prefix('"')?;
        let end = quoted.find('"')?;
        Some(quoted[..end].to_string())
    });

    let themes_dir = zed_dir.join("themes");
    let Ok(entries) = std::fs::read_dir(&themes_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        let Some(themes) = val.get("themes").and_then(|t| t.as_array()) else {
            continue;
        };
        for t in themes {
            let name = t.get("name").and_then(|n| n.as_str()).unwrap_or("");
            if let Some(ref wanted) = target_name
                && name != wanted
            {
                continue;
            }
            let Some(style) = t.get("style") else {
                continue;
            };
            let get_col = |key: &str| -> Option<(u8, u8, u8, f32)> {
                style.get(key)?.as_str().and_then(parse_hex_rgba)
            };

            if let Some((r, g, b, a)) = get_col("editor.background") {
                // Use dark grey (#121212) rather than pure black (#000000) for surface depth & reduced eye strain
                let (br, bg, bb) = if r < 18 && g < 18 && b < 18 {
                    (0x12, 0x12, 0x12)
                } else {
                    (r, g, b)
                };
                theme.bg_base = srgb_hex_to_linear(br, bg, bb, (a * 0.62).clamp(0.28, 0.38));
            }
            if let Some((r, g, b, a)) = get_col("surface.background") {
                theme.bg_elevated = srgb_hex_to_linear(r, g, b, a.max(0.55));
            }
            if let Some((r, g, b, a)) =
                get_col("scrollbar.thumb.border").or_else(|| get_col("border.focused"))
            {
                theme.hairline_border = srgb_hex_to_linear(r, g, b, a.min(0.25));
            }
            if let Some((r, g, b, _)) = get_col("text") {
                theme.text_primary = TextColor::rgb(r, g, b);
            }
            if let Some((r, g, b, _)) =
                get_col("text.placeholder").or_else(|| get_col("text.disabled"))
            {
                theme.text_secondary = TextColor::rgb(r, g, b);
            }
            if let Some((r, g, b, _)) = get_col("text.accent").or_else(|| get_col("text")) {
                theme.text_accent = TextColor::rgb(r, g, b);
                theme.accent = srgb_hex_to_linear(r, g, b, 1.0);
            }
            return;
        }
    }
}

fn upsert_ini_key(path: &std::path::Path, key: &str, value: &str) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let existing = std::fs::read_to_string(path).unwrap_or_else(|_| "[Settings]\n".to_string());
    let mut lines: Vec<String> = existing.lines().map(|l| l.to_string()).collect();
    let prefix = format!("{key}=");
    let mut found = false;
    for line in &mut lines {
        if line.trim_start().starts_with(&prefix) {
            *line = format!("{key}={value}");
            found = true;
            break;
        }
    }
    if !found {
        if lines.is_empty() {
            lines.push("[Settings]".to_string());
        }
        lines.push(format!("{key}={value}"));
    }
    let _ = std::fs::write(path, format!("{}\n", lines.join("\n")));
}

pub fn current_system_color_scheme() -> String {
    if let Ok(out) = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "color-scheme"])
        .output()
        && out.status.success()
    {
        return String::from_utf8_lossy(&out.stdout)
            .trim()
            .trim_matches('\'')
            .to_string();
    }
    "prefer-dark".to_string()
}

pub fn toggle_system_color_scheme() {
    let cur = current_system_color_scheme();
    let (next_gs, prefer_dark) = if cur.contains("prefer-dark") {
        ("prefer-light", "false")
    } else {
        ("prefer-dark", "true")
    };
    let _ = std::process::Command::new("gsettings")
        .args([
            "set",
            "org.gnome.desktop.interface",
            "color-scheme",
            next_gs,
        ])
        .status();
    let gtk_ini = config_home().join("gtk-3.0/settings.ini");
    upsert_ini_key(&gtk_ini, "gtk-application-prefer-dark-theme", prefer_dark);
}

pub fn cycle_system_icon_theme(current: &str) {
    let themes = ["breeze", "breeze-dark", "Breeze_Light", "Adwaita"];
    let idx = themes
        .iter()
        .position(|t| t.eq_ignore_ascii_case(current))
        .map(|i| (i + 1) % themes.len())
        .unwrap_or(0);
    let next = themes[idx];
    let _ = std::process::Command::new("gsettings")
        .args(["set", "org.gnome.desktop.interface", "icon-theme", next])
        .status();
    let gtk_ini = config_home().join("gtk-3.0/settings.ini");
    upsert_ini_key(&gtk_ini, "gtk-icon-theme-name", next);
}

pub fn set_system_icon_size(size: f32) {
    let sz = size.clamp(12.0, 28.0).round() as u32;
    let val = format!("gtk-menu={sz},{sz}:gtk-button={sz},{sz}");
    let gtk_ini = config_home().join("gtk-3.0/settings.ini");
    upsert_ini_key(&gtk_ini, "gtk-icon-sizes", &val);
}

pub fn set_system_accent_hex(hex: &str) {
    let css_path = colors_css_path();
    let Ok(raw) = std::fs::read_to_string(&css_path) else {
        return;
    };
    let mut out_lines = Vec::new();
    for line in raw.lines() {
        let t = line.trim();
        if t.starts_with("@define-color accent ") {
            out_lines.push(format!("@define-color accent {hex};"));
        } else if t.starts_with("@define-color primary ") {
            out_lines.push(format!("@define-color primary {hex};"));
        } else if t.starts_with("@define-color highlight ") {
            out_lines.push(format!("@define-color highlight {hex};"));
        } else {
            out_lines.push(line.to_string());
        }
    }
    let _ = std::fs::write(&css_path, format!("{}\n", out_lines.join("\n")));
}

pub fn sync_matugen_theme() {
    let _ = std::process::Command::new("neuzot-wallpaper")
        .arg("theme")
        .status();
}

impl Theme {
    pub fn apply_colors(&mut self, colors: &crate::config::UiColors) {
        if self.mode != ThemeMode::Default || !colors.use_custom_colors {
            return;
        }
        let c = colors;
        if let Some((r, g, b, a)) = parse_css_color(&c.bg_base) {
            self.bg_base = srgb_hex_to_linear(r, g, b, a);
        }
        if let Some((r, g, b, a)) = parse_css_color(&c.bg_elevated) {
            self.bg_elevated = srgb_hex_to_linear(r, g, b, a);
        }
        if let Some((r, g, b, a)) = parse_css_color(&c.bg_surface_high) {
            self.bg_surface_high = srgb_hex_to_linear(r, g, b, a);
        }
        if let Some((r, g, b, a)) = parse_css_color(&c.bg_chat) {
            self.bg_chat_olive = srgb_hex_to_linear(r, g, b, a);
        }
        if let Some((r, g, b, a)) = parse_css_color(&c.border_color) {
            self.hairline_border = srgb_hex_to_linear(r, g, b, a);
        }
        if let Some((r, g, b, a)) = parse_css_color(&c.accent_color) {
            self.accent = srgb_hex_to_linear(r, g, b, a);
        }
        if let Some((r, g, b, a)) = parse_css_color(&c.success_color) {
            self.success = srgb_hex_to_linear(r, g, b, a);
            self.text_success = glyphon::Color::rgb(r, g, b);
        }
        if let Some((r, g, b, a)) = parse_css_color(&c.warning_color) {
            self.warning = srgb_hex_to_linear(r, g, b, a);
        }
        if let Some((r, g, b, a)) = parse_css_color(&c.danger_color) {
            self.danger = srgb_hex_to_linear(r, g, b, a);
            self.text_danger = glyphon::Color::rgb(r, g, b);
        }
        if let Some((r, g, b, _)) = parse_css_color(&c.text_primary) {
            self.text_primary = glyphon::Color::rgb(r, g, b);
        }
        if let Some((r, g, b, _)) = parse_css_color(&c.text_secondary) {
            self.text_secondary = glyphon::Color::rgb(r, g, b);
        }
        if let Some((r, g, b, _)) = parse_css_color(&c.text_accent) {
            self.text_accent = glyphon::Color::rgb(r, g, b);
        }
    }
}

pub fn appearance_tokens(value: Appearance) -> neuzot_ui::ThemeTokens {
    let mut tokens = if value.light {
        neuzot_ui::ThemeTokens::liquid_glass_light()
    } else {
        neuzot_ui::ThemeTokens::liquid_glass_dark()
    };
    let [r, g, b] = value.accent;
    tokens.accent = neuzot_ui::Color::from_hex(u32::from_be_bytes([0, r, g, b]), 1.0);
    tokens
}

pub fn shell_preference() -> (ThemeMode, Option<String>) {
    let raw =
        std::fs::read_to_string(crate::paths::rice_state_file("drawer.state")).unwrap_or_default();
    saved_appearance(&raw.split_whitespace().collect::<Vec<_>>())
}

// A palette does not need icon settings. Only the Store probes GSettings.
// A prompt or a notification can paint its first frame without starting a
// subprocess or waiting for the bus.
fn resolved_appearance(system_mode: fn() -> ThemeMode) -> Appearance {
    let (mode, accent) = shell_preference();
    if mode != ThemeMode::Default {
        return Theme::from_mode_with_accent(mode, accent.as_deref()).appearance();
    }
    let mut theme = Theme::from_mode(system_mode());
    theme.apply_system_palette();
    let mut theme = theme.with_accent(accent.as_deref());
    theme.apply_colors(&crate::config::load_ui_config().0.colors);
    theme.appearance()
}

pub fn initial_appearance() -> Appearance {
    resolved_appearance(gtk_theme_mode)
}

pub fn observe_appearance() -> Appearance {
    resolved_appearance(detect_system_theme_mode)
}

pub fn load_shell_theme() -> Theme {
    let (mode, accent) = shell_preference();
    let mut theme = Theme::from_mode_with_accent(mode, accent.as_deref());
    theme.apply_colors(&crate::config::load_ui_config().0.colors);
    theme
}

pub fn saved_appearance(parts: &[&str]) -> (ThemeMode, Option<String>) {
    let theme_mode = parts
        .get(3)
        .map(|s| ThemeMode::parse_or_default(s))
        .unwrap_or(ThemeMode::Default);
    let accent_override = parts
        .get(4)
        .copied()
        .filter(|s| *s != "none" && s.starts_with('#'))
        .map(str::to_string);
    (theme_mode, accent_override)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applied_accent_round_trips_through_both_renderers() {
        let mut theme = Theme::from_mode(ThemeMode::Light);
        for v in 0..=255 {
            theme.accent = srgb_hex_to_linear(v, 0x7a, 0xb0, 1.0);
            let value = theme.appearance();
            assert_eq!(
                value,
                Appearance {
                    light: true,
                    accent: [v, 0x7a, 0xb0]
                }
            );
            assert_eq!(
                appearance_tokens(value).accent,
                neuzot_ui::Color::from_hex(u32::from_be_bytes([0, v, 0x7a, 0xb0]), 1.0)
            );
        }
    }

    #[test]
    fn malformed_color_never_splits_a_utf8_character() {
        assert_eq!(parse_hex_rgba("#가나다"), None);
        assert_eq!(parse_css_color("#a가나다"), None);
    }
}
