//! A notification supplies an identity, never a command or a window title.
use crate::apps::AppEntry;
use crate::mango_ipc::MangoState;
use crate::services::control_backend::NotificationItem;
use crate::state::apps_state::window_app;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Window(u64),
    Launcher(usize),
}

fn unique(mut matches: impl Iterator<Item = usize>) -> Option<usize> {
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

impl NotificationItem {
    pub fn sender(&self) -> &str {
        let name = self.app_name.trim();
        if name.is_empty() {
            self.desktop_entry.trim()
        } else {
            name
        }
    }

    pub fn target(&self, apps: &[AppEntry], map: &MangoState) -> Option<Target> {
        let entry = self.desktop_entry.trim();
        let identity = if entry.is_empty() {
            self.app_name.trim()
        } else {
            entry
        };
        if identity.is_empty() || identity == ".desktop" {
            return None;
        }
        // A desktop ID may itself end in ".desktop". Prefer it verbatim.
        let short = identity.strip_suffix(".desktop");
        let by_id = |value: &str| {
            unique(
                apps.iter()
                    .enumerate()
                    .filter_map(|(i, app)| app.id.eq_ignore_ascii_case(value).then_some(i)),
            )
        };
        let launcher = by_id(identity)
            .or_else(|| short.and_then(by_id))
            .or_else(|| {
                // Legacy records can lack a desktop ID. Reject shared aliases.
                if !entry.is_empty() {
                    return None;
                }
                unique(
                    apps.iter()
                        .enumerate()
                        .filter_map(|(i, app)| self.matches_app(&app.id, Some(app)).then_some(i)),
                )
            });
        let window = map
            .windows
            .iter()
            .filter(|win| {
                if let Some(index) = launcher {
                    window_app(apps, &win.app_id).is_some_and(|app| app.id == apps[index].id)
                } else {
                    self.matches_app(&win.app_id, None)
                }
            })
            .min_by_key(|win| {
                (
                    !win.is_focused,
                    win.workspace != map.active_tag,
                    !win.is_visible,
                )
            });
        if let Some(win) = window {
            return Some(Target::Window(win.id));
        }
        // Never route an alert through the launcher's shell fallback.
        launcher
            .filter(|&i| apps[i].exec_argv.first().is_some_and(|arg| !arg.is_empty()))
            .map(Target::Launcher)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mango_ipc::OpenWindow;

    fn mail() -> AppEntry {
        AppEntry {
            id: "org.example.Mail".into(),
            name: "Mail".into(),
            local_name: "메일".into(),
            startup_wm_class: "MailClient".into(),
            exec_argv: vec!["mail".into()],
            ..Default::default()
        }
    }

    fn note() -> NotificationItem {
        serde_json::from_str(r#"{"app_name":"Mail","desktop_entry":"org.example.Mail.desktop"}"#)
            .unwrap()
    }

    #[test]
    fn notification_prefers_a_running_window_even_on_another_workspace() {
        let mut map = MangoState::default();
        let apps = [mail()];
        assert_eq!(note().target(&apps, &map), Some(Target::Launcher(0)));
        map.windows.push(OpenWindow {
            id: 10,
            app_id: "MailClient".into(),
            workspace: 4,
            ..Default::default()
        });
        assert_eq!(note().target(&apps, &map), Some(Target::Window(10)));
        map.windows.push(OpenWindow {
            id: 20,
            app_id: "org.example.Mail".into(),
            workspace: 1,
            ..Default::default()
        });
        assert_eq!(note().target(&apps, &map), Some(Target::Window(20)));
        map.windows[0].is_focused = true;
        assert_eq!(note().target(&apps, &map), Some(Target::Window(10)));
        assert_eq!(note().target(&[], &map), Some(Target::Window(20)));
    }

    #[test]
    fn exact_ids_take_precedence_over_filename_suffixes() {
        let apps = [
            AppEntry {
                id: "org.example".into(),
                ..mail()
            },
            AppEntry {
                id: "org.example.desktop".into(),
                ..mail()
            },
        ];
        let mut n = note();
        n.desktop_entry = "org.example.desktop".into();
        let mut map = MangoState::default();
        map.windows.push(OpenWindow {
            id: 1,
            app_id: "org.example".into(),
            is_focused: true,
            ..Default::default()
        });
        assert_eq!(n.target(&apps, &map), Some(Target::Launcher(1)));
        map.windows.push(OpenWindow {
            id: 2,
            app_id: "org.example.desktop".into(),
            ..Default::default()
        });
        assert_eq!(n.target(&apps, &map), Some(Target::Window(2)));
        map.windows.remove(0);
        n.desktop_entry = "org.example".into();
        assert_eq!(n.target(&apps, &map), Some(Target::Launcher(0)));
        // Without a local launcher both spellings can identify a running app.
        assert_eq!(n.target(&[], &map), Some(Target::Window(2)));
    }

    #[test]
    fn unknown_desktop_id_never_falls_back_to_a_conflicting_name_or_command() {
        let mut n = note();
        let mut apps = vec![mail()];
        let map = MangoState::default();
        n.desktop_entry = "unrelated.desktop".into();
        assert_eq!(n.target(&apps, &map), None);
        n.desktop_entry.clear();
        n.app_name = "메일".into();
        assert_eq!(n.target(&apps, &map), Some(Target::Launcher(0)));
        apps.push(AppEntry {
            id: "org.other.Mail".into(),
            ..mail()
        });
        assert_eq!(n.target(&apps, &map), None);
        n.app_name = "bash -c false".into();
        assert_eq!(n.target(&apps, &map), None);
        apps[0].exec_argv.clear();
        apps[0].exec = "unparsed shell command".into();
        assert_eq!(note().target(&apps, &map), None);
        apps[0] = AppEntry {
            id: "org.telegram.desktop".into(),
            ..mail()
        };
        n.desktop_entry = "org.telegram.desktop".into();
        assert_eq!(n.target(&apps, &map), Some(Target::Launcher(0)));
    }
}
