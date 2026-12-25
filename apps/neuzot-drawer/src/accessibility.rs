//! Semantics for the drawer's presented scene. No coordinate injection.
//! The same click actions go through the same reducer as pointer events.
use crate::AppState;
use crate::app::AppCommand;
use crate::services::ai_backend::{AiEffort, CodexSandbox, backend_display_name};
use crate::state::{
    DomainState, TabId,
    ai_state::{AI_SLASH_COMMANDS, AiSelector, AttachmentKind},
    drawer::SurfaceMode,
    files::Action as FileAction,
    memo::MemoView,
};
use crate::ui::{ClickAction, HitBox, ai_tab::selector_items, layout::DrawerScene};
use neuzot_ui::accessibility::{
    Action, ActionData, Event, Frame, Node, NodeId, ROOT, Rect, Role, Window,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    Control(ClickAction),
    Sidebar,
    Editor(TabId),
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::new(x.into(), y.into(), (x + w).into(), (y + h).into())
}

fn named(role: Role, name: &str) -> Node {
    let mut node = Node::new(role);
    node.set_label(name);
    node
}

fn selector_name(d: &DomainState, selector: AiSelector) -> String {
    let lang = d.theme.ui_config.language;
    match selector {
        AiSelector::Provider => format!("{} · {}", lang.pick("제공자", "Provider"), backend_display_name(&d.ai.cli_backend)),
        AiSelector::Model => {
            let label = match d.ai.cli_backend.as_str() {
                "codex" => d.ai.localized_model_label(lang),
                "agy" => d.ai.localized_model_label(lang),
                _ => lang.pick("기본 모델", "Default model"),
            };
            format!("{} · {label}", lang.pick("모델", "Model"))
        }
        AiSelector::Permission => lang.pick("작업공간 쓰기", "Workspace write access").into(),
        AiSelector::Plugins => lang.pick("플러그인", "Plugins").into(),
    }
}

