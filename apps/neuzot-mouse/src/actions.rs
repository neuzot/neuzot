use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

use crate::context::AppCategory;
use crate::mango_ipc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    None,
    ToggleWindowSize,
    CopyPageToNewTab,
    NextTab,
    CopyPageToNewWindow,
    CloseTab,
    PrevTab,
    CopyPageToMonitor2,
}

#[derive(Debug, Clone)]
pub struct SlotAction {
    pub title: &'static str,
    pub kind: ActionKind,
}

pub fn slots_for_category(cat: AppCategory) -> [SlotAction; 8] {
    match cat {
        AppCategory::Browser => [
            SlotAction {
                title: "창 크기 조절",
                kind: ActionKind::ToggleWindowSize,
            },
            SlotAction {
                title: "새 탭으로 복사",
                kind: ActionKind::CopyPageToNewTab,
            },
            SlotAction {
                title: "다음 탭",
                kind: ActionKind::NextTab,
            },
            SlotAction {
                title: "새 창으로 복사",
                kind: ActionKind::CopyPageToNewWindow,
            },
            SlotAction {
                title: "창 크기 조절",
                kind: ActionKind::ToggleWindowSize,
            },
            SlotAction {
                title: "탭 닫기",
                kind: ActionKind::CloseTab,
            },
            SlotAction {
                title: "이전 탭",
                kind: ActionKind::PrevTab,
            },
            SlotAction {
                title: "2번 모니터로 복사",
                kind: ActionKind::CopyPageToMonitor2,
            },
        ],
        _ => [
            SlotAction {
                title: "",
                kind: ActionKind::None,
            },
            SlotAction {
                title: "",
                kind: ActionKind::None,
            },
            SlotAction {
                title: "",
                kind: ActionKind::None,
            },
            SlotAction {
                title: "",
                kind: ActionKind::None,
            },
            SlotAction {
                title: "",
                kind: ActionKind::None,
            },
            SlotAction {
                title: "",
                kind: ActionKind::None,
            },
            SlotAction {
                title: "",
                kind: ActionKind::None,
            },
            SlotAction {
                title: "",
                kind: ActionKind::None,
            },
        ],
    }
}

#[derive(Debug, Clone)]
pub enum UinputCmd {
    RightClick,
    KeyCombo(Vec<evdev::Key>),
}

