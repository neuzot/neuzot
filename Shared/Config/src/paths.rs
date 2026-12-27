//! XDG locations shared by Neuzot applications, including legacy JSON settings.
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

/// Keep single-owner personal documents in their feature directory. Read the
/// XDG copy only until the first save, including when the new file contains {}.
pub fn user_file(relative: &str) -> PathBuf {
    home_dir().join("Config").join(relative)
}

pub fn personal_source(relative: &str, legacy_name: &str) -> PathBuf {
    let user = user_file(relative);
    let legacy = config_path(legacy_name);
    if user.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        && legacy.symlink_metadata().is_ok()
    {
        legacy
    } else {
        user
    }
}

pub fn data_path(name: &str) -> PathBuf {
    data_home().join(APP_DIR).join(name)
}

pub fn state_path(name: &str) -> PathBuf {
    state_home().join(APP_DIR).join(name)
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
