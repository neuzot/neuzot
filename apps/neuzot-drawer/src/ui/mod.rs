pub mod ai_tab;
pub mod apps_tab;
pub mod files_tab;
pub mod control_center;
pub mod layout;
pub mod locus;
pub mod markdown;
pub(crate) mod memo_tab;
pub mod modals;
pub mod popover;
mod request;
pub mod system_tab;
pub mod tabs;
mod workspace;
pub(crate) mod dashboard;
pub mod translate_tab;

pub use neuzot_ui::glass::TextMeasurer;

use crate::renderer::{CapsuleInstance, IconItem, TextAlign, TextItem};
use crate::theme::Theme;

/// Computes the display byte range of an active selection accounting for IME preedit insertion.
pub fn selection_range_for_display(
    buf: &rice_input::InputBuffer,
    preedit: &str,
) -> Option<(usize, usize)> {
    let (s, e) = buf.selection_range()?;
    let pre_len = preedit.len();
    if pre_len == 0 {
        return Some((s, e));
    }
    let c = rice_input::clamp_cursor(&buf.text, buf.cursor);
    let adj = |idx: usize| if idx >= c { idx + pre_len } else { idx };
    Some((adj(s), adj(e)))
}

#[derive(Debug, Clone)]
pub struct HitBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub action: ClickAction,
}

