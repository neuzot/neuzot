//! Local installation metadata only. Never load skill instructions, run a CLI, or
//! treat a marketplace checkout as proof that its plugins have been installed.
use super::paths::metadata;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AiCatalog {
    pub plugins: Vec<String>,
    pub skills: Vec<String>,
}

#[derive(Default)]
struct Inventory {
    plugins: BTreeSet<String>,
    skills: BTreeSet<String>,
}

fn entries(root: &Path) -> impl Iterator<Item = (String, PathBuf)> {
    fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            (!name.starts_with('.') && !name.chars().any(char::is_control))
                .then(|| (name, entry.path()))
        })
}

fn json(path: &Path) -> Option<serde_json::Value> {
    serde_json::from_str(&metadata(path)?).ok()
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

impl Inventory {
    fn skills(&mut self, root: &Path, namespace: Option<&str>) {
        for (name, path) in entries(root) {
            if valid_name(&name) && path.join("SKILL.md").is_file() {
                let id = match namespace {
                    Some(plugin) => format!("{plugin}:{name}"),
                    None => name,
                };
                self.skills.insert(id);
            }
        }
    }

    fn plugin(&mut self, name: &str, root: &Path, enabled: bool, namespaced: bool) {
        if !valid_name(name) {
            return;
        }
        self.plugins.insert(name.into());
        if enabled {
            self.skills(&root.join("skills"), namespaced.then_some(name));
        }
    }

    fn manifests(&mut self, root: &Path, manifest: &str, namespaced: bool) {
        for (_, path) in entries(root) {
            if let Some(data) = json(&path.join(manifest))
                && let Some(name) = data["name"].as_str()
            {
                self.plugin(name, &path, true, namespaced);
            }
        }
    }

    fn codex(&mut self, home: &Path) {
        self.skills(&home.join("skills/.system"), None);
        self.skills(&home.join("skills"), None);
        let config = metadata(&home.join("config.toml"))
            .and_then(|text| toml_edit::Document::parse(text).ok());
        let plugins = config.as_ref().and_then(|doc| doc.get("plugins"));
        for (market, dir) in entries(&home.join("plugins/cache")) {
            for (name, path) in entries(&dir) {
                let id = format!("{name}@{market}");
                let registered = plugins.and_then(|table| table.get(&id));
                if registered.is_none() && !path.join(".codex-remote-plugin-install.json").is_file()
                {
                    continue;
                }
                let enabled = registered
                    .and_then(|p| p.get("enabled"))
                    .and_then(toml_edit::Item::as_bool)
                    .unwrap_or(true);
                // Updates can leave more than one version in the install directory.
                let latest = entries(&path)
                    .filter(|(_, version)| {
                        ["plugin.json", ".codex-plugin/plugin.json"]
                            .iter()
                            .any(|rel| {
                                json(&version.join(rel)).is_some_and(|data| data["name"] == name)
                            })
                    })
                    .max_by_key(|(v, dir)| {
                        (dir.metadata().and_then(|m| m.modified()).ok(), v.clone())
                    });
                if let Some((_, version)) = latest {
                    self.plugin(&name, &version, enabled, true);
                }
            }
        }
    }

    fn claude(&mut self, home: &Path, cwd: Option<&Path>) {
        self.skills(&home.join("skills"), None);
        let Some(data) = json(&home.join("plugins/installed_plugins.json")) else {
            return;
        };
        let Some(plugins) = data["plugins"].as_object() else {
            return;
        };
        for (id, installs) in plugins {
            let name = id.split('@').next().unwrap_or_default();
            // Claude's v1 registry used a single object, v2 stores per-scope arrays.
            let records = installs
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(std::slice::from_ref(installs));
            for record in records {
                if let Some(project) = record["projectPath"].as_str()
                    && !cwd.is_some_and(|wd| wd.starts_with(project))
                {
                    continue;
                }
                if let Some(path) = record["installPath"].as_str() {
                    let path = Path::new(path);
                    if path.is_absolute() && path.is_dir() {
                        self.plugin(name, path, true, true);
                    }
                }
            }
        }
    }
}

pub fn installed_catalog(backend: &str) -> AiCatalog {
    let home = crate::paths::home_dir();
    let cwd = std::env::current_dir().ok();
    let config = match backend {
        "codex" => super::AgentPaths::current().codex.clone(),
        "agy" => crate::paths::data_home().join("rice-shell/agy-home/.gemini"),
        "claude" => std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".claude")),
        "gemini" => super::AgentPaths::current().gemini.clone(),
        _ => return AiCatalog::default(),
    };
    collect(backend, &config, &home, cwd.as_deref())
}

