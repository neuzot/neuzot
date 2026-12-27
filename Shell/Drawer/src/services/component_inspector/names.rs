use super::Name;
use crate::config::{UiColorField, UiLanguage, UiNumField};
use crate::services::ai_backend::{AI_BACKENDS, AiEffort, CodexSandbox};
use crate::state::{
    SettingsEditor, TabId,
    ai_state::{AI_SLASH_COMMANDS, AiSelector},
    calendar::Navigation,
    control_state::{ControlSection, SidebarPage as Page},
    files, keyhub, pointer,
    scrollbar::ScrollTarget,
};
use crate::ui::{ClickAction, ai_tab, dashboard, system_tab};

pub(super) fn action_name(lang: UiLanguage, action: ClickAction) -> Option<Name> {
    use ClickAction::*;

    let name = |section, ko, en, symbol| Name::new(section, lang.pick(ko, en), symbol);
    let header = lang.pick("헤더", "Header");
    let menu = lang.pick("사이드바 › 메뉴", "Sidebar › Menu");
    let sidebar = lang.pick("사이드바", "Sidebar");
    let minimap = lang.pick("사이드바 › 작업공간 미니맵", "Sidebar › Workspace minimap");
    let calendar = lang.pick("사이드바 › 달력", "Sidebar › Calendar");
    let stats = lang.pick("에이전트 대시보드", "Agent dashboard");
    let apps = TabId::Files.label(lang);
    let memo = TabId::Memo.label(lang);
    let terminal = TabId::Term.label(lang);
    let keyboard = lang.pick("시스템 › 키보드", "System › Keyboard");
    let theme = lang.pick("설정 › 테마", "Settings › Theme");
    let fonts = lang.pick("설정 › 글꼴과 아이콘", "Settings › Fonts and icons");
    let greetings = lang.pick("설정 › 대화 시작 문구", "Settings › Chat greetings");
    let windows = lang.pick("설정 › 창과 화면 효과", "Settings › Windows and effects");
    let colors = lang.pick("설정 › 사용자 색상", "Settings › Custom colors");
    let ai = lang.pick("AI › 대화", "AI › Chat");
    let selectors = lang.pick("AI › 선택 메뉴", "AI › Selectors");
    let palette = lang.pick("AI › 명령 팔레트", "AI › Command palette");
    let history = lang.pick("AI › 대화 기록", "AI › Chat history");
    let auth = lang.pick("AI › 인증", "AI › Sign-in");
    let translate = TabId::Translate.label(lang);
    let popup = lang.pick("번역 › 팝업 설정", "Translate › Popup settings");
    let glossary = lang.pick("번역 › 용어집", "Translate › Glossary");
    let translations = lang.pick("번역 › 기록", "Translate › History");
    let control = lang.pick("제어 센터", "Control Center");
    let audio = lang.pick("제어 센터 › 오디오", "Control Center › Audio");
    let alerts = lang.pick("제어 센터 › 알림", "Control Center › Alerts");
    let media = lang.pick("미디어", "Media");

    Some(match action {
        ScrollBar(bar) => scroll_name(lang, bar.target),
        SelectTab(i) => Name::new(
            lang.pick("탭", "Tabs"),
            TabId::ALL
                .get(i)
                .map_or(lang.pick("탭", "Tab"), |tab| tab.label(lang)),
            "SelectTab",
        ),
        ToggleDrawerSide => name(header, "드로어 위치", "Drawer side", "ToggleDrawerSide"),
        ToggleCompact => name(header, "본문 접기·펼치기", "Toggle body", "ToggleCompact"),
        ToggleSidebar => name(header, "사이드바 열기", "Show sidebar", "ToggleSidebar"),
        CycleWorkspace => name(header, "다음 작업공간", "Next workspace", "CycleWorkspace"),
        CycleLayout => name(header, "창 배치", "Window layout", "CycleLayout"),
        OpenSidebarMenu => name(sidebar, "메뉴 열기", "Open menu", "OpenSidebarMenu"),
        ToggleTheme => name(menu, "테마 변경", "Change theme", "ToggleTheme"),
        OpenWindows => name(menu, "창 전체 보기", "All windows", "OpenWindows"),
        MenuInspect => Name::new(menu, crate::ui::modals::inspect_label(lang), "MenuInspect"),
        MenuInfo => name(menu, "정보", "About", "MenuInfo"),
        MenuQuit => name(menu, "종료", "Quit", "MenuQuit"),
        CloseInfoModal => name(
            lang.pick("정보", "About"),
            "닫기",
            "Close",
            "CloseInfoModal",
        ),
        ToggleLightDark => name(sidebar, "밝게·어둡게", "Light/dark mode", "ToggleLightDark"),
        Workspace(_) => name(minimap, "작업공간 행", "Workspace row", "Workspace"),
        BeginMove(_) => name(minimap, "창 이동", "Move window", "BeginMove"),
        MoveHere(..) => name(minimap, "창 이동 대상", "Window move target", "MoveHere"),
        MapFocus(_) => name(minimap, "창 마커", "Window marker", "MapFocus"),
        SidebarPage(Page::Alerts) => name(sidebar, "알림 탭", "Alerts tab", "SidebarPage::Alerts"),
        SidebarPage(Page::Calendar) => {
            name(sidebar, "달력 탭", "Calendar tab", "SidebarPage::Calendar")
        }
        Calendar(Navigation::Previous) => {
            name(calendar, "이전 달", "Previous month", "Calendar::Previous")
        }
        Calendar(Navigation::Today) => name(calendar, "오늘", "Today", "Calendar::Today"),
        Calendar(Navigation::Next) => name(calendar, "다음 달", "Next month", "Calendar::Next"),
        SidebarAlerts => name(sidebar, "알림 보기", "View alerts", "SidebarAlerts"),
        SidebarNotification(_) => name(sidebar, "알림 항목", "Notification", "SidebarNotification"),
        OpenDashboard => Name::new(sidebar, stats, "OpenDashboard"),
        Git(action) => {
            use crate::state::git_files::Action;
            let (label, symbol) = action.name(lang);
            let section = match action {
                Action::Open(None, false) => sidebar,
                Action::Open(..) => stats,
                _ => lang.pick("대시보드 › Git 파일", "Dashboard › Git files"),
            };
            Name::new(section, label, symbol)
        }
        OpenActivity => name(sidebar, "최근 활동", "Recent activity", "OpenActivity"),
        ActivityTask(_) => name(
            lang.pick("최근 활동", "Recent activity"),
            "작업 항목",
            "Task row",
            "ActivityTask",
        ),
        Quota(command) => Name::new(stats, dashboard::quota_label(command, lang), "Quota"),
        DashboardPage(page) => Name::new(stats, dashboard::page_title(page, lang), "DashboardPage"),
        DashboardPeriod(week) => Name::new(stats, dashboard::period(week, lang), "DashboardPeriod"),
        DashboardBucket(_) => name(stats, "토큰 구간", "Token interval", "DashboardBucket"),
        DashboardOffset(_) => name(stats, "기록 페이지", "Records page", "DashboardOffset"),
        CloseDashboard => name(stats, "뒤로 가기", "Back", "CloseDashboard"),

        Files(action) => file_name(lang, action),
        LaunchApp(_) => name(apps, "앱 실행", "Launch app", "LaunchApp"),
        AppsClearSearch => name(apps, "검색어 지우기", "Clear search", "AppsClearSearch"),
        ShowApps => name(apps, "앱 보기", "Show apps", "ShowApps"),
        AppsSetViewMode(mode) => Name::new(apps, mode.label(lang), "AppsSetViewMode"),
        Memo(_) => name(memo, "메모 편집기", "Memo editor", "Memo"),
        MemoNew => name(memo, "새 메모", "New memo", "MemoNew"),
        MemoOpen(_) => name(memo, "메모 열기", "Open memo", "MemoOpen"),
        MemoList => name(memo, "메모 목록", "Memo list", "MemoList"),
        MemoRetry => name(memo, "다시 시도", "Retry", "MemoRetry"),

        SetLanguage(choice) => Name::new(
            lang.pick("시스템 › 표시 언어", "System › Language"),
            choice.pick("한국어", "English"),
            "SetLanguage",
        ),
        SetSystemSubTab(tab) => Name::new(
            lang.pick("시스템 › 탭", "System › Tabs"),
            tab.label(lang),
            "SetSystemSubTab",
        ),
        SettingsToggleSection(i) => Name::new(
            lang.pick("설정 › 섹션", "Settings › Sections"),
            system_tab::settings_section(lang, i),
            "SettingsToggleSection",
        ),
        SettingsToggleColorScheme => name(
            theme,
            "색상 모드",
            "Color mode",
            "SettingsToggleColorScheme",
        ),
        SettingsSyncMatugen => name(
            theme,
            "Matugen 동기화",
            "Sync Matugen",
            "SettingsSyncMatugen",
        ),
        SettingsAccent(i) => Name::new(
            lang.pick("설정 › 강조색", "Settings › Accent color"),
            crate::theme::ACCENT_PRESETS
                .get(i)
                .map_or(lang.pick("색상 견본", "Color swatch"), |p| p.0),
            "SettingsAccent",
        ),
        SettingsFontDec => name(fonts, "글자 작게", "Smaller text", "SettingsFontDec"),
        SettingsFontInc => name(fonts, "글자 크게", "Larger text", "SettingsFontInc"),
        SettingsCycleIconTheme => {
            name(fonts, "아이콘 테마", "Icon theme", "SettingsCycleIconTheme")
        }
        SettingsIconSizeDec => name(fonts, "아이콘 작게", "Smaller icons", "SettingsIconSizeDec"),
        SettingsIconSizeInc => name(fonts, "아이콘 크게", "Larger icons", "SettingsIconSizeInc"),
        SettingsOpenConfig => name(fonts, "comp.json 열기", "Open comp.json", "SettingsOpenConfig"),
        SettingsWallpaperFocusInput => name(lang.pick("설정 › 그래픽", "Settings › Graphics"), "배경화면 경로 입력", "Wallpaper path", "SettingsWallpaperFocusInput"),
        SettingsWallpaperApply => name(lang.pick("설정 › 그래픽", "Settings › Graphics"), "배경화면 적용", "Apply wallpaper", "SettingsWallpaperApply"),
        SettingsWallpaperRefresh => name(lang.pick("설정 › 그래픽", "Settings › Graphics"), "배경화면 목록 새로고침", "Refresh wallpapers", "SettingsWallpaperRefresh"),
        SettingsWallpaperPickFolder => name(lang.pick("설정 › 그래픽", "Settings › Graphics"), "배경화면 폴더 지정", "Set wallpaper folder", "SettingsWallpaperPickFolder"),
        SettingsWallpaperPick(_) => name(lang.pick("설정 › 그래픽", "Settings › Graphics"), "배경화면 선택", "Pick wallpaper", "SettingsWallpaperPick"),
        SettingsWordFocusInput => name(greetings, "입력란", "Text field", "SettingsWordFocusInput"),
        SettingsWordSave => name(greetings, "저장", "Save", "SettingsWordSave"),
        SettingsWordEdit(_) => name(greetings, "편집", "Edit", "SettingsWordEdit"),
        SettingsWordDelete(_) => name(greetings, "삭제", "Delete", "SettingsWordDelete"),
        SettingsToggleHeroLoop => name(greetings, "문구 반복", "Rotate", "SettingsToggleHeroLoop"),
        SettingsCompCycleDecoration => name(
            windows,
            "창 장식",
            "Decorations",
            "SettingsCompCycleDecoration",
        ),
        SettingsCompCycleLayout => name(
            windows,
            "기본 배치",
            "Default layout",
            "SettingsCompCycleLayout",
        ),
        SettingsCompGapStep(step) if step < 0 => name(
            windows,
            "창 간격 줄이기",
            "Decrease window gap",
            "SettingsCompGapStep",
        ),
        SettingsCompGapStep(_) => name(
            windows,
            "창 간격 늘리기",
            "Increase window gap",
            "SettingsCompGapStep",
        ),
        SettingsCompToggleBlur => name(windows, "흐림 효과", "Blur", "SettingsCompToggleBlur"),
        SettingsFiles(pref) => Name::new(
            lang.pick("시스템 › 파일 설정", "System › File settings"),
            pref.label(lang),
            match pref {
                files::Preference::Search => "SettingsFiles::Search",
                files::Preference::Hidden => "SettingsFiles::Hidden",
                files::Preference::Preview => "SettingsFiles::Preview",
            },
        ),
        OpenSettingsEditor(editor) => {
            let pointer = lang.pick("시스템 › 포인터", "System › Pointer");
            let (section, symbol) = match editor {
                SettingsEditor::MouseButtons => (pointer, "OpenSettingsEditor::MouseButtons"),
                SettingsEditor::PingDial => (pointer, "OpenSettingsEditor::PingDial"),
                SettingsEditor::Popup => (popup, "OpenSettingsEditor::Popup"),
            };
            Name::new(section, editor.label(lang), symbol)
        }
        SettingsPointer(action) => Name::new(
            lang.pick("시스템 › 포인터", "System › Pointer"),
            system_tab::pointer_action_label(action, lang),
            match action {
                pointer::Action::MouseSpeed(_) => "SettingsPointer::MouseSpeed",
                pointer::Action::TouchpadSpeed(_) => "SettingsPointer::TouchpadSpeed",
                pointer::Action::Tap => "SettingsPointer::Tap",
                pointer::Action::Natural => "SettingsPointer::Natural",
                pointer::Action::Reset => "SettingsPointer::Reset",
                pointer::Action::Refresh => "SettingsPointer::Refresh",
            },
        ),
        SettingsUiNumStep(field, step) => numeric_setting(lang, field, step),
        SettingsToggleCustomColors => name(
            theme,
            "사용자 색상 사용",
            "Use custom colors",
            "SettingsToggleCustomColors",
        ),
        SettingsUiColorFocus(field) => {
            let section = if UiColorField::KEYMAP_FIELDS.contains(&field) {
                system_tab::settings_section(lang, 7)
            } else {
                colors
            };
            Name::new(section, field.localized_label(lang), "SettingsUiColorFocus")
        }
        SettingsUiColorCommit => name(colors, "적용", "Apply", "SettingsUiColorCommit"),
        SettingsUiColorCancel => name(colors, "취소", "Cancel", "SettingsUiColorCancel"),
        KeyHub(action) => keyhub_name(lang, action),

        AiToggleSelector(kind) => match kind {
            AiSelector::Provider => name(
                selectors,
                "제공자",
                "Provider",
                "AiToggleSelector::Provider",
            ),
            AiSelector::Model => name(selectors, "모델", "Model", "AiToggleSelector::Model"),
            AiSelector::Permission => name(
                selectors,
                "권한",
                "Permissions",
                "AiToggleSelector::Permission",
            ),
            AiSelector::Plugins => name(selectors, "플러그인", "Plugins", "AiToggleSelector::Plugins"),
        },
        AiPluginsPage(delta) if delta < 0 => name(
            selectors,
            "이전 플러그인 페이지",
            "Previous plugins page",
            "AiPluginsPage",
        ),
        AiPluginsPage(_) => name(
            selectors,
            "다음 플러그인 페이지",
            "Next plugins page",
            "AiPluginsPage",
        ),
        AiSelectModel(_) => name(selectors, "모델 항목", "Model option", "AiSelectModel"),
        AiSelectSandbox(sandbox) => Name::new(
            lang.pick("AI › 권한", "AI › Permissions"),
            match sandbox {
                CodexSandbox::ReadOnly => lang.pick("읽기 전용", "Read only"),
                CodexSandbox::WorkspaceWrite => lang.pick("작업공간 쓰기", "Workspace write"),
            },
            "AiSelectSandbox",
        ),
        AiToggleEffortMenu => name(
            selectors,
            "추론 강도",
            "Reasoning effort",
            "AiToggleEffortMenu",
        ),
        AiSelectEffort(i) => Name::new(
            lang.pick("AI › 추론 강도", "AI › Reasoning effort"),
            match AiEffort::ALL.get(i) {
                Some(AiEffort::Low) => lang.pick("낮음", "Low"),
                Some(AiEffort::Medium) => lang.pick("보통", "Medium"),
                Some(AiEffort::High) => lang.pick("높음", "High"),
                Some(AiEffort::XHigh) => lang.pick("최고", "Extra high"),
                Some(e) => e.display_name(),
                None => lang.pick("자동", "Auto"),
            },
            "AiSelectEffort",
        ),
        AiSelectBackend(i) => Name::new(
            lang.pick("AI › 제공자", "AI › Provider"),
            AI_BACKENDS
                .get(i)
                .map_or(lang.pick("제공자 선택", "Select provider"), |entry| {
                    entry.1
                }),
            "AiSelectBackend",
        ),
        AiToggleCmdPalette => name(ai, "명령과 스킬", "Commands and skills", "AiToggleCmdPalette"),
        AiPalettePage(delta) if delta < 0 => {
            name(palette, "이전 명령과 스킬", "Previous commands and skills", "AiPalettePage")
        }
        AiPalettePage(_) => name(palette, "다음 명령과 스킬", "Next commands and skills", "AiPalettePage"),
        AiInsertSkill(_) => name(palette, "스킬 삽입", "Insert skill", "AiInsertSkill"),
        AiAttachFile => name(ai, "파일 첨부", "Attach file", "AiAttachFile"),
        AiRemoveAttachment(_) => name(ai, "첨부 제거", "Remove attachment", "AiRemoveAttachment"),
        AiClear => name(ai, "새 대화", "New chat", "AiClear"),
        AiToggleHistory => name(ai, "대화 기록", "Chat history", "AiToggleHistory"),
        AiLoadSession(_) => name(history, "대화 열기", "Open chat", "AiLoadSession"),
        AiDeleteSession(_) => name(history, "대화 삭제", "Delete chat", "AiDeleteSession"),
        Request(action) => Name::new(
            lang.pick("AI 요청", "AI request"),
            action.label(lang),
            "Request",
        ),
        AiSendOrStop => name(ai, "전송·중지", "Send or stop", "AiSendOrStop"),
        AiQuickPrompt(i) => Name::new(
            palette,
            AI_SLASH_COMMANDS
                .get(i)
                .map_or(lang.pick("빠른 명령", "Quick command"), |cmd| {
                    ai_tab::quick_action(cmd.2, lang).1
                }),
            "AiQuickPrompt",
        ),
        AiAuthOpenUrl => name(auth, "인증 페이지", "Sign-in page", "AiAuthOpenUrl"),
        AiAuthInjectClipboard => name(
            auth,
            "인증 코드 붙여넣기",
            "Paste code",
            "AiAuthInjectClipboard",
        ),
        AiAuthOpenTerminal => name(
            auth,
            "인증 터미널",
            "Sign-in terminal",
            "AiAuthOpenTerminal",
        ),
        AiAuthDismiss => name(auth, "안내 닫기", "Dismiss", "AiAuthDismiss"),
        CopyAiMessage(_) => name(ai, "메시지 복사", "Copy message", "CopyAiMessage"),
        CopyCodeBlock(..) => name(ai, "코드 블록 복사", "Copy code block", "CopyCodeBlock"),
        CopyToTerminal(..) => name(
            ai,
            "명령 복사 후 터미널로 이동",
            "Copy command and switch to Terminal",
            "CopyToTerminal",
        ),

        TranslateToggleMode => name(translate, "번역 모드", "Mode", "TranslateToggleMode"),
        TranslateCycleTarget => name(
            translate,
            "번역 언어",
            "Target language",
            "TranslateCycleTarget",
        ),
        TranslateCycleTone => name(translate, "말투", "Tone", "TranslateCycleTone"),
        TranslateToggleAlt => name(translate, "대안 번역", "Alternatives", "TranslateToggleAlt"),
        TranslateToggleHistory => name(translate, "기록", "History", "TranslateToggleHistory"),
        TranslateToggleSettings => name(translate, "설정", "Settings", "TranslateToggleSettings"),
        TranslateToggleGlossary => name(translate, "용어집", "Glossary", "TranslateToggleGlossary"),
        PopupToggleEnabled => name(popup, "팝업 사용", "Enable popup", "PopupToggleEnabled"),
        PopupCycleMode => name(popup, "번역 모드", "Mode", "PopupCycleMode"),
        PopupCycleTarget => name(popup, "번역 언어", "Target language", "PopupCycleTarget"),
        PopupCycleTone => name(popup, "말투", "Tone", "PopupCycleTone"),
        PopupToggleAlt => name(popup, "대안 번역", "Alternatives", "PopupToggleAlt"),
        PopupToggleGlossary => name(popup, "용어집", "Glossary", "PopupToggleGlossary"),
        PopupFontDec => name(popup, "글자 작게", "Smaller text", "PopupFontDec"),
        PopupFontInc => name(popup, "글자 크게", "Larger text", "PopupFontInc"),
        PopupToggleLargeChrome => name(
            popup,
            "팝업 메뉴 크게",
            "Larger popup controls",
            "PopupToggleLargeChrome",
        ),
        PopupSizeCycle => name(popup, "팝업 크기", "Popup size", "PopupSizeCycle"),
        TranslateGlossaryAddCurrent => name(
            glossary,
            "용어 추가",
            "Add term",
            "TranslateGlossaryAddCurrent",
        ),
        TranslateGlossaryRemove(_) => name(
            glossary,
            "용어 삭제",
            "Remove term",
            "TranslateGlossaryRemove",
        ),
        TranslateClear => name(translate, "원문 지우기", "Clear source", "TranslateClear"),
        TranslateSwap => name(translate, "원문과 번역 교환", "Swap texts", "TranslateSwap"),
        TranslatePaste => name(translate, "원문 붙여넣기", "Paste source", "TranslatePaste"),
        TranslateRun => name(translate, "번역·중지", "Translate or stop", "TranslateRun"),
        TranslateRetryDeep => name(
            translate,
            "심층 번역",
            "Deep translation",
            "TranslateRetryDeep",
        ),
        TranslateCopy => name(translate, "번역 복사", "Copy translation", "TranslateCopy"),
        TranslateHistoryPick(_) => name(translations, "기록 항목", "Entry", "TranslateHistoryPick"),
        TranslateHistoryPage(_) => name(
            translations,
            "페이지 이동",
            "Page navigation",
            "TranslateHistoryPage",
        ),

        TermRestart => name(terminal, "다시 시작", "Restart", "TermRestart"),
        TermNewSession => name(terminal, "새 세션", "New session", "TermNewSession"),
        TermSelectSession(_) => name(terminal, "세션 탭", "Session tab", "TermSelectSession"),
        TermCloseSession(_) => name(terminal, "세션 닫기", "Close session", "TermCloseSession"),
        TermJumpToLatest => name(
            terminal,
            "최신 출력으로 이동",
            "Jump to latest output",
            "TermJumpToLatest",
        ),
        TermToggleSearch => name(terminal, "검색", "Search", "TermToggleSearch"),
        ClearKbdSearch => name(keyboard, "검색어 지우기", "Clear search", "ClearKbdSearch"),
        SelectKbdLayer(_) => name(keyboard, "레이어 선택", "Select layer", "SelectKbdLayer"),
        InspectKbdKey(_) => name(keyboard, "키 매핑 보기", "Inspect key", "InspectKbdKey"),
        StepKbdRoute(_) => name(keyboard, "키 경로 전환", "Change key route", "StepKbdRoute"),
        CopyKbdSource(_) => name(keyboard, "원본 경로 복사", "Copy source path", "CopyKbdSource"),
        ToggleKbdMenu => name(keyboard, "키보드 메뉴", "Keyboard menu", "ToggleKbdMenu"),
        SelectKeyboard(_) => name(keyboard, "키보드 선택", "Select keyboard", "SelectKeyboard"),
        RefreshKbdKeymap => name(
            keyboard,
            "키맵 새로고침",
            "Reload keymap",
            "RefreshKbdKeymap",
        ),

        ControlRefresh => name(control, "새로고침", "Refresh", "ControlRefresh"),
        ControlSelectSection(i) => Name::new(
            control,
            ControlSection::ALL
                .get(i)
                .map_or(lang.pick("섹션", "Section"), |section| {
                    section.label(lang)
                }),
            "ControlSelectSection",
        ),
        ControlActivateItem(_) => name(control, "목록 항목", "List item", "ControlActivateItem"),
        ControlAudioVol(_, delta) if delta < 0 => {
            name(audio, "음량 낮추기", "Volume down", "ControlAudioVol")
        }
        ControlAudioVol(..) => name(audio, "음량 높이기", "Volume up", "ControlAudioVol"),
        ControlAudioMute(_) => name(audio, "음소거 전환", "Toggle mute", "ControlAudioMute"),
        ControlBrightnessUp => name(
            control,
            "밝기 높이기",
            "Brightness up",
            "ControlBrightnessUp",
        ),
        ControlBrightnessDown => name(
            control,
            "밝기 낮추기",
            "Brightness down",
            "ControlBrightnessDown",
        ),
        ControlToggleWifi => name(control, "와이파이", "Wi-Fi", "ControlToggleWifi"),
        ControlToggleBtPower => name(control, "블루투스", "Bluetooth", "ControlToggleBtPower"),
        ControlNotification(_) => name(alerts, "알림 항목", "Notification", "ControlNotification"),
        ControlToggleDnd => name(alerts, "방해 금지", "Do Not Disturb", "ControlToggleDnd"),
        ControlClearNotifications => name(
            alerts,
            "모두 지우기",
            "Clear all",
            "ControlClearNotifications",
        ),
        ControlMediaPrev => name(media, "이전 곡", "Previous track", "ControlMediaPrev"),
        ControlMediaPlayPause => name(
            media,
            "재생·일시 정지",
            "Play/pause",
            "ControlMediaPlayPause",
        ),
        ControlMediaNext => name(media, "다음 곡", "Next track", "ControlMediaNext"),

        ModalCard => return None,
    })
}

