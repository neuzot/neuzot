//! Closed command vocabulary shared by compositor bindings and the mouse dial.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserCommand {
    Fullscreen,
    OpenTab,
    OpenWindow,
    Next,
    Previous,
    Close,
}

impl BrowserCommand {
    pub const ALL: [Self; 6] = [
        Self::Fullscreen,
        Self::OpenTab,
        Self::OpenWindow,
        Self::Next,
        Self::Previous,
        Self::Close,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Fullscreen => "fullscreen",
            Self::OpenTab => "open-tab",
            Self::OpenWindow => "open-window",
            Self::Next => "next-tab",
            Self::Previous => "previous-tab",
            Self::Close => "close-tab",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|cmd| cmd.name() == name)
    }
}

pub fn is_browser(app_id: &str) -> bool {
    let lower = app_id.trim().to_ascii_lowercase();
    let name = lower.rsplit('.').next().unwrap_or_default();
    matches!(
        name,
        "chrome"
            | "google-chrome"
            | "google-chrome-stable"
            | "google-chrome-beta"
            | "chromium"
            | "chromium-browser"
            | "msedge"
            | "microsoft-edge"
            | "whale"
            | "naver-whale"
            | "firefox"
            | "firefox-esr"
            | "firefox-devedition"
            | "firefox-developer-edition"
            | "firefoxdeveloperedition"
            | "firefox developer edition"
            | "firefox-nightly"
            | "brave"
            | "brave-browser"
            | "opera"
            | "vivaldi"
            | "vivaldi-stable"
            | "zen"
            | "zen-browser"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_names_and_commands_are_explicit() {
        for cmd in BrowserCommand::ALL {
            assert_eq!(BrowserCommand::parse(cmd.name()), Some(cmd));
        }
        assert!(BrowserCommand::parse("paste").is_none());
        assert!(is_browser("org.mozilla.Firefox"));
        assert!(is_browser("firefox-devedition"));
        assert!(!is_browser("zenity"));
        assert!(!is_browser("firefox-editor"));
    }
}
