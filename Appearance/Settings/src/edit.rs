use crate::{ThemeMode, UiColorField, UiConfig, UiNumField, next_icon_theme, parse_css_color, update_ui_config};
use neuzot_config::language::UiLanguage;
use std::io;

#[derive(Debug, Clone, PartialEq)]
pub enum AppearanceEdit {
    Mode(ThemeMode),
    Language(UiLanguage),
    Step(UiNumField, i8),
    ToggleCustomColors,
    Color(UiColorField, String),
    Accent(&'static str),
    SyncMatugen,
    ToggleScheme,
    FontDelta(f32),
    ResetFont,
    CycleIconTheme,
    IconSizeDelta(f32),
}

impl AppearanceEdit {
    pub fn label(&self, lang: UiLanguage) -> &'static str {
        match self {
            Self::Mode(_) | Self::ToggleScheme => lang.pick("화면 모드", "Mode"),
            Self::Language(_) => lang.pick("표시 언어", "Language"),
            Self::Step(field, _) => field.localized_label(lang),
            Self::ToggleCustomColors => lang.pick("사용자 색상", "Custom colors"),
            Self::Color(field, _) => field.localized_label(lang),
            Self::Accent(_) => lang.pick("강조색", "Accent"),
            Self::SyncMatugen => "Matugen",
            Self::FontDelta(_) | Self::ResetFont => lang.pick("글자 크기", "Font size"),
            Self::CycleIconTheme => lang.pick("아이콘 테마", "Icon theme"),
            Self::IconSizeDelta(_) => lang.pick("아이콘 크기", "Icon size"),
        }
    }

    /// Inherited settings use the currently displayed values as their starting
    /// point. Probe the system font only for a reset, before taking the file lock.
    pub fn commit(
        &self,
        font_size: f32,
        icon_theme: &str,
        icon_size: f32,
        system_font_size: impl FnOnce() -> f32,
    ) -> io::Result<UiConfig> {
        let reset = matches!(self, Self::ResetFont).then(system_font_size);
        update_ui_config(|cfg| {
            let prefs = &mut cfg.appearance;
            match self {
                Self::Mode(mode) => prefs.mode = *mode,
                Self::Language(language) => cfg.language = *language,
                Self::Step(field, dir) => field.step(cfg, *dir),
                Self::ToggleCustomColors => {
                    cfg.colors.use_custom_colors = !cfg.colors.use_custom_colors;
                }
                Self::Color(field, value) => {
                    if parse_css_color(value).is_none() {
                        return Err(crate::appearance::invalid(field.localized_label(cfg.language)));
                    }
                    field.set(cfg, value.trim().into());
                }
                Self::Accent(hex) => {
                    cfg.colors.use_custom_colors = false;
                    prefs.accent = Some((*hex).into());
                }
                Self::SyncMatugen => {
                    cfg.colors.use_custom_colors = false;
                    prefs.accent = None;
                }
                Self::ToggleScheme => {
                    cfg.colors.use_custom_colors = false;
                    prefs.mode = ThemeMode::Default;
                }
                Self::FontDelta(delta) => {
                    prefs.font_size = Some((prefs.font_size.unwrap_or(font_size) + delta).clamp(16., 32.));
                }
                Self::ResetFont => prefs.font_size = reset,
                Self::CycleIconTheme => {
                    let name = prefs.icon_theme.as_deref().unwrap_or(icon_theme);
                    prefs.icon_theme = Some(next_icon_theme(name)?.to_owned());
                }
                Self::IconSizeDelta(delta) => {
                    let size = prefs.icon_size.unwrap_or(icon_size);
                    prefs.icon_size = Some((size + delta).round().clamp(12., 28.));
                }
            }
            Ok(())
        })
    }
}
