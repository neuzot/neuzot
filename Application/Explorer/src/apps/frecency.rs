use std::collections::HashMap;
use std::fs;

use serde::{Deserialize, Serialize};

use crate::paths;

use super::model::{AppEntry, FrecencyEntry};

const FRECENCY_SCHEMA_V2: u32 = 2;

fn history_path() -> std::path::PathBuf {
    paths::data_path("app_frecency.json")
}

/// Back up the owner's document verbatim, including legacy_source and any
/// extensions. A rendered ranking is only a cache, never a recovery source.
pub fn export_history(destination: &std::path::Path) -> std::io::Result<()> {
    neuzot_config::recovery::export(&history_path(), destination)
}

/// Recovery preserves names from pre-ID builds for the normal owner migration.
/// Refuse to overwrite attempts recorded since the snapshot was taken.
pub fn restore_history(source: &std::path::Path) -> std::io::Result<()> {
    use std::io::ErrorKind;
    neuzot_config::recovery::restore_json(source, &history_path(), |bytes| {
        let raw: serde_json::Value = serde_json::from_slice(bytes)?;
        if raw.get("schema_version").is_some() {
            let file: FrecencyFileV2 = serde_json::from_value(raw)?;
            if file.schema_version != FRECENCY_SCHEMA_V2 {
                return Err(ErrorKind::Unsupported.into());
            }
        } else if !raw.get("entries").is_some_and(|entries| {
            serde_json::from_value::<HashMap<String, FrecencyEntry>>(entries.clone()).is_ok()
        }) {
            serde_json::from_value::<HashMap<String, FrecencyEntry>>(raw)?;
        }
        Ok(())
    })
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct FrecencyFileV2 {
    schema_version: u32,
    entries: HashMap<String, FrecencyEntry>,
}

pub fn load_app_frecency(apps: &[AppEntry]) -> HashMap<String, FrecencyEntry> {
    let path = history_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return HashMap::new();
    };

    if let Ok(v2) = serde_json::from_str::<FrecencyFileV2>(&raw)
        && v2.schema_version == FRECENCY_SCHEMA_V2
    {
        return v2.entries;
    }

    if let Ok(legacy) = serde_json::from_str::<HashMap<String, FrecencyEntry>>(&raw) {
        return migrate_legacy_name_map(legacy, apps);
    }

    // Tolerate manually wrapped files without schema_version.
    if let Ok(v2) = serde_json::from_str::<FrecencyFileV2>(&raw) {
        return v2.entries;
    }

    HashMap::new()
}

fn migrate_legacy_name_map(
    legacy: HashMap<String, FrecencyEntry>,
    apps: &[AppEntry],
) -> HashMap<String, FrecencyEntry> {
    let mut out = HashMap::new();
    for (name, entry) in legacy {
        let Some(app) = apps.iter().find(|a| a.name == name) else {
            eprintln!("[apps] skipping uninstalled app in ranking: {name}");
            continue;
        };
        let slot = out.entry(app.id.clone()).or_insert(FrecencyEntry::default());
        slot.count = slot.count.saturating_add(entry.count);
        slot.last_used = slot.last_used.max(entry.last_used);
    }
    out
}

pub fn save_app_frecency(map: &HashMap<String, FrecencyEntry>) {
    let path = history_path();
    let file = FrecencyFileV2 {
        schema_version: FRECENCY_SCHEMA_V2,
        entries: map.clone(),
    };
    paths::atomic_write_json(&path, &file);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn app(id: &str, name: &str) -> AppEntry {
        AppEntry {
            id: id.into(),
            desktop_file: PathBuf::from(format!("/tmp/{id}.desktop")),
            name: name.into(),
            local_name: String::new(),
            generic_name: String::new(),
            exec: "true".into(),
            exec_argv: vec!["true".into()],
            exec_bin: "true".into(),
            comment: String::new(),
            keywords: String::new(),
            icon: String::new(),
            startup_wm_class: String::new(),
        }
    }

    #[test]
    fn migrates_legacy_name_keys_to_ids_and_drops_orphans() {
        let apps = vec![app("org.kde.kwrite", "KWrite")];
        let mut legacy = HashMap::new();
        legacy.insert(
            "KWrite".to_string(),
            FrecencyEntry {
                count: 3,
                last_used: 10,
            },
        );
        legacy.insert(
            "Missing".to_string(),
            FrecencyEntry {
                count: 9,
                last_used: 99,
            },
        );
        let migrated = migrate_legacy_name_map(legacy, &apps);
        assert_eq!(migrated.len(), 1);
        assert_eq!(migrated.get("org.kde.kwrite").map(|e| e.count), Some(3));
    }
}

/// Merge one attempt under the same sibling lock as other configuration
/// writers. Never replace a malformed or newer history with an empty map.
pub fn record_attempt(
    apps: &[AppEntry],
    id: &str,
    now: u64,
) -> std::io::Result<HashMap<String, FrecencyEntry>> {
    use std::io::{Error, ErrorKind};
    let mut result = HashMap::new();
    neuzot_config::update_json(history_path(), |value| {
        let mut entries = if let Some(schema) = value.get("schema_version") {
            if schema.as_u64() != Some(u64::from(FRECENCY_SCHEMA_V2)) {
                return Err(Error::new(ErrorKind::InvalidData, "unsupported history version"));
            }
            serde_json::from_value::<FrecencyFileV2>(value.clone())?.entries
        } else if let Some(map) = value.get("entries")
            && let Ok(map) = serde_json::from_value(map.clone())
        {
            map
        } else {
            migrate_legacy_name_map(serde_json::from_value(value.clone())?, apps)
        };
        let entry = entries.entry(id.to_owned()).or_default();
        entry.count = entry.count.saturating_add(1);
        entry.last_used = now;
        if value.get("schema_version").is_none() {
            let original = value.take();
            *value = serde_json::json!({
                "schema_version": FRECENCY_SCHEMA_V2,
                "entries": entries,
            });
            // Preserve even uninstalled or ambiguously named launchers on migration.
            if original.as_object().is_some_and(|map| !map.is_empty()) {
                value["legacy_source"] = original;
            }
        } else {
            // Keep extension fields written by another compatible release.
            value["entries"][id]["count"] = serde_json::json!(entry.count);
            value["entries"][id]["last_used"] = serde_json::json!(entry.last_used);
        }
        result = entries;
        Ok(())
    })?;
    Ok(result)
}