fn label(d: &DomainState, a: ClickAction) -> Option<String> {
    use ClickAction::*;
    use crate::config::UiLanguage::{En, Ko};
    use crate::state::{calendar::Navigation, control_state::SidebarPage as Page};
    let lang = d.theme.ui_config.language;
    let t = &d.translate;
    let ai = &d.ai;
    Some(
        match a {
            SelectTab(i) => TabId::ALL.get(i)?.label(lang),
            Files(action) => return d.files.action_name(action, lang),
            ToggleCompact if d.drawer.compact => lang.pick("드로어 열기", "Open drawer"),
            ToggleCompact => lang.pick("본문 접기", "Collapse drawer"),
            ToggleSidebar => {
                if d.drawer.sidebar_open {
                    lang.pick("사이드바 접기", "Collapse sidebar")
                } else {
                    lang.pick("사이드바 열기", "Open sidebar")
                }
            }
            ToggleDrawerSide => lang.pick("드로어 위치 전환", "Switch drawer side"),
            ToggleTheme => return Some(d.theme.menu_theme_label()),
            ToggleLightDark if d.theme.theme.is_light > 0.5 => lang.pick("어둡게 전환", "Switch to dark mode"),
            ToggleLightDark => lang.pick("밝게 전환", "Switch to light mode"),
            SidebarPage(Page::Alerts) => lang.pick("알림", "Alerts"),
            SidebarPage(Page::Calendar) => lang.pick("달력", "Calendar"),
            Calendar(Navigation::Previous) => lang.pick("이전 달", "Previous month"),
            Calendar(Navigation::Next) => lang.pick("다음 달", "Next month"),
            Calendar(Navigation::Today) => {
                let cal = &d.control.calendar;
                let month = cal.view()?.label(lang);
                let (today, day) = cal.today()?;
                let current = today.label(lang);
                return Some(match lang {
                    Ko => format!("{month} · 오늘 {current} {day}일로 돌아가기"),
                    En => format!("{month} · Return to today, {day} {current}"),
                });
            }
            CycleWorkspace => lang.pick("다음 작업공간", "Next workspace"),
            CycleLayout => lang.pick("창 배치 변경", "Change window layout"),
            Workspace(n) => return Some(format!("{} {n}", lang.pick("작업공간", "Workspace"))),
            BeginMove(_) if d.comp.moving.is_some() => lang.pick("창 이동 취소", "Cancel window move"),
            BeginMove(_) => lang.pick("창 이동", "Move window"),
            OpenDashboard => lang.pick("에이전트 대시보드 열기", "Open agent dashboard"),
            Git(action) => {
                use crate::state::git_files::Action;
                let name = action.name(lang).0;
                match action {
                    Action::Open(Some(i), _) | Action::Repository(Some(i)) => {
                        let r = d.control.status.git.get(i)?;
                        return Some(format!("{} · {name}", r.name.as_deref().unwrap_or(lang.pick("홈", "Home"))));
                    }
                    Action::File(rev, i) | Action::Copy(rev, i) => {
                        let view = d.control.git.as_ref().filter(|view| view.revision == rev)?;
                        let file = view.rows.get(i)?;
                        return Some(format!("{name} · {}", file.path.display()));
                    }
                    _ => name,
                }
            }
            OpenActivity => lang.pick("최근 에이전트 활동 열기", "Open recent agent activity"),
            ActivityTask(id) => return Some(crate::ui::dashboard::task_label(d.control.activity.find(id)?, d.control.activity.feed.as_ref()?.now, lang)),
            CloseDashboard if d.control.activity.detail.is_some() => lang.pick("활동 목록으로 돌아가기", "Back to activity"),
            CloseDashboard if d.control.dashboard_page == crate::state::control_state::DashboardPage::Activity =>
                lang.pick("최근 활동 닫기", "Close recent activity"),
            Quota(command) => crate::ui::dashboard::quota_label(command, lang),
            DashboardPage(crate::state::control_state::DashboardPage::Limits) =>
                return Some(crate::ui::dashboard::quota_summary(&d.control, lang)),
            DashboardPage(page) => crate::ui::dashboard::page_title(page, lang),
            DashboardBucket(i) => return crate::ui::dashboard::bucket_label(&d.control, i, lang),
            DashboardPeriod(week) => crate::ui::dashboard::period(week, lang),
            DashboardOffset(n) => crate::ui::dashboard::cost_offset_label(&d.control, n, lang)
                .unwrap_or_else(|| if n > d.control.dashboard_offset {
                    lang.pick("다음 기록", "Next records")
                } else {
                    lang.pick("이전 기록", "Previous records")
                }),
            CloseDashboard => lang.pick("대시보드 닫기", "Close dashboard"),
            SidebarNotification(key) | ControlNotification(key) => {
                let note = d.control.notification(key)?;
                let name = note.sender();
                let name = if name.is_empty() { lang.pick("알림", "Alert") } else { name };
                return Some(match lang {
                    Ko => format!("알림 {} · {name} 열기", key.index + 1),
                    En => format!("Notification {} · Open {name}", key.index + 1),
                });
            }
            SidebarAlerts => {
                let count = d.control.snapshot.notifications.len();
                return Some(match lang {
                    Ko => format!("알림 {count}개 보기"),
                    En if count == 1 => "View 1 notification".into(),
                    En => format!("View {count} notifications"),
                });
            }
            ControlRefresh => lang.pick("새로고침", "Refresh"),
            ControlSelectSection(i) => crate::state::control_state::ControlSection::from_index(i).label(lang),
            ControlAudioVol(_, delta) if delta > 0 => lang.pick("음량 높이기", "Volume up"),
            ControlAudioVol(..) => lang.pick("음량 낮추기", "Volume down"),
            ControlAudioMute(_) => lang.pick("음소거 전환", "Toggle mute"),
            ControlToggleWifi => lang.pick("와이파이 전환", "Toggle Wi-Fi"),
            ControlToggleBtPower => lang.pick("블루투스 전환", "Toggle Bluetooth"),
            ControlToggleDnd => lang.pick("방해 금지 전환", "Toggle Do Not Disturb"),
            ControlClearNotifications => lang.pick("알림 모두 지우기", "Clear notifications"),
            ControlActivateItem(i) => return d.control.item_label(i, lang),
            ControlMediaPrev => lang.pick("이전 곡", "Previous track"),
            ControlMediaNext => lang.pick("다음 곡", "Next track"),
            ControlMediaPlayPause => {
                let media = d.control.snapshot.media.as_ref()?;
                let verb = if media.status.eq_ignore_ascii_case("playing") {
                    lang.pick("일시 정지", "Pause")
                } else {
                    lang.pick("재생", "Play")
                };
                return Some(format!("{verb} · {}", media.title));
            }
            MoveHere(_, n) => return Some(match lang {
                Ko => format!("작업공간 {n}으로 이동"),
                En => format!("Move to workspace {n}"),
            }),
            MapFocus(id) => {
                let win = d.comp.windows.iter().find(|w| w.id == id)?;
                let app = crate::state::apps_state::window_app(&d.apps.all_apps, &win.app_id);
                let alert = d.control.snapshot.notifications.iter().any(|n| n.matches_app(&win.app_id, app));
                return Some(format!(
                    "{} · {}{}",
                    lang.pick("창 전환", "Switch to window"),
                    if win.title.is_empty() {
                        &win.app_id
                    } else {
                        &win.title
                    },
                    if alert { lang.pick(" · 앱 알림 있음", " · App notification available") } else { "" }
                ));
            }
            MenuLocus => lang.pick("Omni-Locus 열기", "Open Omni-Locus"),
            OpenWindows => lang.pick("창 전체 보기", "Show all windows"),
            OpenSidebarMenu => return None,
            MenuInspect => crate::ui::modals::inspect_label(lang),
            MenuInfo => lang.pick("정보", "About"),
            MenuQuit => lang.pick("종료", "Quit"),
            CloseInfoModal => lang.pick("정보 닫기", "Close About"),
            ModalCard => return None,
            SettingsToggleColorScheme => lang.pick("색상 모드 전환", "Switch color mode"),
            SettingsSyncMatugen => lang.pick("테마 색상 동기화", "Sync theme colors"),
            SettingsAccent(i) => return Some(format!("{} {}", lang.pick("강조색", "Accent color"), i + 1)),
            SettingsFontDec => lang.pick("글자 크기 줄이기", "Decrease font size"),
            SettingsFontInc => lang.pick("글자 크기 키우기", "Increase font size"),
            SettingsCycleIconTheme => lang.pick("아이콘 테마 변경", "Change icon theme"),
            SettingsIconSizeDec => lang.pick("아이콘 크기 줄이기", "Decrease icon size"),
            SettingsIconSizeInc => lang.pick("아이콘 크기 키우기", "Increase icon size"),
            SettingsOpenConfig => lang.pick("comp.json 열기", "Open comp.json"),
            SettingsWordFocusInput => lang.pick("환영 문구 입력", "Enter greeting"),
            SettingsWordSave => lang.pick("환영 문구 저장", "Save greeting"),
            SettingsWordEdit(i) => return Some(match lang {
                Ko => format!("환영 문구 {} 편집", i + 1),
                En => format!("Edit greeting {}", i + 1),
            }),
            SettingsWordDelete(i) => return Some(match lang {
                Ko => format!("환영 문구 {} 삭제", i + 1),
                En => format!("Delete greeting {}", i + 1),
            }),
            SettingsToggleHeroLoop => lang.pick("환영 문구 반복", "Rotate greetings"),
            SettingsCompCycleDecoration => lang.pick("창 장식 변경", "Change window decorations"),
            SettingsCompCycleLayout => lang.pick("기본 창 배치 변경", "Change default window layout"),
            SettingsCompGapStep(n) => return Some(format!("{} {n:+}", lang.pick("창 간격", "Window gaps"))),
            SettingsToggleSection(n) => crate::ui::system_tab::settings_section(lang, n),
            SettingsUiNumStep(field, step) => return Some(format!("{} {step:+}", field.localized_label(lang))),
            SettingsToggleCustomColors => lang.pick("사용자 지정 색상", "Custom colors"),
            SettingsUiColorFocus(field) => field.localized_label(lang),
            SettingsUiColorCommit => lang.pick("색상 적용", "Apply color"),
            SettingsUiColorCancel => lang.pick("색상 취소", "Cancel color change"),
            LaunchApp(i) => {
                let app = d.apps.all_apps.get(i)?;
                if lang == En || app.local_name.is_empty() {
                    &app.name
                } else {
                    &app.local_name
                }
            }
            Memo(action) => crate::ui::memo_tab::label(action, &d.memo, lang),
            MemoNew => lang.pick("새 메모", "New memo"),
            MemoList => lang.pick("메모 목록", "Memo list"),
            MemoRetry => lang.pick("다시 시도", "Retry"),
            MemoOpen(i) => crate::ui::memo_tab::title(d.memo.notes.get(i)?.title(), lang),
            AppsClearSearch => lang.pick("앱 검색어 지우기", "Clear app search"),
            ShowApps => lang.pick("앱", "Apps"),
            AppsSetViewMode(mode) => mode.label(lang),
            SettingsFiles(pref) => pref.label(lang),
            AiToggleSelector(kind) => return Some(selector_name(d, kind)),
            AiPluginsPage(n) => {
                if n < 0 {
                    lang.pick("이전 플러그인", "Previous plugins")
                } else {
                    lang.pick("다음 플러그인", "Next plugins")
                }
            }
            AiSelectSandbox(_) => lang.pick("작업공간 쓰기", "Workspace write access"),
            AiSelectBackend(_) | AiSelectModel(_) => {
                return selector_items(ai, ai.selector?, d.theme.ui_config.language)
                    .into_iter()
                    .find(|item| item.action == a)
                    .map(|item| item.label);
            }
            AiToggleEffortMenu => {
                return Some(format!(
                    "{} · {}", lang.pick("추론 강도", "Reasoning effort"),
                    ai.effort_label(lang)
                ));
            }
            AiSelectEffort(i) => AiEffort::ALL
                .get(i)
                .map_or(lang.pick("자동", "Auto"), |e| e.display_name()),
            Request(action) => {
                use crate::state::request::Action;
                if let Action::View(i) | Action::Toggle(i) | Action::Pick(i) = action
                    && let Some(row) = ai.panel.as_ref().and_then(|panel| panel.rows.get(i))
                {
                    let verb = match action {
                        Action::Toggle(_) if row.enabled => lang.pick("제외하기", "Exclude"),
                        Action::Toggle(_) => lang.pick("포함하기", "Include"),
                        _ => action.label(lang),
                    };
                    return Some(format!("{verb} · {}", row.label));
                }
                action.label(lang)
            }
            AiToggleCmdPalette => lang.pick("명령과 스킬", "Commands and skills"),
            AiPalettePage(n) if n < 0 => lang.pick("이전 명령과 스킬", "Previous commands and skills"),
            AiPalettePage(_) => lang.pick("다음 명령과 스킬", "Next commands and skills"),
            AiInsertSkill(i) => return Some(format!("{} · {}", lang.pick("스킬", "Skill"), ai.catalog.skills.get(i)?)),
            AiAttachFile => lang.pick("파일 첨부", "Attach file"),
            AiRemoveAttachment(i) => {
                let attachment = ai.attachments.get(i)?;
                let scope = match attachment.kind {
                    AttachmentKind::FullText => lang.pick("파일 전문", "Full file text"),
                    AttachmentKind::Excerpt => lang.pick(
                        "파일 앞부분 최대 64 KiB와 전체 경로",
                        "Up to the first 64 KiB of text and the full file path",
                    ),
                    AttachmentKind::PathOnly => lang.pick(
                        "파일 내용 없이 전체 경로만",
                        "Full file path only, no file contents",
                    ),
                    AttachmentKind::FolderPath => lang.pick(
                        "하위 항목 없이 폴더 전체 경로만",
                        "Full folder path only, no folder contents",
                    ),
                };
                let remove = lang.pick("보내지 않은 첨부 제거", "Remove unsent attachment");
                return Some(format!("{remove} · {} · {scope}", attachment.label));
            }
            AiClear => lang.pick("새 대화", "New chat"),
            AiToggleHistory => lang.pick("대화 기록", "Chat history"),
            AiLoadSession(i) => return Some(format!("{} · {}", lang.pick("대화 열기", "Open chat"), ai.sessions.get(i)?.title)),
            AiDeleteSession(i) => {
                return Some(format!("{} · {}", lang.pick("대화 삭제", "Delete chat"), ai.sessions.get(i)?.title));
            }
            AiSendOrStop if ai.is_waiting_auth_code() => lang.pick("인증 코드 제출", "Submit verification code"),
            AiSendOrStop if ai.generating => lang.pick("응답 중지", "Stop response"),
            AiSendOrStop => lang.pick("메시지 전송", "Send message"),
            AiQuickPrompt(i) => crate::ui::ai_tab::quick_action(AI_SLASH_COMMANDS.get(i)?.2, lang).1,
            AiAuthOpenUrl => lang.pick("인증 페이지 열기", "Open sign-in page"),
            AiAuthInjectClipboard => lang.pick("인증 코드 붙여넣기", "Paste verification code"),
            AiAuthOpenTerminal => lang.pick("인증 터미널 열기", "Open sign-in terminal"),
            AiAuthDismiss => lang.pick("인증 안내 닫기", "Dismiss sign-in instructions"),
            CopyAiMessage(i) => return Some(match lang {
                Ko => format!("메시지 {} 복사", i + 1),
                En => format!("Copy message {}", i + 1),
            }),
            CopyCodeBlock(_, i) => return Some(match lang {
                Ko => format!("코드 블록 {} 복사", i + 1),
                En => format!("Copy code block {}", i + 1),
            }),
            CopyToTerminal(_, i) => return Some(match lang {
                Ko => format!("코드 블록 {} 명령 복사 후 터미널로 이동", i + 1),
                En => format!("Copy command from code block {} and switch to Terminal", i + 1),
            }),
            TranslateToggleMode => {
                return Some(format!("{} · {}", lang.pick("번역 모드", "Translation mode"), lang.pick(t.force_mode.drawer_label(), t.force_mode.short_label())));
            }
            TranslateCycleTarget => {
                return Some(format!("{} · {}", lang.pick("번역 언어", "Target language"), lang.pick(t.force_target.drawer_label(), t.force_target.short_label())));
            }
            TranslateCycleTone => return Some(format!("{} · {}", lang.pick("말투", "Tone"), lang.pick(t.tone.drawer_label(), t.tone.english_label()))),
            TranslateToggleAlt => lang.pick("대안 번역", "Alternative translations"),
            TranslateToggleHistory => lang.pick("번역 기록", "Translation history"),
            TranslateToggleSettings => lang.pick("번역 설정", "Translation settings"),
            TranslateToggleGlossary => lang.pick("용어집", "Glossary"),
            PopupCycleMode => lang.pick("팝업 번역 모드", "Popup translation mode"),
            PopupCycleTarget => lang.pick("팝업 번역 언어", "Popup target language"),
            PopupCycleTone => lang.pick("팝업 말투", "Popup tone"),
            PopupToggleAlt => lang.pick("팝업 대안 번역", "Popup alternative translations"),
            PopupToggleLargeChrome => lang.pick("팝업 메뉴 크기 전환", "Toggle larger popup controls"),
            PopupToggleGlossary => lang.pick("팝업 용어집", "Popup glossary"),
            PopupFontDec => lang.pick("팝업 글자 줄이기", "Decrease popup font size"),
            PopupFontInc => lang.pick("팝업 글자 키우기", "Increase popup font size"),
            PopupSizeCycle => lang.pick("팝업 크기 변경", "Change popup size"),
            TranslateGlossaryAddCurrent => lang.pick("용어 추가", "Add glossary term"),
            TranslateGlossaryRemove(i) => return Some(match lang {
                Ko => format!("용어 {} 삭제", i + 1),
                En => format!("Delete glossary term {}", i + 1),
            }),
            TranslateClear => lang.pick("번역 입력 지우기", "Clear source text"),
            TranslateSwap => lang.pick("원문과 번역 교환", "Swap source text and translation"),
            TranslatePaste => lang.pick("붙여넣기", "Paste"),
            TranslateRun => lang.pick("번역 실행", "Translate"),
            TranslateRetryDeep => lang.pick("다시 번역", "Retry translation"),
            TranslateCopy => lang.pick("번역 복사", "Copy translation"),
            TranslateHistoryPick(i) => return Some(format!("{} {}", lang.pick("번역 기록", "Translation history entry"), i + 1)),
            TranslateHistoryPage(dir) => {
                if dir == 0 {
                    lang.pick("첫 페이지", "First page")
                } else {
                    lang.pick("번역 기록 페이지 전환", "Change translation history page")
                }
            }
            ClearKbdSearch => lang.pick("키보드 검색 지우기", "Clear keyboard search"),
            SetLanguage(choice) => choice.pick("한국어", "English"),
            KeyHub(action) => {
                return Some(match action.index() {
                    None if action != crate::state::keyhub::Action::Refresh => {
                        use crate::state::keyhub::Action;
                        match action {
                            Action::Accounts(b) | Action::SiteData(b) => format!("{} {}", b.name(), action.label(lang)),
                            Action::ViewPrevious(id, version) => {
                                let entry = &d.hub.item(id)?.entry;
                                format!("{} · {} · {} #{}", entry.name, entry.account, action.label(lang), version)
                            }
                            Action::ViewItem(id) | Action::EditItem(id) | Action::DeleteItem(id) => {
                                let entry = &d.hub.item(id)?.entry;
                                format!("{} · {} · {} {}", entry.name, entry.account, id, action.label(lang))
                            }
                            _ => action.label(lang).into(),
                        }
                    }
                    Some(i) if matches!(action, crate::state::keyhub::Action::RemoveKey(_)) => format!("{} {}", d.hub.snapshot.providers.get(i)?.name, lang.pick("API 키 삭제", "Delete API key")),
                    Some(i) => format!("{} {}", d.hub.snapshot.providers.get(i)?.name, action.label(lang)),
                    None => d.theme.ui_config.language.pick("느좃키허브 새로고침", "Refresh Neuzot KeyHub").into(),
                });
            }
            SetSystemSubTab(tab) => tab.label(d.theme.ui_config.language),
            SettingsPointer(action) => {
                crate::ui::system_tab::pointer_action_label(action, d.theme.ui_config.language)
            },
            TermRestart => lang.pick("터미널 다시 시작", "Restart terminal"),
            TermJumpToLatest => lang.pick("최신 출력으로 이동", "Jump to latest output"),
            TermNewSession => lang.pick("터미널 새 세션", "New terminal session"),
            TermSelectSession(i) => {
                return Some(format!(
                    "{} {} · {}", lang.pick("터미널", "Terminal"),
                    i + 1,
                    d.kbd.term_snapshot.sessions.get(i)?.0
                ));
            }
            TermCloseSession(i) => return Some(match lang {
                Ko => format!("터미널 {} 닫기", i + 1),
                En => format!("Close terminal {}", i + 1),
            }),
            TermToggleSearch => lang.pick("터미널 검색", "Search terminal"),
            SelectKbdLayer(i) => return Some(format!("{} {i}", lang.pick("키보드 레이어", "Keyboard layer"))),
            InspectKbdKey(i) => {
                let key = d.kbd.keymap.layers.get(d.kbd.layer)?.keys.get(i)?;
                return Some(format!("{} {} · {} · {}", lang.pick("키", "Key"), i + 1, key.label, key.code));
            }
            StepKbdRoute(true) => lang.pick("다음 키 경로", "Next key route"),
            StepKbdRoute(false) => lang.pick("이전 키 경로", "Previous key route"),
            CopyKbdSource(i) => {
                let path = d.kbd.inspector.source(i, &d.kbd.keymap)?;
                return Some(format!("{} {}", lang.pick("경로 복사", "Copy path"), path.display()));
            }
            ToggleKbdMenu => lang.pick("키보드 선택", "Select keyboard"),
            SelectKeyboard(i) => &d.kbd.keymap.keyboards.get(i)?.name,
            RefreshKbdKeymap => lang.pick("키보드 새로고침", "Refresh keyboard"),
            // Separate surfaces do not belong to this window.
            _ => return None,
        }
        .to_owned(),
    )
}

