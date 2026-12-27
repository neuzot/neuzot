use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use std::{fs, io};

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct UiColors {
    pub use_custom_colors: bool,
    pub bg_base: String,
    pub bg_elevated: String,
    pub bg_surface_high: String,
    pub bg_chat: String,
    pub border_color: String,
    pub accent_color: String,
    pub success_color: String,
    pub warning_color: String,
    pub danger_color: String,
    pub text_primary: String,
    pub text_secondary: String,
    pub text_accent: String,
}

impl Default for UiColors {
    fn default() -> Self {
        Self {
            use_custom_colors: false,
            bg_base: "rgba(20, 19, 28, 0.58)".to_string(),
            bg_elevated: "rgba(232, 226, 248, 0.08)".to_string(),
            bg_surface_high: "rgba(32, 30, 44, 0.90)".to_string(),
            bg_chat: "rgba(22, 21, 30, 0.56)".to_string(),
            border_color: "rgba(232, 226, 248, 0.15)".to_string(),
            accent_color: "#D0BCFF".to_string(),
            success_color: "#81C995".to_string(),
            warning_color: "#FDD663".to_string(),
            danger_color: "#F28B82".to_string(),
            text_primary: "#E6E0E9".to_string(),
            text_secondary: "#CAC4D0".to_string(),
            text_accent: "#D0BCFF".to_string(),
        }
    }
}

pub const UI_CONFIG_SCHEMA: u32 = 1;

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct KeymapUiConfig {
    pub margin_x: f32,
    pub margin_bottom: f32,
    pub height_scale: f32,
    pub plate_pad: f32,
    pub bezel_thickness: f32,
    pub bezel_radius: f32,
    pub key_gap: f32,
    pub key_radius: f32,
    pub noise_strength: f32,
    pub layer_bar_top_gap: f32,
    pub layer_bar_gap: f32,
    pub layer_font_size: f32,
    pub bezel_color: String,
    pub plate_color: String,
    pub alpha_top: String,
    pub alpha_skirt: String,
    pub mod_top: String,
    pub mod_skirt: String,
    pub accent_top: String,
    pub accent_skirt: String,
    pub legend_color: String,
    pub legend_mod: String,
    pub legend_accent: String,
}

impl Default for KeymapUiConfig {
    fn default() -> Self {
        Self {
            margin_x: 50.0,
            margin_bottom: 16.0,
            height_scale: 1.5,
            plate_pad: 7.0,
            bezel_thickness: 5.0,
            bezel_radius: 9.0,
            key_gap: 2.2,
            key_radius: 4.8,
            noise_strength: 0.75,
            layer_bar_top_gap: 80.0,
            layer_bar_gap: 2.0,
            layer_font_size: 11.5,
            bezel_color: "#E8C4B8".to_string(),
            plate_color: "#2F2725".to_string(),
            alpha_top: "#3B3737".to_string(),
            alpha_skirt: "#282525".to_string(),
            mod_top: "#322F2F".to_string(),
            mod_skirt: "#222020".to_string(),
            accent_top: "#E8C4B8".to_string(),
            accent_skirt: "#BA9D93".to_string(),
            legend_color: "#E8C4B8".to_string(),
            legend_mod: "#DAB8AD".to_string(),
            legend_accent: "#2F2725".to_string(),
        }
    }
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct SystemUiConfig {
    pub sub_bar_h: f32,
    pub sub_body_gap: f32,
    pub sub_pad_x: f32,
    pub row_step: f32,
    pub shortcut_col_gap: f32,
    pub shortcut_row_step: f32,
}

impl Default for SystemUiConfig {
    fn default() -> Self {
        Self {
            sub_bar_h: neuzot_ui::shell::ShellMetrics::BUTTON,
            sub_body_gap: 8.0,
            sub_pad_x: 0.0,
            row_step: 36.0,
            shortcut_col_gap: 10.0,
            shortcut_row_step: 46.0,
        }
    }
}

pub use neuzot_ui::UiLanguage;

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct UiConfig {
    pub language: UiLanguage,
    pub schema_version: u32,
    pub inner_pad: f32,
    pub header_h: f32,
    pub title_font_size: f32,
    pub pill_font_size: f32,
    pub focus_w: f32,
    pub tabs_gap: f32,
    pub tabs_h: f32,
    pub tab_font_size: f32,
    pub body_gap: f32,
    pub input_h: f32,
    pub input_font_size: f32,
    pub input_padding: f32,
    pub input_gap: f32,
    pub input_radius: f32,
    pub send_w: f32,
    pub send_h: f32,
    pub send_font_size: f32,
    pub send_radius: f32,
    pub output_font_size: f32,
    pub output_padding: f32,
    pub feed_max_width: f32,
    pub feed_align: f32,
    pub user_bubble_ratio: f32,
    pub output_radius: f32,
    pub chat_margin_y: f32,
    pub drawer_bg_alpha: f32,
    pub chat_bg_alpha: f32,
    pub input_bg_alpha: f32,
    pub output_bg_alpha: f32,
    pub ai_hero_words: Vec<String>,
    pub ai_hero_loop_refresh: bool,
    pub colors: UiColors,
    pub keymap: KeymapUiConfig,
    pub system: SystemUiConfig,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            language: UiLanguage::default(),
            schema_version: UI_CONFIG_SCHEMA,
            inner_pad: 14.0,
            header_h: 30.0,
            title_font_size: neuzot_ui::shell::ShellMetrics::HEADING,
            pill_font_size: neuzot_ui::shell::ShellMetrics::BODY,
            focus_w: 72.0,
            tabs_gap: 12.0,
            tabs_h: neuzot_ui::shell::ShellMetrics::FIELD,
            tab_font_size: 14.5,
            body_gap: 14.0,
            input_h: 88.0,
            input_font_size: 13.0,
            input_padding: 14.0,
            input_gap: 8.0,
            input_radius: 14.0,
            send_w: 78.0,
            send_h: 52.0,
            send_font_size: 15.0,
            send_radius: 14.0,
            output_font_size: 12.0,
            output_padding: 14.0,
            feed_max_width: 1200.0,
            feed_align: 0.5,
            user_bubble_ratio: 0.78,
            output_radius: 14.0,
            chat_margin_y: 10.0,
            drawer_bg_alpha: 0.90,
            chat_bg_alpha: 0.88,
            input_bg_alpha: 0.45,
            output_bg_alpha: 0.42,
            ai_hero_words: vec!["Welcome to the Matrix, Neo.".to_string()],
            ai_hero_loop_refresh: true,
            colors: UiColors::default(),
            keymap: KeymapUiConfig::default(),
            system: SystemUiConfig::default(),
        }
    }
}

