use neuzot_config::paths;
mod ranking;
pub use ranking::{ranked, now_unix_secs};
mod appimage;
mod monitor;
pub use monitor::{watch_apps, watch_appimages};
mod catalog;
mod frecency;
mod icon;
mod launch;
pub use launch::start;
mod model;

pub use catalog::load_desktop_apps;
pub use frecency::{export_history, load_app_frecency, restore_history, save_app_frecency};
pub use icon::resolve_icon_path;
pub use frecency::record_attempt;
pub use model::{AppEntry, AppId, FrecencyEntry};

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn load_desktop_apps_discovers_installed_flatpak_apps_and_icons() {
        let flatpak_dir = Path::new("/var/lib/flatpak/exports/share/applications");
        if !flatpak_dir.is_dir() {
            return;
        }
        let apps = load_desktop_apps();
        for (desktop_file, expected_name) in [
            ("com.valvesoftware.Steam.desktop", "Steam"),
            ("md.obsidian.Obsidian.desktop", "Obsidian"),
        ] {
            if flatpak_dir.join(desktop_file).is_file() {
                let entry = apps
                    .iter()
                    .find(|a| a.name == expected_name)
                    .unwrap_or_else(|| panic!("Flatpak app {expected_name} should be discovered"));
                assert!(
                    !entry.icon.is_empty(),
                    "{expected_name} should have an icon name"
                );
                assert!(
                    resolve_icon_path(&entry.icon, "breeze-dark").is_some(),
                    "Flatpak icon for {expected_name} ({}) should resolve",
                    entry.icon
                );
            }
        }
    }
}