impl HitBox {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickAction {
    ScrollBar(crate::state::scrollbar::ScrollBar),
    SelectTab(usize),
    Files(crate::state::files::Action),
    ToggleTheme,
    ToggleLightDark,
    ToggleDrawerSide,
    CycleWorkspace,
    Workspace(usize),
    BeginMove(u64),
    MoveHere(u64, usize),
    MapFocus(u64),
    ToggleCompact,
    ToggleSidebar,
    MenuLocus,
    SidebarPage(crate::state::control_state::SidebarPage),
    Calendar(crate::state::calendar::Navigation),
    SidebarAlerts,
    SidebarNotification(crate::state::control_state::NotificationKey),
    ControlNotification(crate::state::control_state::NotificationKey),
    OpenDashboard,
    Git(crate::state::git_files::Action),
    OpenActivity,
    ActivityTask(u64),
    DashboardPage(crate::state::control_state::DashboardPage),
    Quota(crate::services::quota::Command),
    DashboardPeriod(bool),
    DashboardBucket(usize),
    DashboardOffset(usize),
    CloseDashboard,
    CycleLayout,
    OpenSidebarMenu,
    MenuInspect,
    MenuInfo,
    MenuQuit,
    CloseInfoModal,
    ModalCard,
    SettingsToggleColorScheme,
    SettingsSyncMatugen,
    SettingsAccent(usize),
    SettingsFontDec,
    SettingsFontInc,
    SettingsCycleIconTheme,
    SettingsIconSizeDec,
    SettingsIconSizeInc,
    SettingsOpenConfig,
    SettingsWallpaperFocusInput,
    SettingsWallpaperApply,
    SettingsWallpaperPickFolder,
    SettingsWallpaperRefresh,
    SettingsWallpaperPick(usize),
    SettingsWordFocusInput,
    SettingsWordSave,
    SettingsWordEdit(usize),
    SettingsWordDelete(usize),
    SettingsToggleHeroLoop,
    SettingsCompCycleDecoration,
    SettingsCompCycleLayout,
    SettingsCompGapStep(i32),
    SettingsCompToggleBlur,
    LaunchApp(usize),
    AppsClearSearch,
    ShowApps,
    Memo(crate::state::memo::Action),
    MemoNew,
    MemoOpen(usize),
    MemoList,
    MemoRetry,
    AppsSetViewMode(crate::state::apps_state::AppsViewMode),
    SettingsFiles(crate::state::files::Preference),
    AiToggleSelector(crate::state::ai_state::AiSelector),
    AiPluginsPage(isize),
    AiSelectModel(usize),
    AiSelectSandbox(crate::services::ai_backend::CodexSandbox),
    AiToggleEffortMenu,
    AiSelectEffort(usize),
    AiSelectBackend(usize),
    AiToggleCmdPalette,
    AiAttachFile,
    AiRemoveAttachment(usize),
    AiClear,
    AiToggleHistory,
    AiLoadSession(usize),
    AiDeleteSession(usize),
    AiSendOrStop,
    Request(crate::state::request::Action),
    AiQuickPrompt(usize),
    AiInsertSkill(usize),
    AiPalettePage(isize),
    AiAuthOpenUrl,
    AiAuthInjectClipboard,
    AiAuthOpenTerminal,
    AiAuthDismiss,
    CopyAiMessage(usize),
    CopyCodeBlock(usize, usize),
    CopyToTerminal(usize, usize),
    TranslateToggleMode,
    TranslateCycleTarget,
    TranslateCycleTone,
    TranslateToggleAlt,
    TranslateToggleHistory,
    TranslateToggleSettings,
    TranslateToggleGlossary,
    PopupCycleMode,
    PopupCycleTarget,
    PopupCycleTone,
    PopupToggleAlt,
    PopupToggleGlossary,
    PopupToggleLargeChrome,
    PopupFontDec,
    PopupFontInc,
    PopupSizeCycle,
    TranslateGlossaryAddCurrent,
    TranslateGlossaryRemove(usize),
    TranslateClear,
    TranslateSwap,
    TranslatePaste,
    TranslateRun,
    TranslateRetryDeep,
    TranslateCopy,
    TranslateHistoryPick(usize),
    TranslateHistoryPage(usize),
    ClearKbdSearch,
    SetLanguage(crate::config::UiLanguage),
    KeyHub(crate::state::keyhub::Action),
    SetSystemSubTab(crate::state::kbd_state::SystemSubTab),
    SettingsPointer(crate::state::pointer::Action),
    SettingsToggleSection(u8),
    SettingsUiNumStep(crate::config::UiNumField, i8),
    SettingsToggleCustomColors,
    SettingsUiColorFocus(crate::config::UiColorField),
    SettingsUiColorCommit,
    SettingsUiColorCancel,
    TermRestart,
    TermJumpToLatest,
    TermNewSession,
    TermSelectSession(usize),
    TermCloseSession(usize),
    TermToggleSearch,
    SelectKbdLayer(usize),
    InspectKbdKey(usize),
    StepKbdRoute(bool),
    CopyKbdSource(usize),
    ToggleKbdMenu,
    SelectKeyboard(usize),
    RefreshKbdKeymap,
    OpenWindows,
    LocusFocusWindow(u64),
    LocusActivateRow(usize),
    LocusClose,
    LocusToggleScope,
    LocusToggleActions,
    LocusToggleInspector,
    LocusRunAction(usize),
    LocusMirrorPickSpace(usize),
    LocusCreateSpaceFocus(bool),
    LocusCreateSpaceSubmit,
    LocusCreateSpaceCancel,
    ControlRefresh,
    ControlSelectSection(usize),
    ControlActivateItem(usize),
    ControlAudioVol(u32, i32),
    ControlAudioMute(u32),
    ControlBrightnessUp,
    ControlBrightnessDown,
    ControlToggleWifi,
    ControlToggleBtPower,
    ControlToggleDnd,
    ControlClearNotifications,
    ControlMediaPrev,
    ControlMediaPlayPause,
    ControlMediaNext,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonStyle {
    /// 반투명 밝은 화이트 채움 + 다크 텍스트 (핵심 CTA)
    Primary,
    /// 투명 글래스 + 1px 헤어라인 보더 (보조 액션)
    Secondary,
    /// 은은한 표면 틴트 (`bg_elevated`, 빈 화면 칩 등)
    Subtle,
    /// 보더 없는 미니멀 텍스트/아이콘 칩 (상태 표시·유틸리티)
    Ghost,
}

/// Immediate-mode UI frame builder that keeps physical draw primitives and
/// logical hitboxes synchronized, with unified design tokens and hover interpolation.
pub struct UiFrame<'a> {
    pub scale: f32,
    pub theme: &'a Theme,
    pub hovered: Option<ClickAction>,
    pub hover_t: f32,
    pub radius_sm: f32,
    pub radius_md: f32,
    pub radius_lg: f32,
    pub border_w: f32,
    pub capsules: Vec<CapsuleInstance>,
    pub icons: Vec<IconItem>,
    pub texts: Vec<TextItem>,
    pub hitboxes: Vec<HitBox>,
}

impl<'a> UiFrame<'a> {
    pub fn new(scale: f32, theme: &'a Theme, hovered: Option<ClickAction>) -> Self {
        let s = scale.max(1.0);
        Self {
            scale: s,
            theme,
            hovered,
            hover_t: 1.0,
            radius_sm: 6.0 * s,
            radius_md: 10.0 * s,
            radius_lg: 12.0 * s,
            border_w: 1.0 * s,
            capsules: Vec::new(),
            icons: Vec::new(),
            texts: Vec::new(),
            hitboxes: Vec::new(),
        }
    }

