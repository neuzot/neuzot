use neuzot_config::Resolved;
use neuzot_proto::browser::BrowserCommand;

pub const RELATIVE_PATH: &str = "Application/PingDial/pingdial.json";
pub const DIR_KEYS: [&str; 8] = ["u", "ru", "r", "rd", "d", "ld", "l", "lu"];

// Only for interpreting the old editor's numeric choices, never a default layout.
pub const LEGACY_BROWSER_IDS: [&str; 10] = [
    "browser.fullscreen",
    "browser.open-tab",
    "browser.next-tab",
    "browser.open-window",
    "browser.fullscreen",
    "browser.close-tab",
    "browser.previous-tab",
    "browser.unavailable",
    "translate.selection",
    "translate.cursor",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawerCommand {
    Ai,
    Translate,
    NextTab,
    Apps,
    Close,
    Terminal,
    PreviousTab,
    System,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Slot {
    #[default]
    Blocked,
    Disabled,
    Unavailable,
    Browser(BrowserCommand),
    Drawer(DrawerCommand),
    TranslateSelection,
    TranslateCursor,
}

pub const DRAWER_COMMANDS: [(&str, DrawerCommand); 8] = [
    ("drawer.tab.ai", DrawerCommand::Ai),
    ("drawer.tab.translate", DrawerCommand::Translate),
    ("drawer.next-tab", DrawerCommand::NextTab),
    ("drawer.tab.apps", DrawerCommand::Apps),
    ("drawer.close", DrawerCommand::Close),
    ("drawer.tab.term", DrawerCommand::Terminal),
    ("drawer.prev-tab", DrawerCommand::PreviousTab),
    ("drawer.tab.system", DrawerCommand::System),
];

fn parse(menu: &str, id: &str) -> Option<Slot> {
    match (menu, id) {
        ("drawer", _) => DRAWER_COMMANDS
            .iter()
            .find(|(name, _)| *name == id)
            .map(|(_, cmd)| Slot::Drawer(*cmd)),
        ("browser", "translate.selection") => Some(Slot::TranslateSelection),
        ("browser", "translate.cursor") => Some(Slot::TranslateCursor),
        ("browser", "browser.unavailable") => Some(Slot::Unavailable),
        ("browser", _) => BrowserCommand::parse(id.strip_prefix("browser.")?).map(Slot::Browser),
        _ => None,
    }
}

/// Save one explicit choice, or remove the override to inherit it.
pub fn save_user(
    roots: &neuzot_config::Roots,
    previous: &Resolved,
    key: &str,
    value: Option<serde_json::Value>,
) -> std::io::Result<()> {
    roots.update_user(RELATIVE_PATH, previous, key, value, valid_command)
}

pub fn valid_command(key: &str, id: &str) -> bool {
    key.split_once('.')
        .is_some_and(|(menu, direction)| DIR_KEYS.contains(&direction) && parse(menu, id).is_some())
}

#[cfg(test)]
pub fn legacy_browser_slot(index: usize) -> Slot {
    LEGACY_BROWSER_IDS
        .get(index)
        .and_then(|id| parse("browser", id))
        .unwrap_or(Slot::Blocked)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    /// Zero means that the definition could not be loaded. Do not open a dial.
    pub dead_px: u16,
    pub browser: [Slot; 8],
    pub drawer: [Slot; 8],
}

impl Settings {
    pub fn from_resolved(resolved: &Resolved, issues: &mut Vec<String>) -> Self {
        Self::from_resolved_with(resolved, issues, |_| true)
    }

    /// Keep requested IDs in Resolved. Recheck the same ID when providers change,
    /// even if the settings files themselves have not changed.
    pub fn from_resolved_with(
        resolved: &Resolved,
        issues: &mut Vec<String>,
        supports: impl Fn(&str) -> bool,
    ) -> Self {
        let Some(dead_px) = resolved
            .get("dead_px")
            .and_then(|value| value.as_u64())
            .and_then(|px| u16::try_from(px).ok())
            .filter(|px| *px > 0)
        else {
            issues.push(format!(
                "{} [dead_px] 중앙 무효 영역을 읽을 수 없어 다이얼을 끕니다.",
                resolved.path_for("dead_px").display()
            ));
            return Self::default();
        };

        let mut menu = |name: &str| {
            DIR_KEYS.map(|direction| {
                let key = format!("{name}.{direction}");
                let value = resolved.get(&key);
                if value.is_some_and(|value| value.as_bool() == Some(false)) {
                    return Slot::Disabled;
                }
                let reason = match value.and_then(|value| value.as_str()) {
                    Some(id) => match parse(name, id) {
                        Some(Slot::Unavailable) => return Slot::Unavailable,
                        Some(slot) if supports(id) => return slot,
                        Some(_) => "명령 제공자를 사용할 수 없어",
                        None => "지원하지 않는 명령이므로",
                    },
                    None if resolved.schema().contains_key(&key) => return Slot::Blocked,
                    None => "방향 정의가 없어",
                };
                issues.push(format!(
                    "{} [{key}] {reason} 이 방향의 실행을 차단합니다.",
                    resolved.path_for(&key).display()
                ));
                Slot::Blocked
            })
        };
        Self {
            dead_px,
            browser: menu("browser"),
            drawer: menu("drawer"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_requested_command_can_restore_a_blocked_slot() {
        let resolved = neuzot_config::resolve(
            include_str!("../settings/pingdial.json"),
            None,
            Some(
                r#"{"browser.r":"translate.cursor","browser.u":false,"drawer.u":"browser.next-tab"}"#,
            ),
            None,
        );
        let mut issues = Vec::new();
        let offline =
            Settings::from_resolved_with(&resolved, &mut issues, |id| id != "translate.cursor");
        assert_eq!(offline.browser[2], Slot::Blocked);
        assert_eq!(offline.browser[0], Slot::Disabled);
        assert_eq!(offline.drawer[0], Slot::Blocked);
        assert_eq!(offline.drawer[2], Slot::Drawer(DrawerCommand::NextTab));

        let restored = Settings::from_resolved(&resolved, &mut Vec::new());
        assert_eq!(restored.browser[2], Slot::TranslateCursor);
        assert_eq!(restored.drawer[0], Slot::Blocked);
    }
}

#[cfg(test)]
pub(crate) fn test_layout() -> Settings {
    let schema = include_str!("../settings/pingdial.json");
    let config = neuzot_config::resolve(schema, None, None, None);
    Settings::from_resolved(&config, &mut Vec::new())
}
