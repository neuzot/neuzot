//! Shell geometry. Resolve once per content column, before drawing controls.
//! Widths are logical pixels. Returned metrics are physical pixels.
use crate::{Rect, ThemeTokens};

#[derive(Clone, Copy, Debug)]
pub struct ShellMetrics {
    pub tight: f32,
    pub gap: f32,
    pub inset: f32,
    pub caption: f32,
    pub label: f32,
    pub body: f32,
    pub heading: f32,
    pub button: f32,
    pub field: f32,
    pub icon: f32,
    pub focus_line: f32,
}

impl ShellMetrics {
    pub const BUTTON: f32 = 28.0;
    pub const FIELD: f32 = 36.0;
    pub const HEADING: f32 = 16.0;
    pub const BODY: f32 = 14.0;
    pub const COMPOSER_MIN: f32 = 108.0;
    pub const COMPOSER_MAX: f32 = 180.0;

    pub fn content_scale(width: u32, font_size: f32) -> f32 {
        let cap = match width {
            0..=319 => (width as f32 / 320.0).max(0.8),
            320..=559 => 1.15,
            560..=759 => 1.45,
            _ => 1.8,
        };
        (font_size / 13.0).clamp(0.8, cap)
    }

    /// Center a square glyph inside a physical button without shrinking its hit target.
    pub fn icon_bounds(&self, [x, y, w, h]: [f32; 4]) -> [f32; 3] {
        let size = self.icon.min((w.min(h) - self.tight).max(0.0));
        [x + (w - size) * 0.5, y + (h - size) * 0.5, size]
    }

    pub fn new(scale: f32, ui: f32, light: bool) -> Self {
        let theme = if light {
            ThemeTokens::liquid_glass_light()
        } else {
            ThemeTokens::liquid_glass_dark()
        };
        let unit = scale * ui;
        Self {
            tight: theme.space_sm * scale,
            gap: theme.space_md * scale,
            inset: theme.space_lg * scale,
            caption: (11.0 * ui).max(10.0) * scale,
            label: (12.0 * ui).max(11.0) * scale,
            body: Self::BODY * unit,
            heading: Self::HEADING * unit,
            button: (Self::BUTTON * ui).max(24.0) * scale,
            field: (Self::FIELD * ui).max(32.0) * scale,
            icon: (16.0 * ui).clamp(14.0, 22.0) * scale,
            focus_line: 2.0 * scale,
        }
    }
}

/// One surface for the sidebar, header, tabs and editor. Geometry is in
/// physical pixels after the logical sidebar and content scale are resolved.
#[derive(Clone, Copy, Debug)]
pub struct ShellLayout {
    pub scale: f32,
    pub ui: f32,
    pub metrics: ShellMetrics,
    pub width: f32,
    pub height: f32,
    pub sidebar_width: f32,
    /// Shared alignment bounds for the header, tabs and body.
    pub content: Rect,
    light: bool,
}

impl ShellLayout {
    /// Logical pixels, also used by pointer routing before rendering.
    pub fn sidebar_width(width: u32, open: bool) -> u32 {
        if !open {
            return 0;
        }
        // Prefer a 320px body, then compact the rail on narrow drawers.
        (width / 3)
            .min(200 + width.saturating_sub(600) / 4)
            .min(360)
            .min(width.saturating_sub(320).max(80))
            .min(width.saturating_sub(200))
    }

    pub fn new(
        [width, height]: [u32; 2],
        scale: i32,
        sidebar_open: bool,
        font_size: f32,
        inner_pad: f32,
        light: bool,
    ) -> Self {
        let sidebar = Self::sidebar_width(width, sidebar_open);
        let body = width - sidebar;
        let ui = ShellMetrics::content_scale(body, font_size);
        let scale = scale.max(1) as f32;
        let sidebar_width = sidebar as f32 * scale;
        let body_width = body.max(200) as f32 * scale;
        let height = height.max(200) as f32 * scale;
        let mut pad = inner_pad.clamp(4.0, 48.0) * scale;
        if sidebar > 0 {
            pad = pad.min(body_width * 0.035);
        }
        Self {
            scale,
            ui,
            metrics: ShellMetrics::new(scale, ui, light),
            width: sidebar_width + body_width,
            height,
            sidebar_width,
            content: Rect {
                x: sidebar_width + pad,
                y: pad,
                width: body_width - 2.0 * pad,
                height: height - 2.0 * pad,
            },
            light,
        }
    }

