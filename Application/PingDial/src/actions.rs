use crate::context::AppCategory;
use crate::settings::{DrawerCommand, Settings, Slot};
#[cfg(test)]
use crate::settings::{LEGACY_BROWSER_IDS, legacy_browser_slot};
use neuzot_proto::browser::BrowserCommand;
use neuzot_shell_common::install::{check_executable, install_owner};
use neuzot_ui::UiLanguage;
use std::{
    fs,
    os::{fd::BorrowedFd, unix::fs::MetadataExt},
    path::PathBuf,
    process::Command,
    sync::OnceLock,
};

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

// The popup stays with the running desktop and KeyHub, even when PingDial
// is packaged separately. Never search PATH or start a second installation.
static SESSION_BIN: OnceLock<(PathBuf, u32)> = OnceLock::new();

pub fn identify_session(display: BorrowedFd<'_>) -> Option<()> {
    let peer = rustix::net::sockopt::socket_peercred(display).ok()?;
    if peer.uid != rustix::process::geteuid() {
        return None;
    }
    let proc_exe = format!("/proc/{}/exe", peer.pid.as_raw_nonzero());
    let exe = fs::read_link(&proc_exe).ok()?;
    if exe.file_name()? != "neuzot-comp" {
        return None;
    }
    let bin = exe.parent()?;
    let local = std::env::home_dir().and_then(|home| home.join(".local/bin").canonicalize().ok());
    let owner = install_owner(bin, local.as_deref(), peer.uid.as_raw())?;
    let installed = check_executable(&exe, owner).ok()?;
    let running = fs::metadata(proc_exe).ok()?;
    if (running.dev(), running.ino()) != (installed.dev(), installed.ino()) {
        return None;
    }
    SESSION_BIN.set((bin.into(), owner)).ok()
}

fn popup_executable() -> Option<PathBuf> {
    let (bin, owner) = SESSION_BIN.get()?;
    let path = bin.join("neuzot-mouse-popup");
    check_executable(&path, *owner).ok()?;
    Some(path)
}

/// Only check local endpoints when settings are reloaded. Execution still has
/// to succeed against the original provider and window, with no fallback.
pub fn dial_settings(resolved: &neuzot_config::Resolved, issues: &mut Vec<String>) -> Settings {
    use std::os::unix::fs::FileTypeExt;
    use std::{env, path::Path};

    let socket = |path: &Path| path.metadata().is_ok_and(|m| m.file_type().is_socket());
    let compositor = socket(&neuzot_shell_common::comp_ipc::neuzot_comp_socket_path());
    let (primary, legacy) = neuzot_proto::drawer::socket_paths(
        &neuzot_shell_common::paths::runtime_dir(),
        env::var_os("NEUZOT_DRAWER_SOCK"),
        env::var_os("RICE_SHELL_SOCK"),
    );
    let drawer = socket(&primary) || legacy.as_deref().is_some_and(socket);
    let popup = popup_executable().is_some();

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

#[cfg(test)]
pub fn browser_choices(lang: UiLanguage) -> Vec<SlotAction> {
    (0..LEGACY_BROWSER_IDS.len())
        .map(|i| slot_action(legacy_browser_slot(i), lang))
        .collect()
}

fn popup_argument(kind: &str, id: u64, target: &serde_json::Value) -> Option<String> {
    if id == 0
        || target.get("error").is_some()
        || target["sensitive"] != false
        || target["identity"]["window_id"] != id.to_string()
    {
        return None;
    }
    let command = match kind {
        "selection"
            if target["target"]["selection"]["owner"] == target["identity"]["window_id"] =>
        {
            "selection"
        }
        "pointer" if target["target"]["pointer"].is_object() => "cursor",
        _ => return None,
    };
    // A legacy popup must reject the entire argument, never run an unpinned command.
    Some(format!("{command}@{id}"))
}

fn translate(kind: &str, window_id: Option<u64>) {
    let argument = window_id.and_then(|id| {
        let target =
            neuzot_shell_common::comp_ipc::query_comp_json(&format!("text-target {kind}"))?;
        popup_argument(kind, id, &target)
    });
    std::thread::spawn(move || {
        let lang = UiLanguage::current();
        let message = if let Some(argument) = argument {
            if popup_executable()
                .and_then(|path| Command::new(path).arg(argument).status().ok())
                .is_some_and(|status| status.success())
            {
                return;
            }
            lang.pick(
                "번역 팝업이 꺼져 있거나 호환되는 팝업을 실행할 수 없습니다.",
                "Translation popup disabled or incompatible.",
            )
        } else {
            lang.pick(
                "원래 창을 확인할 수 없어 번역을 취소했습니다.",
                "Translation cancelled because the original window could not be verified.",
            )
        };
        let _ = Command::new("notify-send")
            .args(["PingDial", message])
            .status();
    });
}

pub(crate) fn execute_action(kind: ActionKind, window_id: Option<u64>) {
    match kind {
        ActionKind::Drawer(cmd) => crate::drawer::execute(cmd),
        ActionKind::Browser(cmd) => {
            let Some(id) = window_id else { return };
            if crate::drawer::prepare_browser(id) {
                let request = format!("browser {id} {}", cmd.name());
                if neuzot_shell_common::comp_ipc::send_comp_ipc(&request).as_deref() != Some("ok") {
                    eprintln!("[neuzot-pingdial] browser command cancelled: {}", cmd.name());
                }
            }
        }
        ActionKind::Extract(kind) => translate(kind, window_id),
        ActionKind::None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::AppCategory;

    #[test]
    fn popup_requires_original_window_and_matching_text_target() {
        let mut target = serde_json::json!({
            "identity": {"window_id":"12"}, "sensitive":false,
            "target":{"selection":{"owner":"12","serial":1}}
        });
        assert_eq!(
            popup_argument("selection", 12, &target).as_deref(),
            Some("selection@12")
        );
        assert_eq!(popup_argument("selection", 13, &target), None);
        assert_eq!(popup_argument("pointer", 12, &target), None);
        target["target"] = serde_json::json!({"pointer":{"scale":1.0}});
        assert_eq!(
            popup_argument("pointer", 12, &target).as_deref(),
            Some("cursor@12")
        );
        target["sensitive"] = true.into();
        assert_eq!(popup_argument("pointer", 12, &target), None);
        target["sensitive"] = false.into();
        target["error"] = "forbidden".into();
        assert_eq!(popup_argument("pointer", 12, &target), None);
    }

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
