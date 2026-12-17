use neuzot_ui::UiLanguage;
use crate::context::AppCategory;
use neuzot_proto::browser::BrowserCommand;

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

pub fn slots_for_category(cat: AppCategory) -> [SlotAction; 8] {
    slots_in(cat, UiLanguage::current())
}

pub(crate) fn slots_in(cat: AppCategory, lang: UiLanguage) -> [SlotAction; 8] {
    match cat {
        AppCategory::Drawer => [
            ("AI", "tab ai"),
            (lang.pick("번역", "Translate"), "tab translate"),
            (lang.pick("다음 탭", "Next tab"), "drawer next-tab"),
            (lang.pick("앱", "Apps"), "tab apps"),
            (lang.pick("닫기", "Close"), "drawer close"),
            (lang.pick("터미널", "Terminal"), "tab term"),
            (lang.pick("이전 탭", "Previous tab"), "drawer prev-tab"),
            (lang.pick("시스템", "System"), "tab system"),
        ]
        .map(|(title, command)| SlotAction {
            title,
            kind: ActionKind::Drawer(command),
        }),
        AppCategory::Browser => {
            let choices = browser_choices(lang);
            crate::settings::current()
                .browser
                .map(|i| choices[i].clone())
        }
        _ => std::array::from_fn(|_| SlotAction {
            title: "",
            kind: ActionKind::None,
        }),
    }
}

// Stable indices are persisted in mouse.json. Never remap an existing gesture
// to a different action when a backend capability is missing.
pub fn browser_choices(lang: UiLanguage) -> Vec<SlotAction> {
    use BrowserCommand::*;
    let original = [
        (lang.pick("전체 화면", "Fullscreen"), Some(Fullscreen)),
        (lang.pick("주소 → 새 탭", "Open in tab"), Some(OpenTab)),
        (lang.pick("다음 탭", "Next tab"), Some(Next)),
        (lang.pick("주소 → 새 창", "New window"), Some(OpenWindow)),
        (lang.pick("전체 화면", "Fullscreen"), Some(Fullscreen)),
        (lang.pick("탭 닫기", "Close tab"), Some(Close)),
        (lang.pick("이전 탭", "Previous tab"), Some(Previous)),
        (lang.pick("모니터 이동 불가", "Unavailable"), None),
    ]
    .map(|(title, cmd)| SlotAction {
        title,
        kind: cmd.map_or(ActionKind::None, ActionKind::Browser),
    });
    let mut choices = Vec::from(original);
    choices.push(SlotAction { title: lang.pick("선택 번역", "Translate text"), kind: ActionKind::Extract("selection") });
    choices.push(SlotAction { title: lang.pick("커서 단어 번역", "Cursor word"), kind: ActionKind::Extract("pointer") });
    choices
}

pub fn execute_action(kind: ActionKind, window_id: Option<u64>) {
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
            let Some(line) = neuzot_shell_common::comp_ipc::send_comp_ipc(&format!("text-target {kind}")) else {return};
            let Ok(target) = serde_json::from_str::<serde_json::Value>(&line) else {return};
            if target["identity"]["window_id"].as_str().and_then(|s| s.parse::<u64>().ok()) == Some(id) {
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
