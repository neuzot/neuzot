use std::path::PathBuf;

pub use neuzot_config::paths::*;

pub fn drawer_state() -> PathBuf {
    state_path("drawer.state")
}

/// The shell's AGY profile is separate from the user's interactive CLI.
pub fn agy_home() -> PathBuf {
    data_path("agy-home")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_and_standalone_clients_share_neuzot_directories() {
        let config = config_home().join("neuzot");
        assert_eq!(crate::config::config_path(), config.join("config.json"));
        assert_eq!(
            crate::config::ui_config_path(),
            personal_source("Shell/Drawer/ui.json", "ui.json")
        );
        assert_eq!(
            crate::config::UiLanguage::user_config_path(),
            user_file("Shell/Drawer/ui.json")
        );
        assert_eq!(crate::keyhub::config_path(), config.join("keyhub.json"));
        assert_eq!(agy_home(), data_home().join("neuzot/agy-home"));
        assert_eq!(drawer_state(), state_home().join("neuzot/drawer.state"));
    }
}