    /// Draws a tinted Lucide SVG icon at physical pixel coordinates.
    pub fn lucide_icon(
        &mut self,
        name: &'static str,
        color: glyphon::Color,
        left: f32,
        top: f32,
        size: f32,
    ) {
        self.icons
            .push(IconItem::lucide(name, color, left, top, size));
    }

    /// One physical rect drives the hover surface, glyph and logical click target.
    pub fn ghost_icon_button(
        &mut self,
        metrics: &neuzot_ui::shell::ShellMetrics,
        rect: [f32; 4],
        icon: &'static str,
        idle: glyphon::Color,
        action: ClickAction,
    ) {
        let [x, y, w, h] = rect;
        let [left, top, size] = metrics.icon_bounds(rect);
        let hover = self.hover_factor(action, false);
        self.surface(
            x, y, w, h, self.radius_sm, 0.0, [0.0; 4],
            self.theme.hairline_border, 0.0, hover,
        );
        let color = if self.is_hovered(action) { self.theme.text_primary } else { idle };
        self.lucide_icon(icon, color, left, top, size);
        self.hitbox_px(x, y, w, h, action);
    }

    pub fn with_hover_t(mut self, hover_t: f32) -> Self {
        self.hover_t = hover_t.clamp(0.0, 1.0);
        self
    }

    pub fn is_hovered(&self, action: ClickAction) -> bool {
        self.hovered == Some(action)
    }

    pub fn hover_factor(&self, action: ClickAction, force_hover: bool) -> f32 {
        if force_hover {
            1.0
        } else if self.is_hovered(action) {
            self.hover_t
        } else {
            0.0
        }
    }

    /// Registers a hitbox from physical pixel coordinates.
    pub fn hitbox_px(&mut self, x: f32, y: f32, w: f32, h: f32, action: ClickAction) {
        self.hitboxes.push(HitBox {
            x: x / self.scale,
            y: y / self.scale,
            w: w / self.scale,
            h: h / self.scale,
            action,
        });
    }

    /// Draws a generic surface/card capsule.
    #[allow(clippy::too_many_arguments)]
    pub fn surface(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        border_w: f32,
        bg_color: [f32; 4],
        border_color: [f32; 4],
        active_factor: f32,
        hover_factor: f32,
    ) {
        self.capsules.push(CapsuleInstance {
            rect: [x, y, w, h],
            params: [radius, border_w, active_factor, hover_factor],
            bg_color,
            border_color,
            accent_color: self.theme.accent,
        });
    }

    /// Draws a rounded button with explicit visual hierarchy (`Primary`, `Secondary`, `Ghost`).
    #[allow(clippy::too_many_arguments)]
    /// Renders the 5-layer exponential "Perfect Dark Shadow" beneath a surface.
    /// Matches the Figma/CSS stack:
    /// (-9,9,9,-0.5,4%) · (-18,18,18,-1.5,8%) · (-37,37,37,-3,16%) · (-75,75,75,-6,24%) · (-150,150,150,-12,48%)
    pub fn perfect_dark_shadow(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        intensity: f32,
    ) {
        let k = self.scale * intensity.clamp(0.1, 1.5);
        // Back-to-front exponential layers
        const LAYERS: [(f32, f32, f32, f32, f32); 5] = [
            (-150.0, 150.0, 150.0, -12.0, 0.48),
            (-75.0, 75.0, 75.0, -6.0, 0.24),
            (-37.0, 37.0, 37.0, -3.0, 0.16),
            (-18.0, 18.0, 18.0, -1.5, 0.08),
            (-9.0, 9.0, 9.0, -0.5, 0.04),
        ];
        for (ox, oy, blur, spread, alpha) in LAYERS {
            self.capsules.push(CapsuleInstance {
                rect: [x + ox * k, y + oy * k, w, h],
                params: [radius, (blur * k).max(1.0), -2.0, spread * k],
                bg_color: [0.0, 0.0, 0.0, alpha],
                border_color: [0.0; 4],
                accent_color: [0.0; 4],
            });
        }
    }

