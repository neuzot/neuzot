use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Returns `$HOME` or falls back to `/tmp`.
pub fn home_dir() -> PathBuf {
    if let Ok(home) = env::var("HOME")
        && !home.trim().is_empty()
    {
        return PathBuf::from(home);
    }
    PathBuf::from("/tmp")
}

/// Uses an XDG override only when it is absolute and non-empty, per spec.
fn xdg_override(value: Option<std::ffi::OsString>, fallback: PathBuf) -> PathBuf {
    value
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or(fallback)
}

/// Returns `$XDG_CONFIG_HOME` or `$HOME/.config`.
pub fn config_home() -> PathBuf {
    xdg_override(env::var_os("XDG_CONFIG_HOME"), home_dir().join(".config"))
}

/// Returns `$XDG_DATA_HOME` or `$HOME/.local/share`.
pub fn data_home() -> PathBuf {
    xdg_override(
        env::var_os("XDG_DATA_HOME"),
        home_dir().join(".local/share"),
    )
}

/// Returns `$XDG_STATE_HOME` or `$HOME/.local/state`.
pub fn state_home() -> PathBuf {
    xdg_override(
        env::var_os("XDG_STATE_HOME"),
        home_dir().join(".local/state"),
    )
}

/// Returns `$XDG_RUNTIME_DIR`, then `/run/user/<uid>`, then `/tmp`.
pub fn runtime_dir() -> PathBuf {
    if let Some(dir) = env::var_os("XDG_RUNTIME_DIR")
        && !dir.is_empty()
    {
        let dir = PathBuf::from(dir);
        if dir.is_absolute() && dir.is_dir() {
            return dir;
        }
    }
    use std::os::unix::fs::MetadataExt;
    if let Ok(meta) = fs::metadata("/proc/self") {
        let dir = PathBuf::from(format!("/run/user/{}", meta.uid()));
        if dir.is_dir() {
            return dir;
        }
    }
    PathBuf::from("/tmp")
}

const APP_DIR: &str = "neuzot";

/// Paths inside Neuzot's XDG directories. The *_home functions above return
/// the base directories shared with other applications.
pub fn config_path(name: &str) -> PathBuf {
    config_home().join(APP_DIR).join(name)
}

pub fn data_path(name: &str) -> PathBuf {
    data_home().join(APP_DIR).join(name)
}

pub fn state_path(name: &str) -> PathBuf {
    state_home().join(APP_DIR).join(name)
}

pub fn drawer_state() -> PathBuf {
    state_path("drawer.state")
}

/// The shell's AGY profile is separate from the user's interactive CLI.
pub fn agy_home() -> PathBuf {
    data_path("agy-home")
}

/// Returns `$HOME/.local/src/KBD`.
pub fn kbd_config_dir() -> PathBuf {
    home_dir().join(".local/src/KBD")
}

/// Atomically serializes `value` as pretty JSON via a `.json.tmp` sibling file.
pub fn atomic_write_json<T: serde::Serialize + ?Sized>(path: &Path, value: &T) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(value) {
        let tmp = path.with_extension("json.tmp");
        if fs::write(&tmp, json).is_ok() {
            let _ = fs::rename(&tmp, path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn shell_and_standalone_clients_share_neuzot_directories() {
        let config = config_home().join("neuzot");
        assert_eq!(crate::config::config_path(), config.join("config.json"));
        assert_eq!(crate::config::ui_config_path(), config.join("ui.json"));
        assert_eq!(crate::keyhub::config_path(), config.join("keyhub.json"));
        assert_eq!(
            crate::popup_config::PopupTranslateConfig::path(),
            config.join("translate_popup.json")
        );
        assert_eq!(agy_home(), data_home().join("neuzot/agy-home"));
        assert_eq!(drawer_state(), state_home().join("neuzot/drawer.state"));
    }

    #[test]
    fn xdg_override_only_accepts_absolute_paths() {
        let fallback = PathBuf::from("/home/han/.config");
        assert_eq!(
            xdg_override(Some(OsString::from("/srv/xdg-config")), fallback.clone()),
            PathBuf::from("/srv/xdg-config")
        );
        assert_eq!(
            xdg_override(Some(OsString::from("relative")), fallback.clone()),
            fallback
        );
        assert_eq!(xdg_override(None, fallback.clone()), fallback);
    }
}
