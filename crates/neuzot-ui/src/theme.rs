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

/// Converts a perceptual sRGB alpha (`0.0..=1.0`) to a linear swapchain alpha
/// (`Bgra8UnormSrgb`), preventing the `alpha^(1/2.2)` gamma blowout on dark glass.
#[inline]
pub fn linear_from_srgb_alpha(srgb_alpha: f32) -> f32 {
    srgb_alpha.clamp(0.0, 1.0).powf(2.2)
}

/// Calibrated linear-RGBA Raycast Liquid Glass palette for `wgpu` sRGB swapchains.
///
/// Single Source of Truth shared by `neuzot-shell`, `neuzot-portal`, and `neuzot-polkit`.
/// Dark-mode translucent white overlays stay strictly in `0.007..=0.035` linear alpha so
/// `Bgra8UnormSrgb` gamma encoding renders authentic subtle Raycast surfaces (`RGB ~26..50`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlassPalette {
    pub surface_main: [f32; 4],
    pub border_outer: [f32; 4],
    pub divider: [f32; 4],
    pub card_bg: [f32; 4],
    pub card_border: [f32; 4],
    pub row_selected: [f32; 4],
    pub row_hover: [f32; 4],
    pub pill_bg: [f32; 4],
    pub chip_bg: [f32; 4],
    pub chip_border: [f32; 4],
    pub keycap_bg: [f32; 4],
    pub keycap_border: [f32; 4],
    pub input_bg: [f32; 4],
    pub footer_bg: [f32; 4],
    pub segmented_track: [f32; 4],
    pub segmented_thumb: [f32; 4],
    pub segmented_thumb_border: [f32; 4],
}

impl GlassPalette {
    /// Raycast obsidian frosted glass (for MangoWC `blur_layer=1`).
    pub const fn raycast_dark() -> Self {
        Self {
            surface_main: [0.011, 0.012, 0.016, 0.78],
            border_outer: [1.0, 1.0, 1.0, 0.035],
            divider: [1.0, 1.0, 1.0, 0.018],
            card_bg: [1.0, 1.0, 1.0, 0.008],
            card_border: [1.0, 1.0, 1.0, 0.024],
            row_selected: [1.0, 1.0, 1.0, 0.016],
            row_hover: [1.0, 1.0, 1.0, 0.008],
            pill_bg: [1.0, 1.0, 1.0, 0.010],
            chip_bg: [1.0, 1.0, 1.0, 0.007],
            chip_border: [1.0, 1.0, 1.0, 0.022],
            keycap_bg: [1.0, 1.0, 1.0, 0.010],
            keycap_border: [1.0, 1.0, 1.0, 0.035],
            input_bg: [1.0, 1.0, 1.0, 0.008],
            footer_bg: [0.0, 0.0, 0.0, 0.0],
            segmented_track: [0.0, 0.0, 0.0, 0.22],
            segmented_thumb: [1.0, 1.0, 1.0, 0.022],
            segmented_thumb_border: [1.0, 1.0, 1.0, 0.042],
        }
    }

    /// Raycast light frosted glass.
    pub const fn raycast_light() -> Self {
        Self {
            surface_main: [0.90, 0.90, 0.92, 0.84],
            border_outer: [0.0, 0.0, 0.0, 0.14],
            divider: [0.0, 0.0, 0.0, 0.08],
            card_bg: [0.0, 0.0, 0.0, 0.03],
            card_border: [0.0, 0.0, 0.0, 0.10],
            row_selected: [0.0, 0.0, 0.0, 0.065],
            row_hover: [0.0, 0.0, 0.0, 0.035],
            pill_bg: [0.0, 0.0, 0.0, 0.05],
            chip_bg: [0.0, 0.0, 0.0, 0.04],
            chip_border: [0.0, 0.0, 0.0, 0.10],
            keycap_bg: [0.0, 0.0, 0.0, 0.04],
            keycap_border: [0.0, 0.0, 0.0, 0.12],
            input_bg: [0.0, 0.0, 0.0, 0.03],
            footer_bg: [0.85, 0.86, 0.88, 0.86],
            segmented_track: [0.0, 0.0, 0.0, 0.06],
            segmented_thumb: [1.0, 1.0, 1.0, 0.72],
            segmented_thumb_border: [0.0, 0.0, 0.0, 0.10],
        }
    }

    #[inline]
    pub const fn for_mode(is_light: bool) -> Self {
        if is_light {
            Self::raycast_light()
        } else {
            Self::raycast_dark()
        }
    }
}
