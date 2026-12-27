/// The display language is independent of input methods and translation targets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UiLanguage {
    En,
    #[default]
    #[serde(other)]
    Ko,
}

impl UiLanguage {
    pub const fn pick<'a>(self, ko: &'a str, en: &'a str) -> &'a str {
        match self {
            Self::Ko => ko,
            Self::En => en,
        }
    }
}

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

#[derive(serde::Deserialize)]
struct Preference {
    #[serde(default)]
    language: UiLanguage,
}

#[derive(Default)]
struct LanguageCache {
    checked: Option<Instant>,
    source: Option<(PathBuf, SystemTime)>,
    language: UiLanguage,
}

impl LanguageCache {
    fn read(&mut self, now: Instant, resolve: impl FnOnce() -> PathBuf) -> UiLanguage {
        if self
            .checked
            .is_some_and(|last| now.duration_since(last) < Duration::from_millis(250))
        {
            return self.language;
        }
        self.checked = Some(now);
        let path = resolve();
        match std::fs::metadata(&path).and_then(|m| m.modified()) {
            Ok(stamp) => {
                let source = (path, stamp);
                if self.source.as_ref() != Some(&source)
                    && let Some(pref) = std::fs::read(&source.0)
                        .ok()
                        .and_then(|bytes| serde_json::from_slice::<Preference>(&bytes).ok())
                {
                    self.language = pref.language;
                    self.source = Some(source);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.source = None;
                self.language = UiLanguage::default();
            }
            _ => {}
        }
        self.language
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

fn preferred_path(user: PathBuf, legacy: PathBuf) -> PathBuf {
    let absent = |path: &Path| {
        path.symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    };
    if absent(&user) && !absent(&legacy) {
        legacy
    } else {
        user
    }
}

impl UiLanguage {
    /// Resolve again on each poll so the first edit switches all running clients.
    pub fn config_path() -> PathBuf {
        preferred_path(Self::user_config_path(), Self::legacy_config_path())
    }

    pub fn user_config_path() -> PathBuf {
        home().join("Config/Shell/Drawer/ui.json")
    }

    pub fn legacy_config_path() -> PathBuf {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .unwrap_or_else(|| home().join(".config"))
            .join("neuzot/ui.json")
    }

    /// Sample once per frame or interaction. The drawer uses its in-memory setting.
    pub fn current() -> Self {
        thread_local! {
            static CACHE: RefCell<LanguageCache> = RefCell::default();
        }
        CACHE.with(|cell| cell.borrow_mut().read(Instant::now(), Self::config_path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migration_switches_language_even_if_both_files_have_the_same_mtime() {
        let dir = std::env::temp_dir().join(format!("ui-migration-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let user = dir.join("user.json");
        let legacy = dir.join("legacy.json");
        let resolve = || preferred_path(user.clone(), legacy.clone());
        assert_eq!(resolve(), user);
        let mut cache = LanguageCache::default();
        let now = Instant::now();
        std::fs::write(&legacy, r#"{"language":"en"}"#).unwrap();
        assert_eq!(cache.read(now, resolve), UiLanguage::En);
        std::fs::write(&user, "{}").unwrap();
        let mtime = legacy.metadata().unwrap().modified().unwrap();
        std::fs::File::open(&user)
            .unwrap()
            .set_modified(mtime)
            .unwrap();
        assert_eq!(
            cache.read(now + Duration::from_secs(1), resolve),
            UiLanguage::Ko
        );
        std::fs::remove_file(&user).unwrap();
        assert_eq!(
            cache.read(now + Duration::from_secs(2), resolve),
            UiLanguage::En
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn follows_saved_language_and_keeps_last_good_value_on_parse_failure() {
        let path = std::env::temp_dir().join(format!(
            "nz-language-{}-{:?}",
            std::process::id(),
            SystemTime::now()
        ));
        let mut cache = LanguageCache::default();
        let now = Instant::now();
        let resolve = || path.clone();
        assert_eq!(cache.read(now, resolve), UiLanguage::Ko);
        std::fs::write(&path, r#"{"language":"en","colors":{}}"#).unwrap();
        assert_eq!(
            cache.read(now + Duration::from_secs(1), resolve),
            UiLanguage::En
        );
        std::fs::write(&path, "{").unwrap();
        assert_eq!(
            cache.read(now + Duration::from_secs(2), resolve),
            UiLanguage::En
        );
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            cache.read(now + Duration::from_secs(3), resolve),
            UiLanguage::Ko
        );
    }

    #[test]
    fn old_settings_and_unknown_languages_use_korean() {
        for json in ["{}", r#"{"language":"ko"}"#, r#"{"language":"other"}"#] {
            assert_eq!(
                serde_json::from_str::<Preference>(json)
                    .unwrap()
                    .language
                    .pick("닫기", "Close"),
                "닫기"
            );
        }
    }
}
