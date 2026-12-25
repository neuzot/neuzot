//! Read-only locations for agent catalogs and usage. Never redirect a CLI,
//! its login environment or KeyHub's isolated homes through the local map.
use std::{
    ffi::OsString,
    fs::File,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Component, Path, PathBuf},
    sync::LazyLock,
};

// Limit reads even if a local manifest changes while the drawer is open.
pub(super) fn metadata(path: &Path) -> Option<String> {
    const LIMIT: u64 = 2 * 1024 * 1024;
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .ok()?;
    let stat = file.metadata().ok()?;
    if !stat.is_file() || stat.len() > LIMIT {
        return None;
    }
    let mut text = String::new();
    file.take(LIMIT + 1).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= LIMIT).then_some(text)
}

pub struct AgentPaths {
    pub codex: PathBuf,
    pub gemini: PathBuf,
    pub agy: PathBuf,
    pub t3: PathBuf,
    pub kun: PathBuf,
    pub copilot: PathBuf,
    pub pickle_log: PathBuf,
}

impl AgentPaths {
    /// Keep all readers on the same profile for the life of the file watchers.
    pub fn current() -> &'static Self {
        static PATHS: LazyLock<AgentPaths> = LazyLock::new(|| {
            AgentPaths::from_home(&crate::paths::home_dir())
                .with_overrides(|key| std::env::var_os(key))
        });
        &PATHS
    }

    /// Resolve a home without inheriting the caller's profile overrides.
    pub fn from_home(home: &Path) -> Self {
        let base = home.join(".AI");
        let map = metadata(&base.join("environment.toml"))
            .and_then(|text| toml_edit::Document::parse(text).ok())
            .filter(|doc| doc.get("version").and_then(|v| v.as_integer()) == Some(1));
        let mapped = |section: &str, key: &str| {
            let rel = Path::new(map.as_ref()?.get(section)?.get(key)?.as_str()?);
            if rel.as_os_str().is_empty()
                || !rel
                    .components()
                    .all(|part| matches!(part, Component::Normal(_)))
            {
                return None;
            }
            let dir = base.join(rel);
            // A map target is a physical directory under .AI, not another alias.
            (dir.is_dir() && dir.canonicalize().ok()? == dir).then_some(dir)
        };
        // Once a compatibility link is retired its target can move to [roots].
        let root = |id: &str, alias: &str| {
            mapped("links", &format!("~/{alias}")).or_else(|| mapped("roots", id))
        };
        let gemini = root("gemini", ".gemini").unwrap_or_else(|| home.join(".gemini"));
        Self {
            codex: root("codex", ".codex").unwrap_or_else(|| home.join(".codex")),
            agy: root("antigravity", ".gemini/antigravity-cli")
                .unwrap_or_else(|| gemini.join("antigravity-cli")),
            gemini,
            t3: mapped("roots", "t3").unwrap_or_else(|| base.join("agents/t3")),
            kun: root("kun", ".kun").unwrap_or_else(|| home.join(".kun")),
            copilot: root("copilot", ".copilot").unwrap_or_else(|| home.join(".copilot")),
            pickle_log: home.join(".local/share/big-pickle/runs.jsonl"),
        }
    }

    fn with_overrides(mut self, get: impl Fn(&str) -> Option<OsString>) -> Self {
        // Even an empty profile must not fall through to another account.
        for (key, target) in [
            ("CODEX_HOME", &mut self.codex),
            ("COPILOT_HOME", &mut self.copilot),
            ("T3CODE_HOME", &mut self.t3),
            ("BIG_PICKLE_LOG", &mut self.pickle_log),
        ] {
            if let Some(value) = get(key).filter(|v| !v.is_empty()) {
                *target = value.into();
            }
        }
        self
    }

    pub fn codex_sessions(&self) -> PathBuf {
        self.codex.join("sessions")
    }

    pub fn agy_conversations(&self) -> PathBuf {
        self.agy.join("conversations")
    }

    pub fn event_dirs(&self) -> [(&'static str, PathBuf); 2] {
        [
            ("Kun", self.kun.join("data/threads")),
            ("Copilot", self.copilot.join("session-state")),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_overrides_select_just_one_profile_even_before_first_use() {
        let home = Path::new("/synthetic-home");
        let agents = AgentPaths::from_home(home).with_overrides(|key| match key {
            "CODEX_HOME" => Some("/private/api".into()),
            "COPILOT_HOME" => Some("/private/vanilla".into()),
            "T3CODE_HOME" => Some("/private/t3".into()),
            "BIG_PICKLE_LOG" => Some("/private/log".into()),
            _ => None,
        });
        assert_eq!(agents.codex_sessions(), Path::new("/private/api/sessions"));
        assert_eq!(
            agents.event_dirs()[1].1,
            Path::new("/private/vanilla/session-state")
        );
        assert_eq!(agents.t3, Path::new("/private/t3"));
        assert_eq!(agents.pickle_log, Path::new("/private/log"));

        let defaults = AgentPaths::from_home(home).with_overrides(|_| Some(OsString::new()));
        assert_eq!(defaults.codex, home.join(".codex"));
        assert_eq!(defaults.t3, home.join(".AI/agents/t3"));
        assert_eq!(
            defaults.agy_conversations(),
            home.join(".gemini/antigravity-cli/conversations")
        );
        assert_eq!(defaults.event_dirs()[0].1, home.join(".kun/data/threads"));
        assert_eq!(
            defaults.event_dirs()[1].1,
            home.join(".copilot/session-state")
        );
    }
}