pub fn execute_action(kind: ActionKind, uinput_tx: &Sender<UinputCmd>) {
    match kind {
        ActionKind::None => {}
        ActionKind::ToggleWindowSize => {
            mango_ipc::dispatch("togglemaximizescreen");
        }
        ActionKind::NextTab => {
            let _ = uinput_tx.send(UinputCmd::KeyCombo(vec![
                evdev::Key::KEY_LEFTCTRL,
                evdev::Key::KEY_PAGEDOWN,
            ]));
        }
        ActionKind::PrevTab => {
            let _ = uinput_tx.send(UinputCmd::KeyCombo(vec![
                evdev::Key::KEY_LEFTCTRL,
                evdev::Key::KEY_PAGEUP,
            ]));
        }
        ActionKind::CloseTab => {
            let _ = uinput_tx.send(UinputCmd::KeyCombo(vec![
                evdev::Key::KEY_LEFTCTRL,
                evdev::Key::KEY_W,
            ]));
        }
        ActionKind::CopyPageToNewTab => {
            spawn_copy_flow(uinput_tx.clone(), CopyTarget::NewTab);
        }
        ActionKind::CopyPageToNewWindow => {
            spawn_copy_flow(uinput_tx.clone(), CopyTarget::NewWindow);
        }
        ActionKind::CopyPageToMonitor2 => {
            spawn_copy_flow(uinput_tx.clone(), CopyTarget::Monitor2);
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum CopyTarget {
    NewTab,
    NewWindow,
    Monitor2,
}

fn spawn_copy_flow(uinput_tx: Sender<UinputCmd>, target: CopyTarget) {
    thread::spawn(move || {
        // Backup clipboard
        let backup = std::process::Command::new("wl-paste")
            .arg("--no-newline")
            .output()
            .ok()
            .and_then(|o| {
                if o.status.success() {
                    Some(o.stdout)
                } else {
                    None
                }
            });

        // Ctrl+L, Ctrl+C
        let _ = uinput_tx.send(UinputCmd::KeyCombo(vec![
            evdev::Key::KEY_LEFTCTRL,
            evdev::Key::KEY_L,
        ]));
        thread::sleep(Duration::from_millis(30));
        let _ = uinput_tx.send(UinputCmd::KeyCombo(vec![
            evdev::Key::KEY_LEFTCTRL,
            evdev::Key::KEY_C,
        ]));
        thread::sleep(Duration::from_millis(60));

        match target {
            CopyTarget::NewTab => {
                let _ = uinput_tx.send(UinputCmd::KeyCombo(vec![
                    evdev::Key::KEY_LEFTCTRL,
                    evdev::Key::KEY_T,
                ]));
            }
            CopyTarget::NewWindow => {
                let _ = uinput_tx.send(UinputCmd::KeyCombo(vec![
                    evdev::Key::KEY_LEFTCTRL,
                    evdev::Key::KEY_N,
                ]));
            }
            CopyTarget::Monitor2 => {
                let _ = uinput_tx.send(UinputCmd::KeyCombo(vec![
                    evdev::Key::KEY_LEFTCTRL,
                    evdev::Key::KEY_N,
                ]));
                thread::sleep(Duration::from_millis(80));
                mango_ipc::dispatch("tagmon,next");
            }
        }

        thread::sleep(Duration::from_millis(120));
        let _ = uinput_tx.send(UinputCmd::KeyCombo(vec![
            evdev::Key::KEY_LEFTCTRL,
            evdev::Key::KEY_L,
        ]));
        thread::sleep(Duration::from_millis(30));
        let _ = uinput_tx.send(UinputCmd::KeyCombo(vec![
            evdev::Key::KEY_LEFTCTRL,
            evdev::Key::KEY_V,
        ]));
        thread::sleep(Duration::from_millis(30));
        let _ = uinput_tx.send(UinputCmd::KeyCombo(vec![evdev::Key::KEY_ENTER]));

        // Restore clipboard
        thread::sleep(Duration::from_millis(100));
        if let Some(data) = backup {
            if let Ok(mut child) = std::process::Command::new("wl-copy")
                .stdin(std::process::Stdio::piped())
                .spawn()
            {
                if let Some(mut stdin) = child.stdin.take() {
                    use std::io::Write;
                    let _ = stdin.write_all(&data);
                }
                let _ = child.wait();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::AppCategory;

    #[test]
    fn browser_slots_mapping() {
        let slots = slots_for_category(AppCategory::Browser);
        assert_eq!(slots[0].kind, ActionKind::ToggleWindowSize);
        assert_eq!(slots[1].kind, ActionKind::CopyPageToNewTab);
        assert_eq!(slots[2].kind, ActionKind::NextTab);
        assert_eq!(slots[3].kind, ActionKind::CopyPageToNewWindow);
        assert_eq!(slots[4].kind, ActionKind::ToggleWindowSize);
        assert_eq!(slots[5].kind, ActionKind::CloseTab);
        assert_eq!(slots[6].kind, ActionKind::PrevTab);
        assert_eq!(slots[7].kind, ActionKind::CopyPageToMonitor2);
    }

    #[test]
    fn non_browser_slots_empty() {
        for cat in [AppCategory::Desktop, AppCategory::General, AppCategory::FileManager] {
            let slots = slots_for_category(cat);
            assert!(slots.iter().all(|s| s.kind == ActionKind::None));
            assert!(slots.iter().all(|s| s.title.is_empty()));
        }
    }
}