fn control(d: &DomainState, a: ClickAction, name: &str) -> Node {
    use ClickAction::*;
    let ai = &d.ai;
    let mut n = named(Role::Button, name);
    let mut select = |selected| {
        n.set_role(Role::Tab);
        n.set_selected(selected);
    };
    match a {
        SelectTab(i) => select(d.drawer.active_tab.index() == i),
        Memo(action) => {
            use crate::state::memo::Action as A;
            match action {
                A::Task(at) => {
                    n.set_role(Role::CheckBox);
                    n.set_toggled(matches!(d.memo.editor.text.as_bytes().get(at + 1), Some(b'x' | b'X')).into());
                }
                A::Link(_) => n.set_role(Role::Link),
                A::Toolbar => n.set_toggled(d.memo.prefs.toolbar.into()),
                A::Markers => n.set_toggled(d.memo.prefs.always_show_markers.into()),
                A::SwitchMode => n.set_keyboard_shortcut("Ctrl+E"),
                A::SetMode(mode) => {
                    n.set_toggled((mode == d.memo.prefs.mode).into());
                    n.set_keyboard_shortcut("Ctrl+E");
                }
                A::Reformat => n.set_keyboard_shortcut("Ctrl+Shift+F"),
                A::Diagnostic => n.set_keyboard_shortcut("F8"),
                A::Pick(crate::state::memo::Picker::Document) => n.set_keyboard_shortcut("Ctrl+Shift+L"),
                A::Pick(crate::state::memo::Picker::Fence) => n.set_keyboard_shortcut("Ctrl+Shift+K"),
                A::Choose(format) => {
                    n.set_role(Role::ListBoxOption);
                    n.set_selected(matches!(d.memo.menu, Some(crate::state::memo::Menu::Formats(_, selected)) if selected==format));
                }
                A::Fold(id) => n.set_expanded(!d.memo.analysis.folded.contains(&id)),
                _ => {}
            }
        }
        Files(action) => {
            match action {
                FileAction::Local => n.set_toggled(d.files.page.local().into()),
                FileAction::Store => n.set_toggled((!d.files.page.local()).into()),
                FileAction::ToggleHidden => n.set_toggled(d.files.show_hidden.into()),
                FileAction::TogglePreview => n.set_toggled(d.files.preview.enabled.into()),
                FileAction::TogglePlayback => n.set_toggled(d.files.preview.playing.into()),
                FileAction::Select(index) => {
                    n.set_role(Role::ListBoxOption);
                    n.set_selected(d.files.page.selected_index() == Some(index));
                }
                FileAction::SelectPreview(id, index) => {
                    n.set_role(Role::ListBoxOption);
                    n.set_selected(
                        d.files.preview.columns.get(id).and_then(|col| col.selected) == Some(index),
                    );
                }
                _ => {}
            }
            let shortcut = d.files.shortcut(action);
            if !shortcut.is_empty() {
                n.set_keyboard_shortcut(shortcut);
            }
        }
        KeyHub(action) => {
            use crate::state::keyhub::Action as HubAction;
            if let HubAction::Section(section) = action {
                n.set_role(Role::RadioButton);
                n.set_toggled((d.hub.section == section).into());
            }
            if !d.hub.available(action) {
                n.set_disabled();
            }
            if let Some(p) = action.index().and_then(|i| d.hub.snapshot.providers.get(i)) {
                match action {
                    HubAction::Chat(_) => n.set_toggled((p.id == d.hub.snapshot.chat).into()),
                    HubAction::Translation(_) => n.set_toggled((p.id == d.hub.snapshot.translation).into()),
                    _ => {}
                }
            }
        }
        ShowApps => select(d.apps.view_mode != crate::state::apps_state::AppsViewMode::Files),
        AppsSetViewMode(crate::state::apps_state::AppsViewMode::Files) => {
            select(d.apps.view_mode == crate::state::apps_state::AppsViewMode::Files)
        }
        AppsSetViewMode(mode) => {
            n.set_role(Role::RadioButton);
            n.set_toggled((d.apps.view_mode == mode).into());
        }
        SettingsFontInc | SettingsFontDec => {
            let lang = d.theme.ui_config.language;
            n.set_description(format!(
                "{:.0}px · {}",
                d.drawer.font_size,
                lang.pick("드로어 폭에 맞춰 크기 조정", "Text fits the drawer width"),
            ));
        }
        SettingsFiles(pref) => {
            n.set_role(Role::Switch);
            n.set_toggled(pref.enabled(&d.files).into());
        }
        SetLanguage(choice) => n.set_toggled((choice == d.theme.ui_config.language).into()),
        SetSystemSubTab(tab) => select(d.kbd.system_tab == tab),
        InspectKbdKey(i) => n.set_toggled((d.kbd.inspector.selected == Some(i)).into()),
        SelectKbdLayer(i) => select(d.kbd.layer == i),
        SidebarPage(page) => select(d.control.sidebar_page == page),
        DashboardPage(page) => select(d.control.dashboard_page == page),
        Quota(crate::services::quota::Command::Alerts(_)) => {
            n.set_role(Role::Switch);
            n.set_toggled(d.control.quotas.alerts.into());
        }
        Git(crate::state::git_files::Action::Filter(filter)) => {
            select(d.control.git.as_ref().is_some_and(|v| v.filter == filter))
        }
        Git(crate::state::git_files::Action::Untracked) => {
            n.set_toggled(d.control.git.as_ref().is_some_and(|v| v.include_untracked).into())
        }
        DashboardBucket(i) => n.set_toggled((d.control.dashboard_bucket == Some(i)).into()),
        DashboardPeriod(week) => select(d.control.dashboard_week == week),
        ControlNotification(key) => n.set_selected(d.control.selected == key.index),
        ControlSelectSection(i) => select(d.control.section as usize == i),
        ControlToggleDnd => n.set_toggled(d.control.snapshot.dnd_enabled.into()),
        ControlToggleBtPower => n.set_toggled(d.control.snapshot.bluetooth.powered.into()),
        ControlToggleWifi => n.set_toggled(d.control.snapshot.wifi_enabled.unwrap_or(false).into()),
        TermSelectSession(i) => select(d.kbd.term_snapshot.active_session == i),
        ToggleCompact => n.set_expanded(!d.drawer.compact),
        ToggleSidebar => n.set_expanded(d.drawer.sidebar_open),
        ToggleKbdMenu => n.set_expanded(d.kbd.kbd_menu_open),
        AiToggleHistory => n.set_expanded(ai.history_open),
        AiToggleSelector(kind) => n.set_expanded(ai.selector == Some(kind)),
        AiToggleEffortMenu => n.set_expanded(ai.effort_menu_open),
        AiToggleCmdPalette => n.set_expanded(ai.is_cmd_palette_visible()),
        AiSelectSandbox(_) => {
            n.set_role(Role::Switch);
            n.set_toggled((ai.sandbox == CodexSandbox::WorkspaceWrite).into());
            if let Ok(path) = std::env::current_dir() {
                n.set_description(path.to_string_lossy().into_owned());
            }
        }
        AiSelectBackend(_) | AiSelectModel(_) | AiSelectEffort(_) | SelectKeyboard(_) => {
            let selected = match a {
                AiSelectEffort(i) => {
                    ai.profile.effort(&ai.cli_backend) == AiEffort::ALL.get(i).copied()
                }
                SelectKeyboard(i) => d.kbd.keymap.keyboards.get(i).is_some_and(|k| k.active),
                _ => ai.selector.is_some_and(|kind| {
                    selector_items(ai, kind, d.theme.ui_config.language)
                        .iter()
                        .any(|item| item.action == a && item.selected)
                }),
            };
            n.set_role(Role::MenuItemRadio);
            n.set_toggled(selected.into());
        }
        AiSendOrStop
            if !ai.generating && ai.input.text.trim().is_empty() && ai.attachments.is_empty() =>
        {
            n.set_disabled()
        }
        MapFocus(id) => n.set_toggled(
            d.comp
                .windows
                .iter()
                .any(|v| v.id == id && v.is_focused)
                .into(),
        ),
        Workspace(i) => n.set_toggled((d.comp.active_workspace == i).into()),
        TranslateToggleAlt => n.set_toggled(d.translate.alt_mode.into()),
        TranslateToggleHistory => n.set_expanded(d.translate.history_open),
        TranslateToggleSettings => n.set_expanded(d.translate.settings_open),
        TranslateToggleGlossary => n.set_expanded(d.translate.glossary_open),
        TermToggleSearch => n.set_expanded(d.kbd.term_search_open),
        SettingsToggleHeroLoop => n.set_toggled(d.theme.ui_config.ai_hero_loop_refresh.into()),
        SettingsToggleCustomColors => {
            n.set_toggled(d.theme.ui_config.colors.use_custom_colors.into())
        }
        _ => {}
    }
    if !n.is_disabled() {
        n.add_action(Action::Click);
    }
    n
}