    pub fn bounds(&self) -> [f32; 4] {
        [0.0, 0.0, self.width, self.height]
    }

    /// Native light themes supply their own resting alpha. Focus affects the
    /// whole surface together and leaves the configured hue untouched.
    pub fn background(
        &self,
        mut base: [f32; 4],
        resting_alpha: f32,
        custom_colors: bool,
        focus: f32,
    ) -> [f32; 4] {
        if !self.light || custom_colors {
            base[3] = resting_alpha.clamp(0.0, 1.0);
        }
        base[3] += (1.0 - base[3]) * focus.clamp(0.0, 1.0);
        base
    }

    pub fn rim_color(&self) -> [f32; 4] {
        if self.light {
            [0.0, 0.0, 0.0, 0.10]
        } else {
            [1.0, 1.0, 1.0, 0.14]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_reserves_logical_sidebar_before_scaling() {
        for (width, sidebar) in [
            (200, 0),
            (320, 80),
            (360, 80),
            (440, 120),
            (600, 200),
            (900, 275),
            (1000, 300),
            (1400, 360),
        ] {
            for scale in [1, 2] {
                let s = scale as f32;
                for open in [false, true] {
                    let shell = ShellLayout::new([width, 800], scale, open, 32.0, 14.0, false);
                    let rail = if open { sidebar } else { 0 };
                    let body = width - rail;
                    let pad = if rail > 0 {
                        (body as f32 * 0.035).min(14.0)
                    } else {
                        14.0
                    };
                    assert_eq!(shell.bounds(), [0.0, 0.0, width as f32 * s, 800.0 * s]);
                    assert_eq!(shell.sidebar_width, rail as f32 * s);
                    assert_eq!(shell.ui, ShellMetrics::content_scale(body, 32.0));
                    assert_eq!(shell.content.x, (rail as f32 + pad) * s);
                    assert_eq!(shell.content.width, (body as f32 - 2.0 * pad) * s);
                }
            }
        }
    }

    #[test]
    fn shell_focus_keeps_theme_hue_and_restores_resting_opacity() {
        let base = [0.1, 0.2, 0.3, 0.75];
        for (light, custom, alpha) in [(false, false, 0.5), (true, false, 0.75), (true, true, 0.5)]
        {
            for open in [false, true] {
                let shell = ShellLayout::new([1400, 2160], 1, open, 32.0, 14.0, light);
                for (focus, expected) in [(1.0, 1.0), (0.5, (alpha + 1.0) / 2.0), (0.0, alpha)] {
                    assert_eq!(
                        shell.background(base, 0.5, custom, focus),
                        [0.1, 0.2, 0.3, expected]
                    );
                }
            }
        }
    }

    #[test]
    fn content_width_caps_are_logical_and_monotonic() {
        for (width, cap) in [
            (240, 0.8),
            (320, 1.15),
            (559, 1.15),
            (560, 1.45),
            (759, 1.45),
            (760, 1.8),
        ] {
            assert_eq!(ShellMetrics::content_scale(width, 40.0), cap);
        }
        for width in 200..1400 {
            assert!(
                ShellMetrics::content_scale(width, 24.0)
                    <= ShellMetrics::content_scale(width + 1, 24.0)
            );
        }
    }

    #[test]
    fn density_keeps_text_and_targets_ordered() {
        for light in [false, true] {
            for ui in [0.8, 1.0, 1.15, 1.45, 1.8] {
                let m = ShellMetrics::new(1.0, ui, light);
                let hi = ShellMetrics::new(2.0, ui, light);
                assert!(m.caption < m.label && m.label < m.body && m.body < m.heading);
                assert!(m.icon < m.button && m.button < m.field);
                assert!(m.tight < m.gap && m.gap < m.inset);
                assert_eq!(hi.button, 2.0 * m.button);
                assert_eq!(hi.body, 2.0 * m.body);
                assert_eq!(hi.inset, 2.0 * m.inset);
            }
        }
    }
}
