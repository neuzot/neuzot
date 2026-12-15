use eframe::egui::{self, Color32, CornerRadius, Stroke, Visuals};
use neuzot_shell_common::{
    paths,
    theme::{ThemeMode, saved_appearance},
};
use neuzot_ui::{Color, ThemeTokens};

pub struct PromptPalette {
    pub tokens: ThemeTokens,
    pub is_light: bool,
}

impl PromptPalette {
    pub fn load() -> Self {
        let raw =
            std::fs::read_to_string(paths::rice_state_file("drawer.state")).unwrap_or_default();
        let fields: Vec<&str> = raw.split_whitespace().collect();
        let (mode, _) = saved_appearance(&fields);
        Self::from_mode(mode == ThemeMode::Light)
    }

    pub fn from_mode(is_light: bool) -> Self {
        let tokens = if is_light {
            ThemeTokens::liquid_glass_light()
        } else {
            ThemeTokens::liquid_glass_dark()
        };
        Self { tokens, is_light }
    }

    pub fn apply(&self, ctx: &egui::Context) {
        let mut visuals = if self.is_light {
            Visuals::light()
        } else {
            Visuals::dark()
        };

        let bg = to_opaque_color32(self.tokens.surface_glass, self.is_light);
        let elevated = to_opaque_color32(self.tokens.surface_elevated, self.is_light);
        let border = to_color32(self.tokens.border_subtle);
        let accent = to_color32(self.tokens.accent);
        let text = to_color32(self.tokens.text_primary);
        let radius = CornerRadius::same(self.tokens.radius_sm.round() as u8);

        visuals.panel_fill = bg;
        visuals.window_fill = bg;
        visuals.extreme_bg_color = if self.is_light {
            Color32::from_rgb(248, 249, 252)
        } else {
            Color32::from_rgb(18, 21, 30)
        };
        visuals.faint_bg_color = elevated;
        visuals.override_text_color = Some(text);
        visuals.selection.bg_fill = accent.gamma_multiply(0.32);
        visuals.selection.stroke = Stroke::new(1.5, accent);

        visuals.widgets.noninteractive.bg_fill = elevated;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, border);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, text);
        visuals.widgets.noninteractive.corner_radius = radius;

        visuals.widgets.inactive.bg_fill = elevated;
        visuals.widgets.inactive.weak_bg_fill = elevated;
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, border);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, text);
        visuals.widgets.inactive.corner_radius = radius;

        visuals.widgets.hovered.bg_fill = elevated;
        visuals.widgets.hovered.weak_bg_fill = elevated;
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.2, accent);
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, text);
        visuals.widgets.hovered.corner_radius = radius;

        visuals.widgets.active.bg_fill = accent.gamma_multiply(0.24);
        visuals.widgets.active.weak_bg_fill = accent.gamma_multiply(0.24);
        visuals.widgets.active.bg_stroke = Stroke::new(1.5, accent);
        visuals.widgets.active.fg_stroke = Stroke::new(1.0, text);
        visuals.widgets.active.corner_radius = radius;

        ctx.set_visuals(visuals);

        let mut style = (*ctx.global_style()).clone();
        style.spacing.item_spacing = egui::vec2(self.tokens.space_md, self.tokens.space_md);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = 30.0;
        ctx.set_global_style(style);
    }

    pub fn text_primary(&self) -> Color32 {
        to_color32(self.tokens.text_primary)
    }

    pub fn text_muted(&self) -> Color32 {
        to_color32(self.tokens.text_muted)
    }

    pub fn accent(&self) -> Color32 {
        to_color32(self.tokens.accent)
    }

    pub fn danger(&self) -> Color32 {
        to_color32(self.tokens.danger)
    }

    pub fn panel_bg(&self) -> Color32 {
        to_opaque_color32(self.tokens.surface_glass, self.is_light)
    }

    pub fn surface_elevated(&self) -> Color32 {
        to_opaque_color32(self.tokens.surface_elevated, self.is_light)
    }

    pub fn border(&self) -> Color32 {
        to_color32(self.tokens.border_subtle)
    }
}

pub fn to_color32(c: Color) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (c.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.a.clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

fn to_opaque_color32(c: Color, is_light: bool) -> Color32 {
    let base = if is_light { 244.0 } else { 18.0 };
    let a = c.a.clamp(0.0, 1.0);
    let blend = |ch: f32| ((ch.clamp(0.0, 1.0) * 255.0) * a + base * (1.0 - a)).round() as u8;
    Color32::from_rgb(blend(c.r), blend(c.g), blend(c.b))
}