fn scroll_name(lang: UiLanguage, target: ScrollTarget) -> Name {
    use ScrollTarget::*;

    let (section, symbol) = match target {
        System(tab) => (tab.label(lang), "ScrollBar::System"),
        Apps(_) => (lang.pick("앱 목록", "Apps"), "ScrollBar::Apps"),
        Files => (lang.pick("파일 목록", "File list"), "ScrollBar::Files"),
        FilePreview | FileColumn(_) => (
            lang.pick("파일 미리보기", "File preview"),
            "ScrollBar::FilePreview",
        ),
        AiHistory => (
            lang.pick("AI › 대화 기록", "AI › Chat history"),
            "ScrollBar::AiHistory",
        ),
        AiFeed => (lang.pick("AI › 대화", "AI › Chat"), "ScrollBar::AiFeed"),
        AiInput { .. } => (lang.pick("AI › 입력창", "AI › Input"), "ScrollBar::AiInput"),
        MemoList => (
            lang.pick("메모 › 목록", "Memo › List"),
            "ScrollBar::MemoList",
        ),
        MemoEditor { .. } => (
            lang.pick("메모 › 편집기", "Memo › Editor"),
            "ScrollBar::MemoEditor",
        ),
        TranslateSource => (
            lang.pick("번역 › 원문", "Translate › Source"),
            "ScrollBar::TranslateSource",
        ),
        TranslateResult => (
            lang.pick("번역 › 결과", "Translate › Result"),
            "ScrollBar::TranslateResult",
        ),
    };
    Name::new(section, lang.pick("스크롤바", "Scrollbar"), symbol)
}

