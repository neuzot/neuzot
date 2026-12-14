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
    modified: Option<SystemTime>,
    language: UiLanguage,
}

impl LanguageCache {
    fn read(&mut self, path: &Path, now: Instant) -> UiLanguage {
        if self
            .checked
            .is_some_and(|last| now.duration_since(last) < Duration::from_millis(250))
        {
            return self.language;
        }
        self.checked = Some(now);
        match std::fs::metadata(path).and_then(|m| m.modified()) {
            Ok(stamp) if self.modified != Some(stamp) => {
                if let Some(pref) = std::fs::read(path)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<Preference>(&bytes).ok())
                {
                    self.language = pref.language;
                    self.modified = Some(stamp);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.modified = None;
                self.language = UiLanguage::default();
            }
            _ => {}
        }
        self.language
    }
}

impl UiLanguage {
    /// Common path for the drawer's writer and standalone shell surfaces.
    pub fn config_path() -> PathBuf {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .unwrap_or_else(|| {
                std::env::var_os("HOME")
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("/tmp"))
                    .join(".config")
            })
            .join("rice-shell/ui.json")
    }

    /// Sample once per frame or interaction. The drawer uses its in-memory setting.
    pub fn current() -> Self {
        thread_local! {
            static CACHE: RefCell<(PathBuf, LanguageCache)> =
                RefCell::new((UiLanguage::config_path(), LanguageCache::default()));
        }
        CACHE.with(|cell| {
            let (path, cache) = &mut *cell.borrow_mut();
            cache.read(path, Instant::now())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_saved_language_and_keeps_last_good_value_on_parse_failure() {
        let path = std::env::temp_dir().join(format!(
            "nz-language-{}-{:?}",
            std::process::id(),
            SystemTime::now()
        ));
        let mut cache = LanguageCache::default();
        let now = Instant::now();
        assert_eq!(cache.read(&path, now), UiLanguage::Ko);
        std::fs::write(&path, r#"{"language":"en","colors":{}}"#).unwrap();
        assert_eq!(
            cache.read(&path, now + Duration::from_secs(1)),
            UiLanguage::En
        );
        std::fs::write(&path, "{").unwrap();
        assert_eq!(
            cache.read(&path, now + Duration::from_secs(2)),
            UiLanguage::En
        );
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            cache.read(&path, now + Duration::from_secs(3)),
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