    pub fn button_styled(
        &mut self,
        style: ButtonStyle,
        [x, y, w, h, radius]: [f32; 5],
        label: &str,
        (font_size, text_color): (f32, glyphon::Color),
        crate::ui::ButtonFlags {
            active,
            force_hover,
            bold,
        }: crate::ui::ButtonFlags,
        action: ClickAction,
    ) {
        let hover_f = self.hover_factor(action, force_hover);
        let (bg, border_w, fg, active_f) = match style {
            ButtonStyle::Primary => {
                let is_light = self.theme.is_light > 0.5;
                let acc = self.theme.accent;
                let acc_lum = 0.2126 * acc[0] + 0.7152 * acc[1] + 0.0722 * acc[2];
                let (fill, fg) = if is_light {
                    (
                        [0.10, 0.11, 0.13, 0.94],
                        glyphon::Color::rgb(0xFF, 0xFF, 0xFF),
                    )
                } else {
                    let fg = if acc_lum > 0.35 {
                        glyphon::Color::rgb(0x14, 0x16, 0x19)
                    } else {
                        glyphon::Color::rgb(0xFF, 0xFF, 0xFF)
                    };
                    ([acc[0], acc[1], acc[2], 0.94], fg)
                };
                (fill, 0.0, fg, if active { 0.45 } else { 0.0 })
            }
            ButtonStyle::Secondary => {
                let fill = if self.theme.is_light > 0.5 {
                    self.theme.bg_elevated
                } else {
                    // Codely Dark (Blur): subtle element surface (#3C3C3C @ 52%)
                    crate::theme::srgb_hex_to_linear(0x3C, 0x3C, 0x3C, 0.52)
                };
                (fill, 0.0, text_color, if active { 0.45 } else { 0.0 })
            }
            ButtonStyle::Subtle => (
                self.theme.bg_elevated,
                1.0 * self.scale,
                text_color,
                if active { 0.45 } else { 0.0 },
            ),
            ButtonStyle::Ghost => {
                // 완전한 박스리스(borderless & backgroundless) 미니멀 텍스트/아이콘 버튼:
                // 배경 박스 대신 텍스트 색 변화로만 호버/활성 피드백을 제공한다.
                let fg = if !active && hover_f > 0.1 {
                    self.theme.text_primary
                } else {
                    text_color
                };
                self.texts.push(TextItem {
                    spans: Vec::new(),
                    text: label.to_string(),
                    left: x,
                    top: y + (h - font_size * 1.25) * 0.5,
                    width: w,
                    height: (font_size * 1.35).min(h),
                    font_size,
                    color: fg,
                    bold,
                    align: TextAlign::Center,
                    clip_y: None,
                });
                self.hitbox_px(x, y, w, h, action);
                return;
            }
        };
        self.surface(
            x,
            y,
            w,
            h,
            radius,
            border_w,
            bg,
            self.theme.hairline_border,
            active_f,
            hover_f,
        );
        self.texts.push(TextItem {
            spans: Vec::new(),
            text: label.to_string(),
            left: x,
            top: y + (h - font_size * 1.25) * 0.5,
            width: w,
            height: (font_size * 1.35).min(h),
            font_size,
            color: fg,
            bold,
            align: TextAlign::Center,
            clip_y: None,
        });
        self.hitbox_px(x, y, w, h, action);
    }

    /// Draws a rounded button with centered text and registers its hitbox.
    #[allow(clippy::too_many_arguments)]
    pub fn button(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        label: &str,
        font_size: f32,
        text_color: glyphon::Color,
        active: bool,
        force_hover: bool,
        bold: bool,
        action: ClickAction,
    ) {
        self.button_styled(
            ButtonStyle::Secondary,
            [x, y, w, h, radius],
            label,
            (font_size, text_color),
            crate::ui::ButtonFlags {
                active,
                force_hover,
                bold,
            },
            action,
        );
    }

    /// Draws a pill-shaped button with centered text and registers its hitbox.
    #[allow(clippy::too_many_arguments)]
    pub fn pill_button(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        label: &str,
        font_size: f32,
        text_color: glyphon::Color,
        active: bool,
        force_hover: bool,
        bold: bool,
        action: ClickAction,
    ) {
        self.button(
            x,
            y,
            w,
            h,
            h * 0.5,
            label,
            font_size,
            text_color,
            active,
            force_hover,
            bold,
            action,
        );
    }