fn file_name(lang: UiLanguage, action: files::Action) -> Name {
    use files::Action::*;

    let toolbar = lang.pick("파일 › 도구 모음", "Files › Toolbar");
    let list = lang.pick("파일 › 목록", "Files › List");
    let preview = lang.pick("파일 › 미리보기", "Files › Preview");
    let selected = lang.pick("파일 › 선택 항목", "Files › Selection");
    let edit = lang.pick("파일 › 편집", "Files › Edit");
    let (section, symbol) = match action {
        Up => (toolbar, "Files::Up"),
        Home => (toolbar, "Files::Home"),
        Refresh => (toolbar, "Files::Refresh"),
        Retry => (list, "Files::Retry"),
        ToggleHidden => (toolbar, "Files::ToggleHidden"),
        TogglePreview => (toolbar, "Files::TogglePreview"),
        ZoomIn => (preview, "Files::ZoomIn"),
        ZoomOut => (preview, "Files::ZoomOut"),
        ZoomFit => (preview, "Files::ZoomFit"),
        PreviousPage => (preview, "Files::PreviousPage"),
        NextPage => (preview, "Files::NextPage"),
        TogglePlayback => (preview, "Files::TogglePlayback"),
        Clear => (lang.pick("파일 › 검색", "Files › Search"), "Files::Clear"),
        Select(_) => (list, "Files::Select"),
        SelectPreview(..) => (preview, "Files::SelectPreview"),
        ColumnParent(_) => (preview, "Files::ColumnParent"),
        Activate(_) => (list, "Files::Activate"),
        Open => (selected, "Files::Open"),
        CopyPath => (selected, "Files::CopyPath"),
        Terminal => (selected, "Files::Terminal"),
        Attach => (selected, "Files::Attach"),
        NewFile => (toolbar, "Files::NewFile"),
        NewFolder => (toolbar, "Files::NewFolder"),
        Rename => (selected, "Files::Rename"),
        Trash => (selected, "Files::Trash"),
        Confirm => (edit, "Files::Confirm"),
        Cancel => (edit, "Files::Cancel"),
    };
    Name::new(section, action.label(lang), symbol)
}