fn editor(d: &DomainState) -> bool {
    !d.locus.is_open
        && !d.drawer.info_modal_open
        && !d.drawer.menu_open
        && d.drawer.active_input_box.is_some()
        && d.active_input().is_some()
        && !(d.drawer.active_tab == TabId::Ai && d.ai.is_waiting_auth_code())
}

fn memo_editor_key(d: &DomainState) -> String {
    match d.memo.view {
        MemoView::List => "memo.search".into(),
        MemoView::Editor => format!("memo.editor.{:?}", d.memo.active_id()),
    }
}

fn file_editor_key(d: &DomainState) -> String {
    format!("files.input.{}", d.files.input_epoch)
}

pub(crate) fn file_control_key(d: &DomainState, action: FileAction) -> String {
    use FileAction::*;
    let key = format!(
        "files.{}.{}.{action:?}",
        d.files.serial, d.files.input_epoch
    );
    if matches!(action, Open | CopyPath | Terminal | Attach | Rename | Trash) {
        let target = d
            .files
            .preview
            .columns
            .action()
            .or_else(|| d.files.page.selected_index().map(Select));
        format!("{key}.{target:?}")
    } else {
        key
    }
}

fn add_editor(d: &DomainState, f: &mut Frame<Target>, parent: NodeId) {
    if !editor(d) {
        return;
    }
    let Some((x, y, w, h, _)) = d.drawer.active_input_box else {
        return;
    };
    let Some(input) = d.active_input() else {
        return;
    };
    let tab = d.drawer.active_tab;
    let lang = d.theme.ui_config.language;
    let memo_key;
    let file_key;
    let (key, name, role) = match tab {
        TabId::Ai => ("ai.input", lang.pick("메시지 입력", "Message input"), Role::MultilineTextInput),
        TabId::Translate => ("translate.input", lang.pick("번역 원문", "Source text"), Role::MultilineTextInput),
        TabId::Files if d.apps_active() => ("apps.input", lang.pick("앱 검색", "Search apps"), Role::SearchInput),
        TabId::Files => {
            file_key = file_editor_key(d);
            let role = if d.files.editing.is_some() { Role::TextInput } else { Role::SearchInput };
            (file_key.as_str(), d.files.input_label(lang), role)
        }
        TabId::System => ("keyboard.input", lang.pick("키보드 검색", "Search keyboard"), Role::SearchInput),
        TabId::Memo => {
            memo_key = memo_editor_key(d);
            match d.memo.view {
                MemoView::List => (memo_key.as_str(), lang.pick("메모 검색", "Search memos"), Role::SearchInput),
                MemoView::Editor => (memo_key.as_str(), lang.pick("메모 내용", "Memo text"), Role::MultilineTextInput),
            }
        }
        TabId::Term => return,
    };
    let mut n = named(role, name);
    let s = d.drawer.scale.max(1) as f32;
    n.set_bounds(rect(x / s, y / s, w / s, h / s));
    for action in [Action::Focus, Action::SetValue, Action::SetTextSelection] {
        n.add_action(action);
    }
    let id = f.add(parent, key, n, Some(Target::Editor(tab)));
    f.text(
        id,
        key,
        &input.text,
        Some((input.sel_anchor.unwrap_or(input.cursor), input.cursor)),
    );
    f.focus(id);
}