pub fn ui_config_path() -> PathBuf {
    UiLanguage::config_path()
}

fn validate(raw: &Value) -> io::Result<UiConfig> {
    use serde::Deserialize;
    if !raw.is_object() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let cfg = UiConfig::deserialize(raw).map_err(|_| io::ErrorKind::InvalidData)?;
    if cfg.schema_version > UI_CONFIG_SCHEMA {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("unsupported UI schema v{}", cfg.schema_version),
        ));
    }
    Ok(cfg)
}

fn read_document(path: &Path) -> io::Result<Value> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| io::ErrorKind::InvalidData.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e),
    }
}

fn save_to(user: &Path, legacy: &Path, cfg: &UiConfig) -> io::Result<()> {
    super::update_json(user.to_owned(), |raw| {
        // Import once under the destination lock. Even an empty object in the
        // new location supersedes the old settings. Preserve nested extensions.
        if !user.try_exists()? {
            *raw = read_document(legacy)?;
        }
        validate(raw)?;
        super::merge_config(raw, serde_json::to_value(cfg)?);
        Ok(())
    })
}

pub fn save_ui_config(cfg: &UiConfig) -> Option<SystemTime> {
    let user = UiLanguage::user_config_path();
    if let Err(e) = save_to(&user, &UiLanguage::legacy_config_path(), cfg) {
        eprintln!("could not save {} ({})", user.display(), e.kind());
        return None;
    }
    fs::metadata(&user).and_then(|m| m.modified()).ok()
}

pub fn load_ui_config() -> (UiConfig, Option<SystemTime>) {
    use std::sync::OnceLock;

    let path = ui_config_path();
    let mtime = fs::metadata(&path).and_then(|m| m.modified()).ok();
    let cfg = read_document(&path)
        .and_then(|raw| validate(&raw))
        .unwrap_or_else(|e| {
            static WARNED: OnceLock<()> = OnceLock::new();
            WARNED.get_or_init(|| {
                eprintln!("cannot read {} ({e}), using UI defaults", path.display());
            });
            UiConfig::default()
        });
    (cfg, mtime)
}

impl UiConfig {
    /// Inspect only typed numbers, switches and the language enum. Personal
    /// text, color strings and unrecognized extension fields stay private.
    pub fn settings_cli(args: &[String]) -> Result<(), String> {
        let path = ui_config_path();
        let key = match args {
            [flag] if flag == "--path" => {
                println!("{}", path.display());
                return Ok(());
            }
            [flag] if flag == "--list" => None,
            [flag, key] if flag == "--get" => Some(key.as_str()),
            _ => return Err("usage: --path | --list | --get KEY".into()),
        };
        for row in preferences(&path, &UiLanguage::user_config_path(), key)? {
            println!("{row}");
        }
        Ok(())
    }
}