fn keyhub_name(lang: UiLanguage, action: keyhub::Action) -> Name {
    use keyhub::Action::*;

    let hub = lang.pick("키허브", "KeyHub");
    let vault = lang.pick("키허브 › 개인 금고", "KeyHub › Vault");
    let providers = lang.pick("키허브 › AI 도구", "KeyHub › AI tools");
    let keyring = lang.pick("키허브 › 앱 키링", "KeyHub › App keyring");
    let browsers = lang.pick("키허브 › 브라우저", "KeyHub › Browsers");
    let (section, symbol) = match action {
        Refresh => (hub, "KeyHub::Refresh"),
        Section(_) => (hub, "KeyHub::Section"),
        Chat(_) => (providers, "KeyHub::Chat"),
        Translation(_) => (providers, "KeyHub::Translation"),
        Login(_) => (providers, "KeyHub::Login"),
        AddKey(_) => (providers, "KeyHub::AddKey"),
        ReplaceKey(_) => (providers, "KeyHub::ReplaceKey"),
        RemoveKey(_) => (providers, "KeyHub::RemoveKey"),
        CreateVault => (vault, "KeyHub::CreateVault"),
        ImportKeys => (vault, "KeyHub::ImportKeys"),
        UnlockVault => (vault, "KeyHub::UnlockVault"),
        LockVault => (vault, "KeyHub::LockVault"),
        ChangePassphrase => (vault, "KeyHub::ChangePassphrase"),
        UnlockSystem => (keyring, "KeyHub::UnlockSystem"),
        LockSystem => (keyring, "KeyHub::LockSystem"),
        Accounts(_) => (browsers, "KeyHub::Accounts"),
        SiteData(_) => (browsers, "KeyHub::SiteData"),
        AddPassword => (vault, "KeyHub::AddPassword"),
        AddToken => (vault, "KeyHub::AddToken"),
        EditItem(_) => (vault, "KeyHub::EditItem"),
        ViewItem(_) => (vault, "KeyHub::ViewItem"),
        ViewPrevious(..) => (vault, "KeyHub::ViewPrevious"),
        DeleteItem(_) => (vault, "KeyHub::DeleteItem"),
    };
    Name::new(section, action.label(lang), symbol)
}