    /// 21st.dev Animated Copy Icon (@abushaidislam7):
    /// 미니멀 복사 아이콘(󰆏)에서 클릭 시 스프링 팝과 함께 에메랄드 그린 원형 체크(✓)로 모핑됩니다.
    pub fn animated_copy_button(
        &mut self,
        x: f32,
        y: f32,
        size: f32,
        copy_t: f32,
        action: ClickAction,
    ) {
        let s = self.scale;
        let t = copy_t.clamp(0.0, 1.0);
        let hov_f = self.hover_factor(action, false);

        // 호버 시 은은한 라운드 배경
        if hov_f > 0.01 && t < 0.5 {
            self.surface(
                x,
                y,
                size,
                size,
                6.0 * s,
                0.0,
                self.theme.bg_elevated,
                self.theme.hairline_border,
                0.0,
                hov_f,
            );
        }

        if t >= 0.45 {
            // 체크 원형 링 스프링 팝 모핑
            let p = ((t - 0.45) / 0.55).clamp(0.0, 1.0);
            let bounce = 1.0 + 0.14 * (p * std::f32::consts::PI).sin();
            let ring_sz = (size * 0.72 * bounce).min(size);
            let rx = x + (size - ring_sz) * 0.5;
            let ry = y + (size - ring_sz) * 0.5;
            let suc = self.theme.success;
            self.surface(
                rx,
                ry,
                ring_sz,
                ring_sz,
                ring_sz * 0.5,
                1.4 * s,
                [suc[0], suc[1], suc[2], 0.12 * p],
                [suc[0], suc[1], suc[2], 0.95 * p],
                0.0,
                0.0,
            );
            let check_sz = (ring_sz * 0.62).clamp(10.0 * s, size * 0.72);
            let [r, g, b, a] = self.theme.text_success.as_rgba();
            let col = glyphon::Color::rgba(r, g, b, ((a as f32) * p).round() as u8);
            self.lucide_icon(
                "check",
                col,
                rx + (ring_sz - check_sz) * 0.5,
                ry + (ring_sz - check_sz) * 0.5,
                check_sz,
            );
        } else {
            // 기본 복사 아이콘 (축소·페이드아웃되며 체크로 전환)
            let p = 1.0 - (t / 0.45).clamp(0.0, 1.0);
            let icon_sz = (size * 0.58 * (0.78 + 0.22 * p)).clamp(10.0 * s, size * 0.72);
            let base = if hov_f > 0.25 {
                self.theme.text_primary
            } else {
                self.theme.text_secondary
            };
            let [r, g, b, a] = base.as_rgba();
            let col = glyphon::Color::rgba(r, g, b, ((a as f32) * p).round() as u8);
            self.lucide_icon(
                "copy",
                col,
                x + (size - icon_sz) * 0.5,
                y + (size - icon_sz) * 0.5,
                icon_sz,
            );
        }
        self.hitbox_px(x, y, size, size, action);
    }

    /// Keep a generous pointer target around the slim visual track.
    pub fn scroll_indicator(
        &mut self,
        x: f32,
        y: f32,
        h: f32,
        bar: crate::state::scrollbar::ScrollBar,
    ) {
        if bar.max == 0 || h < 24.0 * self.scale {
            return;
        }
        let hovered = matches!(self.hovered, Some(ClickAction::ScrollBar(b)) if b.target == bar.target);
        let bar_w = (if hovered { 6.0 } else { 4.0 }) * self.scale;
        let pad = 6.0 * self.scale;
        let inset = pad.min(h * 0.08);
        let track_h = h - inset * 2.0;
        let (top, height) = bar.thumb(track_h / self.scale);
        let thumb_h = height * self.scale;
        let thumb_y = y + inset + top * self.scale;
        self.hitbox_px(
            x - 15.0 * self.scale, y + inset, 15.0 * self.scale, track_h,
            ClickAction::ScrollBar(bar),
        );

        // Subtle track
        self.capsules.push(CapsuleInstance {
            rect: [x - bar_w - pad, y + inset, bar_w, track_h],
            params: [bar_w * 0.5, 0.0, 0.0, 0.0],
            bg_color: [
                self.theme.hairline_border[0],
                self.theme.hairline_border[1],
                self.theme.hairline_border[2],
                0.18,
            ],
            border_color: [0.0, 0.0, 0.0, 0.0],
            accent_color: self.theme.accent,
        });

        // Active thumb
        self.capsules.push(CapsuleInstance {
            rect: [x - bar_w - pad, thumb_y, bar_w, thumb_h],
            params: [bar_w * 0.5, 0.0, 0.5, 0.0],
            bg_color: [
                self.theme.accent[0],
                self.theme.accent[1],
                self.theme.accent[2],
                if hovered { 0.88 } else { 0.55 },
            ],
            border_color: [0.0, 0.0, 0.0, 0.0],
            accent_color: self.theme.accent,
        });
    }
}

pub struct ButtonFlags {
    pub active: bool,
    pub force_hover: bool,
    pub bold: bool,
}
