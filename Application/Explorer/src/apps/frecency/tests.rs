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
