use std::collections::HashMap;
use std::fs;

use serde::{Deserialize, Serialize};

use crate::paths;

use super::model::{AppEntry, FrecencyEntry};

const FRECENCY_SCHEMA_V2: u32 = 2;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct FrecencyFileV2 {
    schema_version: u32,
    entries: HashMap<String, FrecencyEntry>,
}

pub fn load_app_frecency(apps: &[AppEntry]) -> HashMap<String, FrecencyEntry> {
    let path = paths::rice_data_file("app_frecency.json");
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
            eprintln!("[apps] dropping orphan frecency entry: {name}");
            continue;
        };
        let slot = out.entry(app.id.clone()).or_insert(FrecencyEntry::default());
        slot.count = slot.count.saturating_add(entry.count);
        slot.last_used = slot.last_used.max(entry.last_used);
    }
    out
}

pub fn save_app_frecency(map: &HashMap<String, FrecencyEntry>) {
    let path = paths::rice_data_file("app_frecency.json");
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
            source_root: PathBuf::from("/tmp"),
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
