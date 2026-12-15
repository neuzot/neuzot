//! Fixed destinations only. Browser profiles and credential stores stay with the browser.
use std::{
    path::Path,
    process::{Command, Stdio},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Browser {
    FirefoxDev,
    Firefox,
    Brave,
    Chromium,
    Chrome,
}

impl Browser {
    pub fn name(self) -> &'static str {
        match self {
            Self::FirefoxDev => "Firefox Developer Edition",
            Self::Firefox => "Firefox",
            Self::Brave => "Brave",
            Self::Chromium => "Chromium",
            Self::Chrome => "Google Chrome",
        }
    }

    fn launchers(self) -> (&'static [&'static str], &'static str) {
        match self {
            Self::FirefoxDev => (
                &[
                    "/usr/lib/firefox-devedition/firefox-bin",
                    "/opt/firefox/firefox-bin",
                ],
                "",
            ),
            Self::Firefox => (&["/usr/bin/firefox"], "org.mozilla.firefox"),
            Self::Brave => (
                &["/usr/bin/brave-browser", "/usr/bin/brave"],
                "com.brave.Browser",
            ),
            Self::Chromium => (
                &["/usr/bin/chromium", "/usr/bin/chromium-browser"],
                "org.chromium.Chromium",
            ),
            Self::Chrome => (
                &["/usr/bin/google-chrome-stable", "/usr/bin/google-chrome"],
                "com.google.Chrome",
            ),
        }
    }

    fn launcher(self) -> Option<Command> {
        let (bins, id) = self.launchers();
        if let Some(bin) = bins.iter().find(|bin| Path::new(bin).is_file()) {
            return Some(Command::new(bin));
        }
        if id.is_empty() || !Path::new("/usr/bin/flatpak").is_file() {
            return None;
        }
        let local = std::env::var_os("HOME").map(|p| Path::new(&p).join(".local/share/flatpak"));
        let found = local
            .into_iter()
            .chain([std::path::PathBuf::from("/var/lib/flatpak")])
            .any(|dir| {
                dir.join("app")
                    .join(id)
                    .join("current/active/metadata")
                    .is_file()
            });
        found.then(|| {
            let mut cmd = Command::new("/usr/bin/flatpak");
            cmd.args(["run", id]);
            cmd
        })
    }

    pub fn installed() -> Vec<Self> {
        [
            Self::FirefoxDev,
            Self::Firefox,
            Self::Brave,
            Self::Chromium,
            Self::Chrome,
        ]
        .into_iter()
        .filter(|b| b.launcher().is_some())
        .collect()
    }

    fn page(self, sites: bool) -> &'static str {
        match (self, sites) {
            (Self::FirefoxDev | Self::Firefox, false) => "about:logins",
            (Self::FirefoxDev | Self::Firefox, true) => "about:preferences#privacy",
            (Self::Brave, false) => "brave://password-manager/passwords",
            (Self::Brave, true) => "brave://settings/content/all",
            (_, false) => "chrome://password-manager/passwords",
            (_, true) => "chrome://settings/content/all",
        }
    }

    pub(super) fn open(self, sites: bool) -> Result<super::Outcome, String> {
        let error = "브라우저를 열 수 없습니다";
        let mut command = self.launcher().ok_or(error)?;
        if matches!(self, Self::FirefoxDev | Self::Firefox) {
            command.arg("-new-tab");
        }
        let mut child = command
            .arg(self.page(sites))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| error)?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(super::Outcome::Done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn management_pages_stay_in_the_selected_browser() {
        for (browser, prefix) in [
            (Browser::FirefoxDev, "about:"),
            (Browser::Firefox, "about:"),
            (Browser::Brave, "brave://"),
            (Browser::Chromium, "chrome://"),
            (Browser::Chrome, "chrome://"),
        ] {
            assert_ne!(browser.page(true), browser.page(false));
            for sites in [false, true] {
                assert!(browser.page(sites).starts_with(prefix));
            }
        }
    }
}
