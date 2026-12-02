use serde::{Deserialize, Serialize};

/// RGBA color with linear, 0.0–1.0 components.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// Builds a color from a packed 0xRRGGBB value and an explicit alpha.
    pub fn from_hex(rgb: u32, a: f32) -> Self {
        Self {
            r: ((rgb >> 16) & 0xFF) as f32 / 255.0,
            g: ((rgb >> 8) & 0xFF) as f32 / 255.0,
            b: (rgb & 0xFF) as f32 / 255.0,
            a,
        }
    }
}

/// Design tokens shared by every Neuzot 0S surface.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThemeTokens {
    pub surface_glass: Color,
    pub surface_elevated: Color,
    pub border_subtle: Color,
    pub accent: Color,
    pub text_primary: Color,
    pub text_muted: Color,
    pub danger: Color,
    pub radius_sm: f32,
    pub radius_md: f32,
    pub radius_lg: f32,
    pub space_sm: f32,
    pub space_md: f32,
    pub space_lg: f32,
}

impl ThemeTokens {
    pub fn liquid_glass_dark() -> Self {
        Self {
            surface_glass: Color::rgba(0.09, 0.11, 0.16, 0.72),
            surface_elevated: Color::rgba(0.14, 0.17, 0.24, 0.92),
            border_subtle: Color::rgba(1.0, 1.0, 1.0, 0.12),
            accent: Color::from_hex(0x5B8CFF, 1.0),
            text_primary: Color::rgba(0.95, 0.96, 1.0, 1.0),
            text_muted: Color::rgba(0.65, 0.68, 0.78, 1.0),
            danger: Color::from_hex(0xFF5C6C, 1.0),
            radius_sm: 8.0,
            radius_md: 12.0,
            radius_lg: 20.0,
            space_sm: 4.0,
            space_md: 8.0,
            space_lg: 16.0,
        }
    }

    pub fn liquid_glass_light() -> Self {
        Self {
            surface_glass: Color::rgba(1.0, 1.0, 1.0, 0.68),
            surface_elevated: Color::rgba(1.0, 1.0, 1.0, 0.94),
            border_subtle: Color::rgba(0.0, 0.0, 0.0, 0.10),
            accent: Color::from_hex(0x2F62D8, 1.0),
            text_primary: Color::rgba(0.08, 0.09, 0.13, 1.0),
            text_muted: Color::rgba(0.38, 0.41, 0.49, 1.0),
            danger: Color::from_hex(0xD93A4C, 1.0),
            radius_sm: 8.0,
            radius_md: 12.0,
            radius_lg: 20.0,
            space_sm: 4.0,
            space_md: 8.0,
            space_lg: 16.0,
        }
    }
}