fn bounds(hit: &HitBox) -> Rect {
    rect(hit.x, hit.y, hit.w, hit.h)
}

pub(crate) fn build(d: &DomainState, scene: &DrawerScene, f: &mut Frame<Target>) {
    if d.locus.is_open {
        return;
    }
    let lang = d.theme.ui_config.language;
    let drawer = &d.drawer;
    let tab = drawer.active_tab;
    let modal = drawer.info_modal_open;
    let tabs = if modal || drawer.compact {
        ROOT
    } else {
        f.add(ROOT, "tabs", named(Role::TabList, lang.pick("도구", "Tools")), None)
    };
    let panel = if drawer.compact {
        ROOT
    } else if modal {
        f.add(
            ROOT,
            "dialog",
            named(
                Role::Dialog,
                if drawer.info_modal_open {
                    lang.pick("정보", "About")
                } else {
                    lang.pick("설정", "Settings")
                },
            ),
            None,
        )
    } else {
        f.add(
            ROOT,
            &format!("panel.{tab:?}"),
            named(Role::TabPanel, tab.label(d.theme.ui_config.language)),
            None,
        )
    };
    let sidebar = if drawer.sidebar_open && !modal {
        let mut group = named(Role::Group, lang.pick("작업공간", "Workspaces"));
        group.set_bounds(rect(0., 0., drawer.sidebar_width() as f32, drawer.height as f32));
        group.add_action(Action::ShowContextMenu);
        Some(f.add(ROOT, "sidebar", group, Some(Target::Sidebar)))
    } else {
        None
    };
    if tab == TabId::Ai && d.ai.dashboard_return.is_some() && d.control.git.is_none() && !modal && !drawer.compact {
        for (i, row) in crate::ui::dashboard::accessible(&d.control, lang).into_iter().enumerate() {
            let name = format!("{} {}", row.key, row.value);
            let mut node = Node::new(Role::Label);
            node.set_value(name);
            f.add(panel, &format!("dashboard.{i}"), node, None);
        }
    }
    let mut file_list = None;
    let mut preview_lists = Vec::new();
    if d.files_active() && !modal && !drawer.compact {
        let files = &d.files;
        if let Some(message) = files.status(lang) {
            f.add(panel, "files.status", named(Role::Status, message), None);
        }
        if let Some(action) = files.editing {
            let detail = files.edit_detail(action, lang);
            let context = if action == FileAction::Trash {
                files.trash_question(lang)
            } else {
                action.label(lang)
            };
            f.add(panel, "files.context", named(Role::Heading, &format!("{context} · {detail}")), None);
        } else {
            file_list = Some(f.add(panel, "files.list", named(Role::ListBox, &files.location_name(lang)), None));
            if files.preview.enabled {
                if files.preview.columns.panes().is_empty() {
                    let [x, y, w, h] = files.preview.bounds;
                    let mut node = named(Role::Status, &files.preview_status(lang));
                    node.set_bounds(rect(x, y, w, h));
                    f.add(panel, "files.preview", node, None);
                }
                for col in files.preview.columns.panes() {
                    let [x, y, w, h] = col.bounds;
                    if w > 0. {
                        let mut node =
                            named(Role::ListBox, &col.directory.path().to_string_lossy());
                        node.set_bounds(rect(x, y, w, h));
                        let id = f.add(panel, &format!("files.column.{}", col.id), node, None);
                        preview_lists.push((col.id, id));
                    }
                }
            }
            if files.page.filtered.is_empty() && !files.empty_label(lang).is_empty() {
                f.add(panel, "files.empty", named(Role::Status, files.empty_label(lang)), None);
            }
        }
    }
    let mut memo_list = None;
    let mut memo_selected = None;
    if tab == TabId::Memo && !modal && !drawer.compact {
        if let Some(message) = crate::ui::memo_tab::status(&d.memo, lang) {
            f.add(panel, "memo.status", named(Role::Status, message), None);
        }
        if d.memo.view == MemoView::Editor
            && let Some(label) = crate::ui::memo_tab::diagnostic(&d.memo, lang)
        {
            f.add(panel, "memo.diagnostic", named(Role::Status, &label), None);
        }
        if d.memo.view == MemoView::List {
            let matches = d.memo.matches();
            memo_selected = matches.get(d.memo.highlight).copied();
            memo_list = Some(f.add(panel, "memo.list", named(Role::ListBox, lang.pick("메모 목록", "Memo list")), None));
        } else if d.memo.prefs.mode == crate::state::memo::Mode::Preview
            && let Some((x, y, w, h, _)) = drawer.active_input_box
        {
            let s = drawer.scale.max(1) as f32;
            let mut node = named(Role::Document, lang.pick("메모 프리뷰", "Memo preview"));
            node.set_value(d.memo.layout.displayed_text());
            node.set_bounds(rect(x / s, y / s, w / s, h / s));
            f.add(panel, "memo.preview", node, None);
        }
    }
    add_editor(d, f, panel);
    if matches!(tab, TabId::Ai | TabId::Translate) && !modal && !drawer.compact
        && let Some(review) = d.ai.panel.as_ref()
    {
        let mut note = named(Role::Status, &review.title);
        note.set_value(review.detail.and_then(|index| review.rows.get(index))
            .map_or_else(||review.summary.clone(), |r| format!("{}\n{}", r.label, r.text)));
        let id = f.add(panel, "request.summary", note, None);
        if review.focus.is_none() && drawer.drawer_focused && !drawer.menu_open {
            f.focus(id);
        }
    }
    if !modal && !drawer.compact {
        let s = drawer.scale.max(1) as f32;
        for (i, b) in drawer.output_text_boxes.iter().enumerate() {
            let top = b.top.max(b.clip_top);
            let bottom = b.bottom.min(b.clip_bottom);
            if bottom <= top || b.text.is_empty() {
                continue;
            }
            let mut n = Node::new(Role::Label);
            n.set_value(b.text.clone());
            n.set_bounds(rect(b.left / s, top / s, b.width / s, (bottom - top) / s));
            f.add(panel, &format!("output.{tab:?}.{i}"), n, None);
        }
        if tab == TabId::Term {
            let text = d
                .kbd
                .term_snapshot
                .lines
                .iter()
                .map(|l| l.runs.iter().map(|r| r.text.as_str()).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n");
            let id = f.add(
                panel,
                "terminal",
                named(Role::Terminal, lang.pick("터미널 화면", "Terminal screen")),
                None,
            );
            f.text(id, "terminal", &text, None);
            f.focus(id);
        }
    }
    let mut menu = None;
    let mut menu_index = 0;
    let selected_command = if tab == TabId::Ai && d.ai.is_cmd_palette_visible() {
        d.ai.selected_palette_action()
    } else {
        None
    };
    for hit in &scene.hitboxes {
        use ClickAction::*;
        let a = hit.action;
        if hit.w <= 0. || hit.h <= 0. || hit.y >= drawer.height as f32 || hit.y + hit.h <= 0. {
            continue;
        }
        if a == ModalCard && !modal {
            if menu.is_none() {
                let mut n = named(Role::Menu, lang.pick("메뉴", "Menu"));
                n.set_bounds(bounds(hit));
                let id = f.add(ROOT, "menu", n, None);
                menu = Some(id);
                f.focus(id);
            } else if let Some(parent) = menu
                && tab == TabId::Ai
                && let Some(kind) = d.ai.selector
                && let Some(item) = selector_items(&d.ai, kind, d.theme.ui_config.language).get(menu_index)
            {
                let mut n = Node::new(Role::Label);
                n.set_value(item.label.clone());
                n.set_bounds(bounds(hit));
                let id = f.add(parent, &format!("menu.info.{menu_index}"), n, None);
                if d.ai.selector_row == Some(menu_index) {
                    f.focus(id);
                }
                menu_index += 1;
            } else if let Some(parent) = menu
                && tab == TabId::Ai && !drawer.menu_open
                && let Some(notice) = crate::ui::ai_tab::palette_notice(&d.ai, lang, selected_command.is_none())
            {
                let mut n = named(Role::Status, notice);
                n.set_bounds(bounds(hit));
                f.add(parent, "ai.palette.status", n, None);
            }
            continue;
        }
        let Some(name) = label(d, a) else { continue };
        let mut node = control(d, a, &name);
        node.set_bounds(bounds(hit));
        let parent = if let Files(FileAction::Select(_)) = a {
            file_list.unwrap_or(panel)
        } else if let Files(FileAction::SelectPreview(id, _)) = a {
            preview_lists
                .iter()
                .find(|(col, _)| *col == id)
                .map_or(panel, |(_, node)| *node)
        } else if let MemoOpen(index) = a {
            node.set_role(Role::ListBoxOption);
            node.set_selected(memo_selected == Some(index));
            memo_list.unwrap_or(panel)
        } else if matches!(a, SelectTab(_)) {
            tabs
        } else if let Some(id) = sidebar.filter(|_| drawer.in_sidebar(hit.x) && !drawer.menu_open) {
            id
        } else if let Some(id) = menu.filter(|_| {
            matches!(
                a,
                AiSelectBackend(_)
                    | AiSelectModel(_)
                    | AiSelectEffort(_)
                    | AiPluginsPage(_)
                    | AiQuickPrompt(_)
                    | AiInsertSkill(_)
                    | AiPalettePage(_)
                    | SelectKeyboard(_)
                    | ToggleSidebar
                    | OpenWindows
                    | MenuLocus
                    | MenuInspect
                    | MenuInfo
                    | MenuQuit
                    | ToggleTheme
            )
        }) {
            id
        } else {
            panel
        };
        let key = match a {
            Files(action) => file_control_key(d, action),
            MemoOpen(i) => format!("memo.row.{:?}", d.memo.notes[i].id()),
            AiSelectSandbox(_) => "ai.write".into(),
            AiToggleSelector(kind) => format!("ai.{kind:?}"),
            AiSelectModel(_) | AiInsertSkill(_) | LaunchApp(_) | AiLoadSession(_) | AiDeleteSession(_) => {
                format!("{a:?}.{name}")
            }
            _ => format!("{a:?}"),
        };
        // A chart and its navigation icon open the same page. Expose one tab.
        if matches!(a, DashboardPage(_)) && f.id(&key).is_some() {
            continue;
        }
        let id = f.add(parent, &key, node, Some(Target::Control(a)));
        if let Request(action) = a
            && drawer.drawer_focused && !drawer.menu_open
            && d.ai.panel.as_ref().and_then(|review| review.focus) == Some(action)
        {
            f.focus(id);
        }
        if let ActivityTask(task) = a
            && drawer.drawer_focused && !drawer.menu_open
            && d.control.activity.tasks().get(d.control.dashboard_offset).is_some_and(|t| t.id == task)
        {
            f.focus(id);
        }
        if menu == Some(parent) {
            if (drawer.menu_open && drawer.hovered_action == Some(a))
                || (d.ai.selector_row == Some(menu_index) && d.ai.selector.is_some())
                || selected_command == Some(a)
            {
                f.focus(id);
            }
            menu_index += 1;
        }
    }
}

impl AppState {
    pub(crate) fn accessibility_event(&mut self, event: Event) {
        if self.domain.drawer.surface_mode != SurfaceMode::Drawer {
            return;
        }
        let Some(window) = self.runtime.accessibility.as_mut() else {
            return;
        };
        let req = match event {
            Event::Activate | Event::Deactivate => {
                window.invalidate();
                self.domain.drawer.dirty = true;
                return;
            }
            Event::Request(req) => req,
        };
        if self.domain.locus.is_open {
            return;
        }
        let Some(frame) = window.frame() else { return };
        let Some(&target) = frame.target(&req) else {
            return;
        };
        match target {
            Target::Sidebar if req.action == Action::ShowContextMenu
                && self.domain.drawer.sidebar_open && !self.domain.drawer.info_modal_open
                && !self.domain.drawer.menu_open =>
            {
                self.dispatch(AppCommand::Click(ClickAction::OpenSidebarMenu));
            }
            Target::Control(action) if req.action == Action::Click => {
                if !self
                    .domain
                    .drawer
                    .hitboxes
                    .iter()
                    .any(|h| h.action == action)
                {
                    return;
                }
                if frame.node(req.target_node).label() != label(&self.domain, action).as_deref() {
                    return;
                }
                if let ClickAction::Files(file_action) = action
                    && frame.id(&file_control_key(&self.domain, file_action)) != Some(req.target_node)
                {
                    return;
                }
                if let ClickAction::MemoOpen(i) = action
                    && self.domain.memo.notes.get(i).is_none_or(|note|
                        frame.id(&format!("memo.row.{:?}", note.id())) != Some(req.target_node))
                {
                    return;
                }
                self.dispatch(AppCommand::Click(action));
            }
            Target::Editor(tab) if self.domain.drawer.active_tab == tab && editor(&self.domain) => {
                if self.domain.apps_active() && frame.id("apps.input") != Some(req.target_node) {
                    return;
                }
                if self.domain.files_active() && frame.id(&file_editor_key(&self.domain)) != Some(req.target_node) {
                    return;
                }
                if tab == TabId::Memo && frame.id(&memo_editor_key(&self.domain)) != Some(req.target_node) {
                    return;
                }
                match (req.action, req.data) {
                    (Action::Focus, _) => self.set_drawer_focus(true),
                    (Action::SetValue, Some(ActionData::Value(value))) => {
                        self.push_undo_snapshot();
                        self.reset_ime_input();
                        let Some(buf) = self.active_input_buf_mut() else {
                            return;
                        };
                        buf.text = value.into_string();
                        buf.cursor = buf.text.len();
                        buf.sel_anchor = None;
                        self.domain.drawer.disarm_submit();
                        if self.domain.apps_active() {
                            self.domain.apps.reset_selection();
                        } else if tab == TabId::Memo && self.domain.memo.view == MemoView::List {
                            self.domain.memo.sync_search();
                        }
                    }
                    (Action::SetTextSelection, Some(ActionData::SetTextSelection(sel))) => {
                        let children = frame.node(req.target_node).children();
                        if children != [sel.anchor.node] || sel.anchor.node != sel.focus.node {
                            return;
                        }
                        let Some(buf) = self.active_input_buf_mut() else {
                            return;
                        };
                        let offset = |i| {
                            buf.text
                                .char_indices()
                                .nth(i)
                                .map_or(buf.text.len(), |(i, _)| i)
                        };
                        buf.cursor = offset(sel.focus.character_index);
                        buf.sel_anchor =
                            (sel.anchor != sel.focus).then(|| offset(sel.anchor.character_index));
                    }
                    _ => return,
                }
                self.domain.drawer.reset_cursor_blink();
                self.domain.drawer.dirty = true;
            }
            _ => {}
        }
    }

    pub(crate) fn start_accessibility(&mut self) {
        let tx = self.runtime.accessibility_tx.clone();
        self.runtime.accessibility = Some(Window::new(move |event| {
            let _ = tx.send(event);
        }));
    }
}