fn preferences(path: &Path, user: &Path, key: Option<&str>) -> Result<Vec<Value>, String> {
    let raw = read_document(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let cfg = validate(&raw).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut rows = vec![];
    let mut emit = |name: &str, value: &Value| {
        if key.is_none_or(|key| key == name)
            && name != "schema_version"
            && (name == "language" || value.is_number() || value.is_boolean())
        {
            rows.push(json!({
                "key": name, "value": value,
                "source": path.to_string_lossy(), "user_path": user.to_string_lossy(),
            }));
        }
    };
    if let Value::Object(fields) = json!(cfg) {
        for (name, value) in fields {
            if let Value::Object(group) = &value {
                for (item, value) in group {
                    emit(&format!("{name}.{item}"), value);
                }
            } else {
                emit(&name, &value);
            }
        }
    }
    if rows.is_empty() {
        return Err("unknown UI setting (see --list)".into());
    }
    Ok(rows)
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_edits_import_legacy_ui_and_preserve_extensions() {
        let dir = std::env::temp_dir().join(format!("ui-edit-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let legacy = dir.join("ui.json");
        let user = dir.join("Shell/Drawer/ui.json");
        let raw = json!({
            "language": "en", "inner_pad": 29.0, "ai_hero_words": ["private"],
            "colors": {"use_custom_colors": true, "extension": 12},
            "command": "private"
        });
        fs::write(&legacy, raw.to_string()).unwrap();
        let rows = preferences(&legacy, &user, None).unwrap();
        assert!(!user.parent().unwrap().exists());
        assert!(!json!(rows).to_string().contains("private"));
        assert!(preferences(&legacy, &user, Some("colors.extension")).is_err());
        let row = preferences(&legacy, &user, Some("colors.use_custom_colors")).unwrap();
        assert_eq!(row[0]["source"], json!(legacy));
        assert_eq!(row[0]["user_path"], json!(user));
        assert_eq!(row[0]["value"], true);

        let mut cfg = validate(&raw).unwrap();
        cfg.language = UiLanguage::Ko;
        save_to(&user, &legacy, &cfg).unwrap();
        let saved = read_document(&user).unwrap();
        assert_eq!(saved["language"], "ko");
        assert_eq!(saved["inner_pad"], 29.0);
        assert_eq!(saved["colors"]["extension"], 12);
        assert_eq!(saved["ai_hero_words"], raw["ai_hero_words"]);
        assert_eq!(read_document(&legacy).unwrap(), raw);

        fs::write(&user, "{}").unwrap();
        save_to(&user, &legacy, &UiConfig::default()).unwrap();
        assert!(read_document(&user).unwrap().get("command").is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn invalid_and_newer_ui_files_cannot_be_replaced_by_defaults() {
        let dir = std::env::temp_dir().join(format!("ui-invalid-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let legacy = dir.join("ui.json");
        let user = dir.join("Shell/Drawer/ui.json");
        for raw in [
            "{",
            r#"{"schema_version":99}"#,
            r#"{"inner_pad":"private"}"#,
        ] {
            fs::write(&legacy, raw).unwrap();
            assert!(save_to(&user, &legacy, &UiConfig::default()).is_err());
            assert!(!user.exists());
            fs::write(&user, raw).unwrap();
            assert!(save_to(&user, &legacy, &UiConfig::default()).is_err());
            assert_eq!(fs::read_to_string(&user).unwrap(), raw);
            fs::remove_file(&user).unwrap();
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ui_config_defaults_and_partial_json_round_trip() {
        let def = UiConfig::default();
        assert_eq!(def.schema_version, UI_CONFIG_SCHEMA);

        let partial = r#"{"header_h": 42.0, "colors": {"use_custom_colors": true}}"#;
        let parsed: UiConfig = serde_json::from_str(partial).unwrap();
        assert_eq!(parsed.header_h, 42.0);
        assert_eq!(parsed.language, UiLanguage::Ko);
        let mut config = parsed.clone();
        config.language = UiLanguage::En;
        let json = serde_json::to_string(&config).unwrap();
        assert_eq!(serde_json::from_str::<UiConfig>(&json).unwrap().language, UiLanguage::En);
        assert_eq!(parsed.inner_pad, def.inner_pad);
        assert!(parsed.colors.use_custom_colors);
        assert_eq!(parsed.colors.accent_color, def.colors.accent_color);
    }

    #[test]
    fn ui_num_and_color_fields_step_and_round_trip() {
        let mut cfg = UiConfig::default();
        let before = UiNumField::DrawerBgAlpha.get(&cfg);
        UiNumField::DrawerBgAlpha.step(&mut cfg, -1);
        assert!((UiNumField::DrawerBgAlpha.get(&cfg) - (before - 0.05)).abs() < 0.001);

        UiNumField::FeedMaxWidth.step(&mut cfg, 1);
        assert_eq!(UiNumField::FeedMaxWidth.get(&cfg), 1250.0);

        UiColorField::AccentColor.set(&mut cfg, "#ABCDEF".to_string());
        assert_eq!(UiColorField::AccentColor.get(&cfg), "#ABCDEF");
        assert!(UiColorField::AccentColor.is_theme_color());
        assert!(!UiColorField::KeymapBezelColor.is_theme_color());
    }
}

