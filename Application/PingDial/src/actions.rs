use crate::context::AppCategory;
use crate::settings::{DrawerCommand, LEGACY_BROWSER_IDS, Settings, Slot, legacy_browser_slot};
use neuzot_proto::browser::BrowserCommand;
use neuzot_ui::UiLanguage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    Drawer(&'static str),
    Extract(&'static str),
    None,
    Browser(BrowserCommand),
}

#[derive(Debug, Clone)]
pub struct SlotAction {
    pub title: &'static str,
    pub kind: ActionKind,
}

/// Only check local endpoints when settings are reloaded. Execution still has
/// to succeed against the original provider and window, with no fallback.
pub fn dial_settings(resolved: &neuzot_config::Resolved, issues: &mut Vec<String>) -> Settings {
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    use std::{env, path::Path};

    let socket = |path: &Path| path.metadata().is_ok_and(|m| m.file_type().is_socket());
    let compositor = socket(&neuzot_shell_common::comp_ipc::neuzot_comp_socket_path());
    let (primary, legacy) = neuzot_proto::drawer::socket_paths(
        &neuzot_shell_common::paths::runtime_dir(),
        env::var_os("NEUZOT_DRAWER_SOCK"),
        env::var_os("RICE_SHELL_SOCK"),
    );
    let drawer = socket(&primary) || legacy.as_deref().is_some_and(socket);
    let popup = env::current_exe()
        .and_then(|exe| exe.with_file_name("neuzot-mouse-popup").metadata())
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);

    Settings::from_resolved_with(resolved, issues, |id| match id.split_once('.') {
        Some(("browser", _)) => compositor,
        Some(("drawer", _)) => drawer,
        Some(("translate", _)) => compositor && popup,
        _ => false,
    })
}

#[cfg(test)]
pub(crate) fn slots_for_category(cat: AppCategory) -> [SlotAction; 8] {
    slots_in(cat, UiLanguage::current())
}

#[cfg(test)]
fn slots_in(cat: AppCategory, lang: UiLanguage) -> [SlotAction; 8] {
    slots_for_settings(cat, lang, &crate::settings::test_layout())
}

pub fn slots_for_settings(cat: AppCategory, lang: UiLanguage, dial: &Settings) -> [SlotAction; 8] {
    let slots = match cat {
        AppCategory::Drawer => dial.drawer,
        AppCategory::Browser => dial.browser,
        _ => [Slot::Disabled; 8],
    };
    slots.map(|slot| slot_action(slot, lang))
}

fn slot_action(slot: Slot, lang: UiLanguage) -> SlotAction {
    let (title, kind) = match slot {
        Slot::Drawer(command) => {
            use DrawerCommand::*;
            let (title, ipc) = match command {
                Ai => ("AI", "tab ai"),
                Translate => (lang.pick("번역", "Translate"), "tab translate"),
                NextTab => (lang.pick("다음 탭", "Next tab"), "drawer next-tab"),
                Apps => (lang.pick("앱", "Apps"), "tab apps"),
                Close => (lang.pick("닫기", "Close"), "drawer close"),
                Terminal => (lang.pick("터미널", "Terminal"), "tab term"),
                PreviousTab => (lang.pick("이전 탭", "Previous tab"), "drawer prev-tab"),
                System => (lang.pick("시스템", "System"), "tab system"),
            };
            (title, ActionKind::Drawer(ipc))
        }
        Slot::Browser(command) => {
            use BrowserCommand::*;
            let title = match command {
                Fullscreen => lang.pick("전체 화면", "Fullscreen"),
                OpenTab => lang.pick("주소 → 새 탭", "Open in tab"),
                Next => lang.pick("다음 탭", "Next tab"),
                OpenWindow => lang.pick("주소 → 새 창", "New window"),
                Close => lang.pick("탭 닫기", "Close tab"),
                Previous => lang.pick("이전 탭", "Previous tab"),
            };
            (title, ActionKind::Browser(command))
        }
        Slot::TranslateSelection => (
            lang.pick("선택 번역", "Translate text"),
            ActionKind::Extract("selection"),
        ),
        Slot::TranslateCursor => (
            lang.pick("커서 단어 번역", "Cursor word"),
            ActionKind::Extract("pointer"),
        ),
        Slot::Disabled => ("", ActionKind::None),
        Slot::Blocked => (lang.pick("사용 불가", "Unavailable"), ActionKind::None),
        Slot::Unavailable => (
            lang.pick("모니터 이동 불가", "Unavailable"),
            ActionKind::None,
        ),
    };
    SlotAction { title, kind }
}