fn collect(backend: &str, config: &Path, home: &Path, cwd: Option<&Path>) -> AiCatalog {
    let mut found = Inventory::default();
    let local = match backend {
        "codex" => {
            found.codex(config);
            found.skills(&home.join(".agents/skills"), None);
            ".agents/skills"
        }
        "claude" => {
            found.claude(config, cwd);
            ".claude/skills"
        }
        "gemini" => {
            found.skills(&config.join("skills"), None);
            found.skills(&home.join(".agents/skills"), None);
            found.manifests(&config.join("extensions"), "gemini-extension.json", false);
            ".gemini/skills"
        }
        "agy" => {
            // Use the same isolated HOME as AgyAdapter, including its built-in skills.
            for path in [
                "antigravity-cli/builtin/skills",
                "antigravity-cli/skills",
                "antigravity/skills",
                "config/skills",
            ] {
                found.skills(&config.join(path), None);
            }
            if let Some(isolated) = config.parent() {
                found.skills(&isolated.join(".agents/skills"), None);
            }
            found.manifests(&config.join("config/plugins"), "plugin.json", true);
            if let Some(cwd) = cwd {
                found.manifests(&cwd.join(".agents/plugins"), "plugin.json", true);
            }
            ".agents/skills"
        }
        _ => return AiCatalog::default(),
    };
    if let Some(cwd) = cwd {
        found.skills(&cwd.join(local), None);
    }
    AiCatalog {
        plugins: found.plugins.into_iter().collect(),
        skills: found.skills.into_iter().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Profile(PathBuf);
    impl Profile {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("neuzot-catalog-{name}-{}", std::process::id()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn put(&self, path: &str, data: &str) {
            let target = self.0.join(path);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::write(target, data).unwrap();
        }

        fn catalog(&self, id: &str, dir: &str) -> AiCatalog {
            collect(id, &self.0.join(dir), &self.0, Some(&self.0.join("repo")))
        }
    }

    impl Drop for Profile {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn catalog_roots_follow_only_valid_local_targets() {
        let p = Profile::new("map");
        let map = ".AI/environment.toml";
        p.put(".AI/managed/skills/local/SKILL.md", "");
        p.put(".AI/client/skills/client/SKILL.md", "");
        p.put(".AI/default/skills/default/SKILL.md", "");
        p.put(
            map,
            r#"version = 1
[links]
"~/.codex" = "managed"
"~/.gemini" = "client"
[roots]
copilot = "default"
"#,
        );
        let load = || super::super::AgentPaths::from_home(&p.0);
        let agents = load();
        assert_eq!(
            collect("codex", &agents.codex, &p.0, None).skills,
            ["local"]
        );
        assert_eq!(
            collect("gemini", &agents.gemini, &p.0, None).skills,
            ["client"]
        );
        assert_eq!(agents.agy, p.0.join(".AI/client/antigravity-cli"));
        assert_eq!(agents.copilot, p.0.join(".AI/default"));

        std::os::unix::fs::symlink(&p.0, p.0.join(".AI/alias")).unwrap();
        for target in ["..", "/", "alias", "missing", "environment.toml", ""] {
            p.put(
                map,
                &format!("version = 1\n[links]\n\"~/.codex\" = {target:?}"),
            );
            assert_eq!(load().codex, p.0.join(".codex"));
        }
        for invalid in ["[", "version = 2\n[links]\n\"~/.codex\" = 'managed'"] {
            p.put(map, invalid);
            assert_eq!(load().codex, p.0.join(".codex"));
        }
    }

    #[test]
    fn codex_distinguishes_installed_plugins_from_skills_and_stale_cache() {
        let p = Profile::new("codex");
        p.put(
            "custom/config.toml",
            r#"
            [plugins."editor@built-in"]
            enabled = true
            [plugins."disabled@built-in"]
            enabled = false
            [plugins."missing@built-in"]
            enabled = true
        "#,
        );
        let root = "custom/plugins/cache";
        for (dir, name) in [
            ("editor/1", "editor"),
            ("editor/2", "editor"),
            ("disabled/local", "disabled"),
            ("leftover/3", "leftover"),
        ] {
            let base = format!("{root}/built-in/{dir}");
            p.put(
                &format!("{base}/.codex-plugin/plugin.json"),
                &format!(r#"{{"name":"{name}"}}"#),
            );
            p.put(&format!("{base}/skills/check/SKILL.md"), "not executed");
        }
        p.put("custom/skills/.system/tool/SKILL.md", "");
        p.put(".agents/skills/tool/SKILL.md", "");
        p.put("repo/.agents/skills/extra/SKILL.md", "");
        p.put(
            "custom/plugins/cache/remote/github/.codex-remote-plugin-install.json",
            "{}",
        );
        p.put(
            "custom/plugins/cache/remote/github/1/plugin.json",
            r#"{"name":"github"}"#,
        );
        p.put(
            "custom/plugins/cache/remote/broken/.codex-remote-plugin-install.json",
            "{}",
        );
        p.put(
            "custom/plugins/cache/remote/broken/1/plugin.json",
            "invalid json",
        );
        let catalog = p.catalog("codex", "custom");
        assert_eq!(catalog.plugins, ["disabled", "editor", "github"]);
        assert_eq!(catalog.skills, ["editor:check", "extra", "tool"]);
    }

    #[test]
    fn agy_uses_isolated_home_and_workspace_without_marketplace_or_builtins() {
        let p = Profile::new("agy");
        for (dir, name) in [
            ("isolated/.gemini/config/plugins/design", "design"),
            ("repo/.agents/plugins/qa", "qa"),
            (
                "isolated/.gemini/antigravity-cli/cache/marketplaces/test",
                "catalog",
            ),
            (
                "isolated/.gemini/antigravity-cli/builtin/plugins/swarm",
                "swarm",
            ),
            (".gemini/config/plugins/private", "other-home"),
        ] {
            p.put(
                &format!("{dir}/plugin.json"),
                &format!(r#"{{"name":"{name}"}}"#),
            );
        }
        p.put(
            "isolated/.gemini/antigravity-cli/builtin/skills/plugin/SKILL.md",
            "",
        );
        p.put(
            "isolated/.gemini/config/plugins/design/skills/check/SKILL.md",
            "",
        );
        let catalog = p.catalog("agy", "isolated/.gemini");
        assert_eq!(catalog.plugins, ["design", "qa"]);
        assert_eq!(catalog.skills, ["design:check", "plugin"]);
    }

    #[test]
    fn claude_respects_install_registry_scope_and_gemini_reads_extensions() {
        let p = Profile::new("scope");
        p.put(
            ".gemini/extensions/extra/gemini-extension.json",
            r#"{"name":"extra"}"#,
        );
        p.put(".gemini/extensions/extra/skills/convert/SKILL.md", "");
        p.put(
            ".gemini/extensions/invalid/gemini-extension.json",
            r#"{"name":"bad\nlabel"}"#,
        );
        p.put(".claude/plugins/cache/tools/skills/lint/SKILL.md", "");
        let path = p.0.join(".claude/plugins/cache/tools");
        let registry = serde_json::json!({"version":2,"plugins":{
            "tools@local":[{"installPath":path, "scope":"user"}],
            "elsewhere@local":[{"installPath":path, "projectPath":p.0.join("other")}],
            "old@local":[{"installPath":p.0.join("removed")}]
        }});
        p.put(
            ".claude/plugins/installed_plugins.json",
            &registry.to_string(),
        );
        let catalog = p.catalog("claude", ".claude");
        assert_eq!(catalog.plugins, ["tools"]);
        assert_eq!(catalog.skills, ["tools:lint"]);
        let catalog = p.catalog("gemini", ".gemini");
        assert_eq!(catalog.plugins, ["extra"]);
        assert_eq!(catalog.skills, ["convert"]);
        assert_eq!(p.catalog("other", ".gemini"), AiCatalog::default());
    }
}
