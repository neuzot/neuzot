use crate::UiConfig;
use neuzot_config::language::UiLanguage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiNumUnit {
    Px,
    Percent,
    Decimal2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiNumField {
    // Opacity
    DrawerBgAlpha,
    ChatBgAlpha,
    InputBgAlpha,
    OutputBgAlpha,
    // Drawer & Header
    InnerPad,
    HeaderH,
    TitleFontSize,
    PillFontSize,
    FocusW,
    TabsGap,
    TabsH,
    TabFontSize,
    BodyGap,
    // Chat & Input
    InputH,
    InputFontSize,
    InputPadding,
    InputGap,
    InputRadius,
    SendW,
    SendH,
    SendFontSize,
    SendRadius,
    OutputFontSize,
    OutputPadding,
    FeedMaxWidth,
    FeedAlign,
    UserBubbleRatio,
    OutputRadius,
    ChatMarginY,
    // Keymap
    KeymapMarginX,
    KeymapMarginBottom,
    KeymapHeightScale,
    KeymapPlatePad,
    KeymapBezelThickness,
    KeymapBezelRadius,
    KeymapKeyGap,
    KeymapKeyRadius,
    KeymapNoiseStrength,
    KeymapLayerBarTopGap,
    KeymapLayerBarGap,
    KeymapLayerFontSize,
    // System
    SystemSubBarH,
    SystemSubBodyGap,
    SystemSubPadX,
    SystemRowStep,
    SystemShortcutColGap,
    SystemShortcutRowStep,
}

impl UiNumField {
    pub const OPACITY_FIELDS: &[Self] = &[
        Self::DrawerBgAlpha,
        Self::ChatBgAlpha,
        Self::InputBgAlpha,
        Self::OutputBgAlpha,
    ];

    pub const DRAWER_FIELDS: &[Self] = &[
        Self::InnerPad,
        Self::HeaderH,
        Self::TitleFontSize,
        Self::PillFontSize,
        Self::FocusW,
        Self::TabsGap,
        Self::TabsH,
        Self::TabFontSize,
        Self::BodyGap,
    ];

    pub const CHAT_FIELDS: &[Self] = &[
        Self::InputH,
        Self::InputFontSize,
        Self::InputPadding,
        Self::InputGap,
        Self::InputRadius,
        Self::SendW,
        Self::SendH,
        Self::SendFontSize,
        Self::SendRadius,
        Self::OutputFontSize,
        Self::OutputPadding,
        Self::FeedMaxWidth,
        Self::FeedAlign,
        Self::UserBubbleRatio,
        Self::OutputRadius,
        Self::ChatMarginY,
    ];

    pub const KEYMAP_FIELDS: &[Self] = &[
        Self::KeymapMarginX,
        Self::KeymapMarginBottom,
        Self::KeymapHeightScale,
        Self::KeymapPlatePad,
        Self::KeymapBezelThickness,
        Self::KeymapBezelRadius,
        Self::KeymapKeyGap,
        Self::KeymapKeyRadius,
        Self::KeymapNoiseStrength,
        Self::KeymapLayerBarTopGap,
        Self::KeymapLayerBarGap,
        Self::KeymapLayerFontSize,
    ];

    pub const SYSTEM_FIELDS: &[Self] = &[
        Self::SystemSubBarH,
        Self::SystemSubBodyGap,
        Self::SystemSubPadX,
        Self::SystemRowStep,
        Self::SystemShortcutColGap,
        Self::SystemShortcutRowStep,
    ];

    pub const fn meta(self) -> (&'static str, f32, f32, f32, UiNumUnit) {
        use UiNumUnit::*;
        match self {
            // Opacity
            Self::DrawerBgAlpha => ("드로어", 0.05, 0.20, 1.00, Percent),
            Self::ChatBgAlpha => ("대화", 0.05, 0.00, 1.00, Percent),
            Self::InputBgAlpha => ("입력창", 0.05, 0.00, 1.00, Percent),
            Self::OutputBgAlpha => ("답변", 0.05, 0.00, 1.00, Percent),
            // Drawer & Header
            Self::InnerPad => ("안쪽 여백", 2.0, 0.0, 64.0, Px),
            Self::HeaderH => ("헤더 높이", 2.0, 20.0, 64.0, Px),
            Self::TitleFontSize => ("제목 크기", 0.5, 10.0, 28.0, Px),
            Self::PillFontSize => ("라벨 크기", 0.5, 9.0, 22.0, Px),
            Self::FocusW => ("포커스 버튼 폭", 4.0, 32.0, 140.0, Px),
            Self::TabsGap => ("탭 간격", 2.0, 0.0, 32.0, Px),
            Self::TabsH => ("탭 높이", 2.0, 20.0, 56.0, Px),
            Self::TabFontSize => ("탭 글자 크기", 0.5, 9.0, 24.0, Px),
            Self::BodyGap => ("본문 간격", 2.0, 0.0, 48.0, Px),
            // Chat & Input
            Self::InputH => ("입력창 높이", 10.0, 40.0, 300.0, Px),
            Self::InputFontSize => ("입력 글자 크기", 0.5, 9.0, 24.0, Px),
            Self::InputPadding => ("입력창 여백", 2.0, 0.0, 36.0, Px),
            Self::InputGap => ("입력창 간격", 2.0, 0.0, 28.0, Px),
            Self::InputRadius => ("입력창 모서리", 1.0, 0.0, 32.0, Px),
            Self::SendW => ("전송 버튼 폭", 2.0, 20.0, 120.0, Px),
            Self::SendH => ("전송 버튼 높이", 2.0, 20.0, 80.0, Px),
            Self::SendFontSize => ("전송 글자 크기", 0.5, 9.0, 24.0, Px),
            Self::SendRadius => ("전송 모서리", 1.0, 0.0, 28.0, Px),
            Self::OutputFontSize => ("답변 글자 크기", 0.5, 9.0, 24.0, Px),
            Self::OutputPadding => ("답변 여백", 1.0, 0.0, 36.0, Px),
            Self::FeedMaxWidth => ("대화 최대 폭", 50.0, 400.0, 2400.0, Px),
            Self::FeedAlign => ("대화 정렬", 0.1, 0.0, 1.0, Decimal2),
            Self::UserBubbleRatio => ("내 메시지 폭", 0.02, 0.30, 1.00, Percent),
            Self::OutputRadius => ("답변 모서리", 1.0, 0.0, 32.0, Px),
            Self::ChatMarginY => ("메시지 간격", 2.0, 0.0, 64.0, Px),
            // Keymap
            Self::KeymapMarginX => ("좌우 여백", 2.0, 0.0, 200.0, Px),
            Self::KeymapMarginBottom => ("하단 여백", 2.0, 0.0, 100.0, Px),
            Self::KeymapHeightScale => ("높이 배율", 0.05, 0.50, 2.50, Decimal2),
            Self::KeymapPlatePad => ("키판 여백", 1.0, 0.0, 40.0, Px),
            Self::KeymapBezelThickness => ("테두리 두께", 1.0, 0.0, 24.0, Px),
            Self::KeymapBezelRadius => ("테두리 곡률", 1.0, 0.0, 24.0, Px),
            Self::KeymapKeyGap => ("키 간격", 0.2, 0.0, 16.0, Decimal2),
            Self::KeymapKeyRadius => ("키 모서리", 0.5, 0.0, 16.0, Decimal2),
            Self::KeymapNoiseStrength => ("질감 강도", 0.05, 0.00, 2.00, Decimal2),
            Self::KeymapLayerBarTopGap => ("레이어 위 여백", 4.0, 0.0, 160.0, Px),
            Self::KeymapLayerBarGap => ("레이어 간격", 1.0, 0.0, 24.0, Px),
            Self::KeymapLayerFontSize => ("레이어 글자 크기", 0.5, 8.0, 24.0, Px),
            // System
            Self::SystemSubBarH => ("하위 탭 높이", 2.0, 20.0, 48.0, Px),
            Self::SystemSubBodyGap => ("하위 탭 간격", 2.0, 0.0, 48.0, Px),
            Self::SystemSubPadX => ("하위 탭 여백", 4.0, 0.0, 200.0, Px),
            Self::SystemRowStep => ("행 높이", 2.0, 24.0, 64.0, Px),
            Self::SystemShortcutColGap => ("단축키 열 간격", 2.0, 0.0, 40.0, Px),
            Self::SystemShortcutRowStep => ("단축키 행 높이", 2.0, 24.0, 80.0, Px),
        }
    }

    pub const fn localized_label(self, lang: UiLanguage) -> &'static str {
        lang.pick(self.label(), match self {
            Self::DrawerBgAlpha => "Drawer",
            Self::ChatBgAlpha => "Chat",
            Self::InputBgAlpha => "Input",
            Self::OutputBgAlpha => "Reply",
            Self::InnerPad => "Padding",
            Self::HeaderH => "Header height",
            Self::TitleFontSize => "Title size",
            Self::PillFontSize => "Label size",
            Self::FocusW => "Focus width",
            Self::TabsGap => "Tab gap",
            Self::TabsH => "Tab height",
            Self::TabFontSize => "Tab text",
            Self::BodyGap => "Body gap",
            Self::InputH => "Input height",
            Self::InputFontSize => "Input text",
            Self::InputPadding => "Input padding",
            Self::InputGap => "Input gap",
            Self::InputRadius => "Input radius",
            Self::SendW => "Send width",
            Self::SendH => "Send height",
            Self::SendFontSize => "Send text",
            Self::SendRadius => "Send radius",
            Self::OutputFontSize => "Reply text",
            Self::OutputPadding => "Reply padding",
            Self::FeedMaxWidth => "Chat width",
            Self::FeedAlign => "Alignment",
            Self::UserBubbleRatio => "My messages",
            Self::OutputRadius => "Reply radius",
            Self::ChatMarginY => "Message gap",
            Self::KeymapMarginX => "Side margin",
            Self::KeymapMarginBottom => "Bottom margin",
            Self::KeymapHeightScale => "Height scale",
            Self::KeymapPlatePad => "Plate padding",
            Self::KeymapBezelThickness => "Frame width",
            Self::KeymapBezelRadius => "Frame radius",
            Self::KeymapKeyGap => "Key gap",
            Self::KeymapKeyRadius => "Key radius",
            Self::KeymapNoiseStrength => "Texture",
            Self::KeymapLayerBarTopGap => "Layer margin",
            Self::KeymapLayerBarGap => "Layer gap",
            Self::KeymapLayerFontSize => "Layer text",
            Self::SystemSubBarH => "Tab height",
            Self::SystemSubBodyGap => "Tab gap",
            Self::SystemSubPadX => "Side padding",
            Self::SystemRowStep => "Row height",
            Self::SystemShortcutColGap => "Column gap",
            Self::SystemShortcutRowStep => "Shortcut row",
        })
    }

    pub const fn label(self) -> &'static str {
        self.meta().0
    }

    fn slot_mut(self, cfg: &mut UiConfig) -> &mut f32 {
        match self {
            Self::DrawerBgAlpha => &mut cfg.drawer_bg_alpha,
            Self::ChatBgAlpha => &mut cfg.chat_bg_alpha,
            Self::InputBgAlpha => &mut cfg.input_bg_alpha,
            Self::OutputBgAlpha => &mut cfg.output_bg_alpha,
            Self::InnerPad => &mut cfg.inner_pad,
            Self::HeaderH => &mut cfg.header_h,
            Self::TitleFontSize => &mut cfg.title_font_size,
            Self::PillFontSize => &mut cfg.pill_font_size,
            Self::FocusW => &mut cfg.focus_w,
            Self::TabsGap => &mut cfg.tabs_gap,
            Self::TabsH => &mut cfg.tabs_h,
            Self::TabFontSize => &mut cfg.tab_font_size,
            Self::BodyGap => &mut cfg.body_gap,
            Self::InputH => &mut cfg.input_h,
            Self::InputFontSize => &mut cfg.input_font_size,
            Self::InputPadding => &mut cfg.input_padding,
            Self::InputGap => &mut cfg.input_gap,
            Self::InputRadius => &mut cfg.input_radius,
            Self::SendW => &mut cfg.send_w,
            Self::SendH => &mut cfg.send_h,
            Self::SendFontSize => &mut cfg.send_font_size,
            Self::SendRadius => &mut cfg.send_radius,
            Self::OutputFontSize => &mut cfg.output_font_size,
            Self::OutputPadding => &mut cfg.output_padding,
            Self::FeedMaxWidth => &mut cfg.feed_max_width,
            Self::FeedAlign => &mut cfg.feed_align,
            Self::UserBubbleRatio => &mut cfg.user_bubble_ratio,
            Self::OutputRadius => &mut cfg.output_radius,
            Self::ChatMarginY => &mut cfg.chat_margin_y,
            Self::KeymapMarginX => &mut cfg.keymap.margin_x,
            Self::KeymapMarginBottom => &mut cfg.keymap.margin_bottom,
            Self::KeymapHeightScale => &mut cfg.keymap.height_scale,
            Self::KeymapPlatePad => &mut cfg.keymap.plate_pad,
            Self::KeymapBezelThickness => &mut cfg.keymap.bezel_thickness,
            Self::KeymapBezelRadius => &mut cfg.keymap.bezel_radius,
            Self::KeymapKeyGap => &mut cfg.keymap.key_gap,
            Self::KeymapKeyRadius => &mut cfg.keymap.key_radius,
            Self::KeymapNoiseStrength => &mut cfg.keymap.noise_strength,
            Self::KeymapLayerBarTopGap => &mut cfg.keymap.layer_bar_top_gap,
            Self::KeymapLayerBarGap => &mut cfg.keymap.layer_bar_gap,
            Self::KeymapLayerFontSize => &mut cfg.keymap.layer_font_size,
            Self::SystemSubBarH => &mut cfg.system.sub_bar_h,
            Self::SystemSubBodyGap => &mut cfg.system.sub_body_gap,
            Self::SystemSubPadX => &mut cfg.system.sub_pad_x,
            Self::SystemRowStep => &mut cfg.system.row_step,
            Self::SystemShortcutColGap => &mut cfg.system.shortcut_col_gap,
            Self::SystemShortcutRowStep => &mut cfg.system.shortcut_row_step,
        }
    }

    pub fn get(self, cfg: &UiConfig) -> f32 {
        match self {
            Self::DrawerBgAlpha => cfg.drawer_bg_alpha,
            Self::ChatBgAlpha => cfg.chat_bg_alpha,
            Self::InputBgAlpha => cfg.input_bg_alpha,
            Self::OutputBgAlpha => cfg.output_bg_alpha,
            Self::InnerPad => cfg.inner_pad,
            Self::HeaderH => cfg.header_h,
            Self::TitleFontSize => cfg.title_font_size,
            Self::PillFontSize => cfg.pill_font_size,
            Self::FocusW => cfg.focus_w,
            Self::TabsGap => cfg.tabs_gap,
            Self::TabsH => cfg.tabs_h,
            Self::TabFontSize => cfg.tab_font_size,
            Self::BodyGap => cfg.body_gap,
            Self::InputH => cfg.input_h,
            Self::InputFontSize => cfg.input_font_size,
            Self::InputPadding => cfg.input_padding,
            Self::InputGap => cfg.input_gap,
            Self::InputRadius => cfg.input_radius,
            Self::SendW => cfg.send_w,
            Self::SendH => cfg.send_h,
            Self::SendFontSize => cfg.send_font_size,
            Self::SendRadius => cfg.send_radius,
            Self::OutputFontSize => cfg.output_font_size,
            Self::OutputPadding => cfg.output_padding,
            Self::FeedMaxWidth => cfg.feed_max_width,
            Self::FeedAlign => cfg.feed_align,
            Self::UserBubbleRatio => cfg.user_bubble_ratio,
            Self::OutputRadius => cfg.output_radius,
            Self::ChatMarginY => cfg.chat_margin_y,
            Self::KeymapMarginX => cfg.keymap.margin_x,
            Self::KeymapMarginBottom => cfg.keymap.margin_bottom,
            Self::KeymapHeightScale => cfg.keymap.height_scale,
            Self::KeymapPlatePad => cfg.keymap.plate_pad,
            Self::KeymapBezelThickness => cfg.keymap.bezel_thickness,
            Self::KeymapBezelRadius => cfg.keymap.bezel_radius,
            Self::KeymapKeyGap => cfg.keymap.key_gap,
            Self::KeymapKeyRadius => cfg.keymap.key_radius,
            Self::KeymapNoiseStrength => cfg.keymap.noise_strength,
            Self::KeymapLayerBarTopGap => cfg.keymap.layer_bar_top_gap,
            Self::KeymapLayerBarGap => cfg.keymap.layer_bar_gap,
            Self::KeymapLayerFontSize => cfg.keymap.layer_font_size,
            Self::SystemSubBarH => cfg.system.sub_bar_h,
            Self::SystemSubBodyGap => cfg.system.sub_body_gap,
            Self::SystemSubPadX => cfg.system.sub_pad_x,
            Self::SystemRowStep => cfg.system.row_step,
            Self::SystemShortcutColGap => cfg.system.shortcut_col_gap,
            Self::SystemShortcutRowStep => cfg.system.shortcut_row_step,
        }
    }

    /// Bound layout inputs to the editor range without changing the saved value.
    pub fn layout_value(self, cfg: &UiConfig) -> f32 {
        let (_, _, min, max, _) = self.meta();
        self.get(cfg).clamp(min, max)
    }

    pub fn step(self, cfg: &mut UiConfig, dir: i8) {
        let (_, step, min, max, _) = self.meta();
        let slot = self.slot_mut(cfg);
        let raw = *slot + (dir as f32) * step;
        let rounded = (raw * 100.0).round() / 100.0;
        *slot = rounded.clamp(min, max);
    }

    pub fn format_value(self, cfg: &UiConfig) -> String {
        let v = self.get(cfg);
        match self.meta().4 {
            UiNumUnit::Percent => format!("{}%", (v * 100.0).round() as i32),
            UiNumUnit::Px => {
                if (v - v.round()).abs() < 0.05 {
                    format!("{:.0}px", v)
                } else {
                    format!("{:.1}px", v)
                }
            }
            UiNumUnit::Decimal2 => format!("{:.2}", v),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiColorField {
    // colors.*
    BgBase,
    BgElevated,
    BgSurfaceHigh,
    BgChat,
    BorderColor,
    AccentColor,
    SuccessColor,
    WarningColor,
    DangerColor,
    TextPrimary,
    TextSecondary,
    TextAccent,
    // keymap.*
    KeymapBezelColor,
    KeymapPlateColor,
    KeymapAlphaTop,
    KeymapAlphaSkirt,
    KeymapModTop,
    KeymapModSkirt,
    KeymapAccentTop,
    KeymapAccentSkirt,
    KeymapLegendColor,
    KeymapLegendMod,
    KeymapLegendAccent,
}

impl UiColorField {
    pub const THEME_FIELDS: &[Self] = &[
        Self::BgBase,
        Self::BgElevated,
        Self::BgSurfaceHigh,
        Self::BgChat,
        Self::BorderColor,
        Self::AccentColor,
        Self::SuccessColor,
        Self::WarningColor,
        Self::DangerColor,
        Self::TextPrimary,
        Self::TextSecondary,
        Self::TextAccent,
    ];

    pub const KEYMAP_FIELDS: &[Self] = &[
        Self::KeymapBezelColor,
        Self::KeymapPlateColor,
        Self::KeymapAlphaTop,
        Self::KeymapAlphaSkirt,
        Self::KeymapModTop,
        Self::KeymapModSkirt,
        Self::KeymapAccentTop,
        Self::KeymapAccentSkirt,
        Self::KeymapLegendColor,
        Self::KeymapLegendMod,
        Self::KeymapLegendAccent,
    ];

    pub const fn localized_label(self, lang: UiLanguage) -> &'static str {
        lang.pick(self.label(), match self {
            Self::BgBase => "Background",
            Self::BgElevated => "Panel",
            Self::BgSurfaceHigh => "Selection",
            Self::BgChat => "Chat",
            Self::BorderColor => "Border",
            Self::AccentColor => "Accent",
            Self::SuccessColor => "Success",
            Self::WarningColor => "Warning",
            Self::DangerColor => "Danger",
            Self::TextPrimary => "Text",
            Self::TextSecondary => "Secondary",
            Self::TextAccent => "Accent text",
            Self::KeymapBezelColor => "Key frame",
            Self::KeymapPlateColor => "Key plate",
            Self::KeymapAlphaTop => "Key top",
            Self::KeymapAlphaSkirt => "Key side",
            Self::KeymapModTop => "Modifier top",
            Self::KeymapModSkirt => "Modifier side",
            Self::KeymapAccentTop => "Accent top",
            Self::KeymapAccentSkirt => "Accent side",
            Self::KeymapLegendColor => "Key label",
            Self::KeymapLegendMod => "Modifier label",
            Self::KeymapLegendAccent => "Accent label",
        })
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::BgBase => "기본 배경",
            Self::BgElevated => "패널 배경",
            Self::BgSurfaceHigh => "선택 배경",
            Self::BgChat => "대화 배경",
            Self::BorderColor => "경계선",
            Self::AccentColor => "강조",
            Self::SuccessColor => "성공",
            Self::WarningColor => "주의",
            Self::DangerColor => "위험",
            Self::TextPrimary => "기본 글씨",
            Self::TextSecondary => "보조 글씨",
            Self::TextAccent => "강조 글씨",
            Self::KeymapBezelColor => "키보드 테두리",
            Self::KeymapPlateColor => "키판",
            Self::KeymapAlphaTop => "문자키 윗면",
            Self::KeymapAlphaSkirt => "문자키 측면",
            Self::KeymapModTop => "기능키 윗면",
            Self::KeymapModSkirt => "기능키 측면",
            Self::KeymapAccentTop => "강조키 윗면",
            Self::KeymapAccentSkirt => "강조키 측면",
            Self::KeymapLegendColor => "문자키 글씨",
            Self::KeymapLegendMod => "기능키 글씨",
            Self::KeymapLegendAccent => "강조키 글씨",
        }
    }

    pub const fn is_theme_color(self) -> bool {
        matches!(
            self,
            Self::BgBase
                | Self::BgElevated
                | Self::BgSurfaceHigh
                | Self::BgChat
                | Self::BorderColor
                | Self::AccentColor
                | Self::SuccessColor
                | Self::WarningColor
                | Self::DangerColor
                | Self::TextPrimary
                | Self::TextSecondary
                | Self::TextAccent
        )
    }

    pub fn get(self, cfg: &UiConfig) -> &str {
        match self {
            Self::BgBase => &cfg.colors.bg_base,
            Self::BgElevated => &cfg.colors.bg_elevated,
            Self::BgSurfaceHigh => &cfg.colors.bg_surface_high,
            Self::BgChat => &cfg.colors.bg_chat,
            Self::BorderColor => &cfg.colors.border_color,
            Self::AccentColor => &cfg.colors.accent_color,
            Self::SuccessColor => &cfg.colors.success_color,
            Self::WarningColor => &cfg.colors.warning_color,
            Self::DangerColor => &cfg.colors.danger_color,
            Self::TextPrimary => &cfg.colors.text_primary,
            Self::TextSecondary => &cfg.colors.text_secondary,
            Self::TextAccent => &cfg.colors.text_accent,
            Self::KeymapBezelColor => &cfg.keymap.bezel_color,
            Self::KeymapPlateColor => &cfg.keymap.plate_color,
            Self::KeymapAlphaTop => &cfg.keymap.alpha_top,
            Self::KeymapAlphaSkirt => &cfg.keymap.alpha_skirt,
            Self::KeymapModTop => &cfg.keymap.mod_top,
            Self::KeymapModSkirt => &cfg.keymap.mod_skirt,
            Self::KeymapAccentTop => &cfg.keymap.accent_top,
            Self::KeymapAccentSkirt => &cfg.keymap.accent_skirt,
            Self::KeymapLegendColor => &cfg.keymap.legend_color,
            Self::KeymapLegendMod => &cfg.keymap.legend_mod,
            Self::KeymapLegendAccent => &cfg.keymap.legend_accent,
        }
    }

    pub fn set(self, cfg: &mut UiConfig, value: String) {
        let slot = match self {
            Self::BgBase => &mut cfg.colors.bg_base,
            Self::BgElevated => &mut cfg.colors.bg_elevated,
            Self::BgSurfaceHigh => &mut cfg.colors.bg_surface_high,
            Self::BgChat => &mut cfg.colors.bg_chat,
            Self::BorderColor => &mut cfg.colors.border_color,
            Self::AccentColor => &mut cfg.colors.accent_color,
            Self::SuccessColor => &mut cfg.colors.success_color,
            Self::WarningColor => &mut cfg.colors.warning_color,
            Self::DangerColor => &mut cfg.colors.danger_color,
            Self::TextPrimary => &mut cfg.colors.text_primary,
            Self::TextSecondary => &mut cfg.colors.text_secondary,
            Self::TextAccent => &mut cfg.colors.text_accent,
            Self::KeymapBezelColor => &mut cfg.keymap.bezel_color,
            Self::KeymapPlateColor => &mut cfg.keymap.plate_color,
            Self::KeymapAlphaTop => &mut cfg.keymap.alpha_top,
            Self::KeymapAlphaSkirt => &mut cfg.keymap.alpha_skirt,
            Self::KeymapModTop => &mut cfg.keymap.mod_top,
            Self::KeymapModSkirt => &mut cfg.keymap.mod_skirt,
            Self::KeymapAccentTop => &mut cfg.keymap.accent_top,
            Self::KeymapAccentSkirt => &mut cfg.keymap.accent_skirt,
            Self::KeymapLegendColor => &mut cfg.keymap.legend_color,
            Self::KeymapLegendMod => &mut cfg.keymap.legend_mod,
            Self::KeymapLegendAccent => &mut cfg.keymap.legend_accent,
        };
        *slot = value;
    }
}
