//! Provider catalogs. Only model alternatives reported by a provider are selectable.
use crate::{AvailableModel, Effort, ProviderEnv, providers::agy_rust_toolchain_env};
use std::{
    path::Path,
    process::{Command, Stdio},
};

/// Group only matching ID and display suffixes. Parentheses in names like
/// "Orchestrator (Argon)" are part of the name, not a reasoning level.
pub fn parse_agy_models(output: &str) -> Vec<AvailableModel> {
    let mut groups: Vec<(String, AvailableModel)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in output.lines() {
        let Some((id, label)) = line.trim().split_once('\t') else {
            continue;
        };
        let label = label.trim();
        if id.is_empty()
            || !id.starts_with(|c: char| c.is_ascii_alphanumeric())
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_./:".contains(&c))
            || label.is_empty()
            || label.chars().any(char::is_control)
            || !seen.insert(id)
        {
            continue;
        }
        let (base, name, effort) = Effort::ALL
            .iter()
            .find_map(|&effort| {
                let base = id.strip_suffix(effort.suffix())?.strip_suffix('-')?;
                let name = label.strip_suffix(&format!(" ({})", effort.display_name()))?;
                Some((base, name, Some(effort)))
            })
            .unwrap_or((id, label, None));
        let existing = groups.iter_mut().find(|(key, m)| {
            key == base && m.name == name && effort.is_some() && m.variants[0].0.is_some()
        });
        if let Some((_, model)) = existing {
            model.variants.push((effort, id.into()));
        } else {
            groups.push((
                base.into(),
                AvailableModel {
                    name: name.into(),
                    input_limit: None,
                    variants: vec![(effort, id.into())],
                },
            ));
        }
    }
    groups.into_iter().map(|(_, model)| model).collect()
}

pub fn agy_catalog(env: &ProviderEnv) -> Vec<AvailableModel> {
    use std::io::Read;

    const MAX_CATALOG: u64 = 2 * 1024 * 1024;
    let Ok(mut child) = Command::new("timeout")
        .args(["--kill-after=2s", "15s", "agy", "models"])
        .env("HOME", &env.agy_home)
        .envs(agy_rust_toolchain_env(env))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return Vec::new();
    };
    let mut bytes = Vec::new();
    let complete = child.stdout.take().is_some_and(|out| {
        out.take(MAX_CATALOG + 1).read_to_end(&mut bytes).is_ok()
            && bytes.len() as u64 <= MAX_CATALOG
    });
    if !child.wait().is_ok_and(|status| status.success()) || !complete {
        return Vec::new();
    }
    parse_agy_models(&String::from_utf8_lossy(&bytes))
}

pub fn parse_codex_catalog(cache: &[u8]) -> Vec<AvailableModel> {
    let mut result = Vec::new();
    let Ok(data) = serde_json::from_slice::<serde_json::Value>(cache) else {
        return result;
    };
    let Some(models) = data["models"].as_array() else {
        return result;
    };
    let mut seen = std::collections::HashSet::new();
    for model in models {
        let Some(id) = model["slug"].as_str() else {
            continue;
        };
        if model["visibility"] != "list"
            || !id.starts_with(|c: char| c.is_ascii_alphanumeric())
            || id.contains(char::is_whitespace)
            || id.contains(char::is_control)
            || !seen.insert(id)
        {
            continue;
        }
        let mut variants = Vec::new();
        if let Some(levels) = model["supported_reasoning_levels"].as_array() {
            for level in levels {
                if let Some(e) = level["effort"].as_str().and_then(Effort::parse) {
                    variants.push((Some(e), id.to_string()));
                }
            }
        }
        if variants.is_empty() {
            variants.push((None, id.to_string()));
        }
        let input_limit = model["context_window"]
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
            .filter(|v| *v > 0);
        result.push(AvailableModel {
            name: id.into(),
            variants,
            input_limit,
        });
    }
    result
}

pub fn codex_catalog(home: &Path) -> Vec<AvailableModel> {
    std::fs::read(home.join("models_cache.json"))
        .map(|cache| parse_codex_catalog(&cache))
        .unwrap_or_default()
}
