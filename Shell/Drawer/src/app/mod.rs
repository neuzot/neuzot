pub(crate) mod clipboard;
pub mod effects;
mod files;
mod git_files;
pub mod ipc_dispatch;
mod pointer;
pub mod reducer;
pub(crate) mod requests;

use neuzot_device_controls::levels::LevelAction;
use crate::services::ai_backend::policy::Selection;
use crate::services::translate_provider::TranslateRequest;
use crate::state::TabId;
use crate::state::drawer::DrawerSide;
use crate::state::translate_state::TranslateMode;
use crate::theme::ThemeMode;
use crate::ui::ClickAction;

/// Why a clipboard read was requested, so the async result can resume the
/// original user intent without blocking the Wayland event loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardRequestKind {
    AutoloadPrimaryTranslate,
    InjectAiAuth,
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
    Appearance(neuzot_proto::desktop::Appearance),
    Workspace(neuzot_proto::desktop::Workspace),
    Devices(neuzot_proto::desktop::Devices),
    Click(ClickAction),
    TerminalCopyDone { id: u64, ok: bool },
    PointerCapabilities(neuzot_proto::PointerCapabilities),
    SidebarMenuAt([f32; 2]),
    AppsToggleViewMode,
    DrawerToggle,
    DrawerSmartToggle,
    DrawerOpen,
    DrawerClose,
    DrawerSetFocus(bool),
    DrawerToggleSide,
    DrawerSetSide(DrawerSide),
    OpenTab(TabId),
    OpenApps,
    ToggleAppsFiles,
    OpenSystemKeyboard,
    CycleTab { reverse: bool },
    CheatsheetToggle,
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
    ScrollWheel { delta: i32 },
    SubmitActiveInput,
    DismissOverlays,
    AdjustLevel(LevelAction),
    Toast(String),
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoCommand {
    Act(crate::state::memo::Action),
    Refresh,
    Flush,
    New,
    Open(usize),
    List,
    Retry,
}

/// Declarative side-effect descriptors emitted by the pure reducer and executed by `AppState`.
#[derive(Debug, Clone, PartialEq)]
pub enum SideEffect {
    Quit,
    Memo(MemoCommand),
    OpenDrawer(Option<TabId>),
    CloseDrawer,
    SetDrawerFocus(bool),
    SyncDrawerSize,
    SyncDrawerSide,
    OpenWindows,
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
    RefreshPointerCapabilities,
    OpenPointerEditor(crate::state::pointer::Editor),
    SavePointerPreferences(neuzot_proto::PointerSettings),
    SaveAppConfig,
    SaveChatConfig,
    SaveTranslationConfig,
    KeyHub(crate::state::keyhub::Action, String),
    LoadAgyModels,
    LoadAiCatalog,
    ResetZoomToSystem,
    SaveGlossary,
    SaveConsent,
    Gather {
        gen_id: u64,
        job: Box<crate::services::ai_materials::Job>,
    },
    ReloadPopupConfig,
    SavePopupConfig { previous: neuzot_popup_settings::PopupTranslateConfig },
    ReloadTheme(ThemeMode),
    ApplyAppearance(neuzot_proto::desktop::Appearance),
    DisableCustomColors,
    SystemTheme(SystemThemeOp),
    SpawnAiChat {
        gen_id: u64,
        prompt: String,
        selection: Selection,
        sandbox: crate::services::ai_backend::CodexSandbox,
    },
    SendAiStdin(String),
    InjectAiAuthFromClipboard,
    OpenUrl(String),
    FileRequest(Box<crate::services::files::Request>),
    TerminalAt(std::path::PathBuf),
    OpenAiAuthTerminal(String),
    KillAiProcess,
    SpawnTranslate {
        gen_id: u64,
        req: Box<TranslateRequest>,
        selection: Selection,
    },
    KillTranslateProcess,
    CopyToClipboard(String),
    Quota(crate::services::quota::Command),
    CopyGitText(u64, String),
    CopyForTerminal { id: u64, text: String },
    PickFileForAi,
    PasteClipboardAndTranslate,
    LaunchApp {
        argv: Vec<String>,
        fallback_cmd: String,
    },
    SaveAppFrecency,
    SwitchWorkspace(usize),
    MoveWindow(u64, usize),
    FocusMapWindow(u64),
    OpenNotification(crate::state::control_state::NotificationKey),
    CycleLayout,
    RefreshKbdAndKeybinds,
    EnsureTermPty,
    RestartTermPty,
    TermJumpToLatest,
    TermNewSession,
    TermSelectSession(usize),
    TermCloseSession(usize),
    OpenCompConfigEditor,
    ApplyWallpaper(String),
    PickWallpaperFolder,
    AdjustLevel(LevelAction),
    TriggerOsdToast(String),
}