fn numeric_setting(lang: UiLanguage, field: UiNumField, step: i8) -> Name {
    let section = [
        (UiNumField::OPACITY_FIELDS, 1),
        (UiNumField::DRAWER_FIELDS, 3),
        (UiNumField::CHAT_FIELDS, 4),
        (UiNumField::KEYMAP_FIELDS, 7),
        (UiNumField::SYSTEM_FIELDS, 8),
    ]
    .into_iter()
    .find(|(fields, _)| fields.contains(&field))
    .map_or(lang.pick("설정", "Settings"), |(_, i)| {
        system_tab::settings_section(lang, i)
    });
    let symbol = if step < 0 {
        "SettingsUiNumStep (-)"
    } else {
        "SettingsUiNumStep (+)"
    };
    Name::new(section, field.localized_label(lang), symbol)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ClickAction::*;
    use UiLanguage::{En, Ko};

    #[test]
    fn window_markers_are_localized_and_independent_of_window_id() {
        for id in [1, u64::MAX] {
            assert_eq!(
                action_name(Ko, MapFocus(id)),
                Some(Name::new(
                    "사이드바 › 작업공간 미니맵",
                    "창 마커",
                    "MapFocus"
                ))
            );
            assert_eq!(
                action_name(En, MapFocus(id)),
                Some(Name::new(
                    "Sidebar › Workspace minimap",
                    "Window marker",
                    "MapFocus"
                ))
            );
        }
    }

    #[test]
    fn item_references_do_not_change_component_names() {
        for (first, other) in [
            (
                Files(files::Action::Select(0)),
                Files(files::Action::Select(13)),
            ),
            (
                KeyHub(keyhub::Action::ViewPrevious(1, 2)),
                KeyHub(keyhub::Action::ViewPrevious(19, 7)),
            ),
            (CopyCodeBlock(0, 1), CopyCodeBlock(5, 8)),
            (CopyToTerminal(0, 1), CopyToTerminal(5, 8)),
            (TermSelectSession(0), TermSelectSession(3)),
        ] {
            assert_eq!(
                action_name(En, first).unwrap(),
                action_name(En, other).unwrap()
            );
        }
    }

    #[test]
    fn tabs_and_scrollbars_name_their_destination() {
        let tab = |id: TabId| action_name(En, SelectTab(id.index())).unwrap();
        assert_eq!(tab(TabId::Translate).label, "Translate");
        assert_eq!(tab(TabId::Term).label, "Terminal");
        assert_eq!(tab(TabId::Memo).symbol, "SelectTab");
        let scroll = |target| {
            let bar = crate::state::scrollbar::ScrollBar::new(target, 10, 2, 3);
            action_name(En, ScrollBar(bar)).unwrap()
        };
        let input = scroll(ScrollTarget::AiInput { preedit_len: 0 });
        assert_eq!(input, scroll(ScrollTarget::AiInput { preedit_len: 9 }));
        assert_ne!(input.section, scroll(ScrollTarget::AiFeed).section);
        assert_ne!(
            scroll(ScrollTarget::Files).symbol,
            scroll(ScrollTarget::FilePreview).symbol
        );
    }

    #[test]
    fn shared_labels_still_identify_the_control() {
        for lang in [Ko, En] {
            let identify = |action| action_name(lang, action).unwrap();
            let chrome = identify(PopupToggleLargeChrome);
            assert_eq!(
                chrome.label,
                lang.pick("팝업 메뉴 크게", "Larger popup controls")
            );
            assert_ne!(chrome.symbol, identify(PopupSizeCycle).symbol);
            let row = identify(Files(files::Action::Activate(4)));
            let button = identify(Files(files::Action::Open));
            assert_ne!(row.section, button.section);
            assert_ne!(row.symbol, button.symbol);
            assert_eq!(
                identify(Files(files::Action::TogglePreview)).symbol,
                "Files::TogglePreview"
            );
            let vault = identify(KeyHub(keyhub::Action::UnlockVault));
            let system = identify(KeyHub(keyhub::Action::UnlockSystem));
            assert_ne!(vault.section, system.section);
            assert_ne!(vault.symbol, system.symbol);
            assert_ne!(
                identify(TranslateCycleTone).section,
                identify(PopupCycleTone).section
            );
        }
    }
}
