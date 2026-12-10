pub mod effects;
pub mod ipc_dispatch;
pub mod reducer;

use crate::osd::VolumeAction;
use crate::services::ai_backend::ChatMessage;
use crate::services::translate_provider::TranslateRequest;
use crate::state::TabId;
use crate::state::drawer::DrawerSide;
use crate::state::translate_state::TranslateMode;
use crate::theme::ThemeMode;
use crate::ui::ClickAction;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupOption {
    Mode,
    Target,
    Tone,
    Alt,
}

/// Why a clipboard read was requested, so the async result can resume the
/// original user intent without blocking the Wayland event loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardRequestKind {
    AutoloadPrimaryTranslate,
    InjectAiAuth,
    PopupTranslate,
    PasteAndTranslate,
    PasteIntoActiveInput,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SystemThemeOp {
    ToggleColorScheme,
    SyncMatugen,
    SetAccentHex(&'static str),
    CycleIconTheme(String),
    SetIconSize(f32),
}

/// Unified domain commands originating from UI clicks, keyboard/pointer events, or IPC.
#[derive(Debug, Clone, PartialEq)]
pub enum AppCommand {
    Click(ClickAction),
    AppsToggleViewMode,
    DrawerToggle,
    DrawerSmartToggle,
    DrawerOpen,
    DrawerClose,
    DrawerSetFocus(bool),
    DrawerToggleSide,
    DrawerSetSide(DrawerSide),
    OpenTab(TabId),
    OpenSystemKeyboard,
    CycleTab { reverse: bool },
    CheatsheetToggle,
    LocusToggle,
    LocusOpen,
    LocusClose,
    ControlToggle(Option<usize>),
    ControlOpen(Option<usize>),
    ControlClose,
    ZoomDelta(f32),
    ZoomReset,
    SetWidthPreset(u8),
    CycleWidthPreset,
    AdjustCustomWidth(i32),
    SetThemeMode(ThemeMode),
    ToggleThemeMode,
    TriggerTranslate(Option<TranslateMode>),
    TranslatePopupTrigger,
    TranslatePopupClose,
    PopupCycleOption(PopupOption),
    ScrollWheel { delta: i32 },
    SubmitActiveInput,
    DismissOverlays,
    Volume(VolumeAction),
    Toast(String),
    Quit,
}

/// Declarative side-effect descriptors emitted by the pure reducer and executed by `AppState`.
#[derive(Debug, Clone, PartialEq)]
pub enum SideEffect {
    OpenDrawer(Option<TabId>),
    CloseDrawer,
    SetDrawerFocus(bool),
    SyncDrawerSize,
    SyncDrawerSide,
    OpenCheatsheet,
    OpenLocus,
    CloseLocus,
    LocusClick(ClickAction),
    OpenControlCenter(Option<usize>),
    ControlClick(ClickAction),
    ResetImeInput,
    /// Marks the drawer as needing a new frame. Invariant: the pure reducer never
    /// touches `drawer.dirty` directly; it emits this effect instead.
    Redraw,
    MaybeAutoloadPrimaryTranslate,
    SaveDrawerPersistence,
    SaveAiSessions,
    SaveUiConfig,
    SaveCompSettings,
    SaveAppConfig,
    ResetZoomToSystem,
    SaveGlossary,
    SavePopupConfig,
    ReloadTheme(ThemeMode),
    DisableCustomColors,
    RefreshSystemColorScheme,
    SystemTheme(SystemThemeOp),
    SpawnAiChat {
        gen_id: u64,
        prompt: String,
        history: Vec<ChatMessage>,
        backend: String,
        model_id: String,
    },
    SendAiStdin(String),
    InjectAiAuthFromClipboard,
    OpenUrl(String),
    OpenAiAuthTerminal(String),
    KillAiProcess,
    SpawnTranslate {
        gen_id: u64,
        req: TranslateRequest,
    },
    KillTranslateProcess,
    TriggerPopupTranslateFromClipboard,
    RetranslateOpenPopup,
    CloseTranslatePopup,
    CopyToClipboard(String),
    PickFileForAi,
    PasteClipboardAndTranslate,
    LaunchApp {
        argv: Vec<String>,
        fallback_cmd: String,
    },
    SaveAppFrecency,
    MangoSwitchTag(usize),
    MangoCycleLayout,
    RefreshKbdAndKeybinds,
    EnsureTermPty,
    RestartTermPty,
    TermNewSession,
    TermSelectSession(usize),
    TermCloseSession(usize),
    #[allow(dead_code)]
    OpenKbdKeymapEditor,
    OpenMangoConfigEditor,
    TriggerOsdVolume(VolumeAction),
    TriggerOsdToast(String),
}