// Only the legacy editor uses numeric choices.
pub fn browser_choices(lang: UiLanguage) -> Vec<SlotAction> {
    (0..LEGACY_BROWSER_IDS.len())
        .map(|i| slot_action(legacy_browser_slot(i), lang))
        .collect()
}

pub(crate) fn execute_action(kind: ActionKind, window_id: Option<u64>) {
    match kind {
        ActionKind::Drawer(cmd) => crate::drawer::execute(cmd),
        ActionKind::Browser(cmd) => {
            let Some(id) = window_id else { return };
            if crate::drawer::prepare_browser(id) {
                let request = format!("browser {id} {}", cmd.name());
                if neuzot_shell_common::comp_ipc::send_comp_ipc(&request).as_deref() != Some("ok") {
                    eprintln!("[neuzot-mouse] browser command cancelled: {}", cmd.name());
                }
            }
        }
        ActionKind::Extract(kind) => {
            let Some(id) = window_id else { return };
            let Some(line) =
                neuzot_shell_common::comp_ipc::send_comp_ipc(&format!("text-target {kind}"))
            else {
                return;
            };
            let Ok(target) = serde_json::from_str::<serde_json::Value>(&line) else {
                return;
            };
            if target["identity"]["window_id"]
                .as_str()
                .and_then(|s| s.parse::<u64>().ok())
                == Some(id)
            {
                crate::drawer::extract(kind == "selection");
            }
        }
        ActionKind::None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::AppCategory;

    #[test]
    fn switching_language_preserves_persisted_slots() {
        let ko = browser_choices(UiLanguage::Ko);
        let en = browser_choices(UiLanguage::En);
        assert_eq!(ko.len(), en.len());
        for (a, b) in ko.iter().zip(en) {
            assert_eq!(a.kind, b.kind);
            assert_ne!(a.title, b.title);
        }
        let drawer = slots_in(AppCategory::Drawer, UiLanguage::En);
        assert_eq!(drawer[4].title, "Close");
        assert_eq!(drawer[4].kind, ActionKind::Drawer("drawer close"));
    }

    #[test]
    fn drawer_only_uses_shell_commands() {
        let slots = slots_for_category(AppCategory::Drawer);
        assert!(
            slots
                .iter()
                .all(|s| matches!(s.kind, ActionKind::Drawer(_)))
        );
        assert_eq!(slots[4].kind, ActionKind::Drawer("drawer close"));
        assert_eq!(slots[2].kind, ActionKind::Drawer("drawer next-tab"));
    }

    #[test]
    fn browser_slots_mapping() {
        let slots = slots_for_category(AppCategory::Browser);
        assert_eq!(
            slots[0].kind,
            ActionKind::Browser(BrowserCommand::Fullscreen)
        );
        assert_eq!(slots[1].kind, ActionKind::Browser(BrowserCommand::OpenTab));
        assert_eq!(slots[2].kind, ActionKind::Browser(BrowserCommand::Next));
        assert_eq!(
            slots[3].kind,
            ActionKind::Browser(BrowserCommand::OpenWindow)
        );
        assert_eq!(
            slots[4].kind,
            ActionKind::Browser(BrowserCommand::Fullscreen)
        );
        assert_eq!(slots[5].kind, ActionKind::Browser(BrowserCommand::Close));
        assert_eq!(slots[6].kind, ActionKind::Browser(BrowserCommand::Previous));
        assert_eq!(slots[7].kind, ActionKind::None);
    }

    #[test]
    fn non_browser_slots_empty() {
        for cat in [
            AppCategory::Desktop,
            AppCategory::General,
            AppCategory::FileManager,
        ] {
            let slots = slots_for_category(cat);
            assert!(slots.iter().all(|s| s.kind == ActionKind::None));
            assert!(slots.iter().all(|s| s.title.is_empty()));
        }
    }
}
