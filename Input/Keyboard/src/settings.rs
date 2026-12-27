//! Read-only discovery. Keep keymaps, flash commands, HID and caches out of CLI queries.
use crate::{MANIFEST, USER_DIR, keyboard_root, manifest_path, qmk_service, xremap};
use neuzot_config::paths;
use serde_json::{Value, json};
use std::path::Path;

/// Drawer handles opening its keyboard tab when there are no arguments.
pub fn settings_cli(args: &[String]) -> Result<(), String> {
    let key = match args {
        [flag] if flag == "--path" => {
            println!("{}", manifest_path().display());
            return Ok(());
        }
        [flag] if flag == "--list" => None,
        [flag, key] if flag == "--get" => Some(key.as_str()),
        _ => return Err("usage: --path | --list | --get KEY".into()),
    };
    for row in describe(&paths::home_dir(), key)? {
        println!("{row}");
    }
    Ok(())
}

fn describe(home: &Path, key: Option<&str>) -> Result<Vec<Value>, String> {
    let root = keyboard_root(home);
    let user = home.join(USER_DIR);
    let manifest = root.join(MANIFEST);
    let from_manifest = |name: &str, value: Value| {
        json!({
            "key": name, "value": value,
            "source": manifest, "user_path": user.join(MANIFEST),
        })
    };
    let mut rows = vec![];
    if key.is_none() || key == Some("manifest") {
        rows.push(from_manifest("manifest", json!(manifest)));
    }
    if key.is_none() || key == Some("xremap") {
        let rules = xremap::root_for(home);
        let files = xremap::rule_paths(&rules).map_err(|e| format!("{}: {e}", rules.display()))?;
        rows.push(json!({
            "key": "xremap", "value": files,
            "source": rules, "user_path": home.join(xremap::USER_DIR),
        }));
    }
    if key.is_none_or(|k| k == "keyboards" || k.starts_with("keyboards.")) {
        let boards = qmk_service::load_manifest(&manifest)?;
        if key.is_none() || key == Some("keyboards") {
            let ids: Vec<_> = boards.iter().map(|board| &board.id).collect();
            rows.push(from_manifest("keyboards", json!(ids)));
        }
        let path = |file: &str| (!file.is_empty()).then(|| root.join(file));
        for board in boards {
            let name = format!("keyboards.{}", board.id);
            if key.is_none() || key == Some(name.as_str()) {
                rows.push(from_manifest(
                    &name,
                    json!({
                        "id": board.id,
                        "keymap": path(&board.keymap),
                        "layout_json": path(&board.layout_json),
                        "via_layout": path(&board.via_layout),
                    }),
                ));
            }
        }
    }
    if rows.is_empty() {
        return Err("unknown keyboard setting (see --list)".into());
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn manifest_switches_the_whole_tree_without_merging_legacy_files() {
        let home = tempfile::tempdir().unwrap();
        let old = home.path().join(".local/src/KBD");
        let user = home.path().join("Config/Input/Keyboard/KBD");
        fs::create_dir_all(old.join("common")).unwrap();
        fs::write(
            old.join("keyboards.json"),
            r#"{"keyboards":[{"id":"old"}]}"#,
        )
        .unwrap();
        fs::write(old.join("common/xremap-old.yml"), "private").unwrap();
        let get = |key| describe(home.path(), Some(key)).unwrap().remove(0);
        let legacy = get("keyboards");
        assert_eq!(legacy["source"], json!(old.join("keyboards.json")));
        assert_eq!(legacy["user_path"], json!(user.join("keyboards.json")));
        assert!(!user.exists());

        fs::create_dir_all(user.join("apps")).unwrap();
        fs::write(user.join("apps/new.yml"), "private").unwrap();
        assert_eq!(
            get("xremap")["value"],
            json!([old.join("common/xremap-old.yml")])
        );
        fs::write(
            user.join("keyboards.json"),
            r#"{"keyboards":[{"id":"board","keymap":"board/keymap.c",
                "via_layout":"../external/layout.json","flash":"private"}]}"#,
        )
        .unwrap();
        assert_eq!(get("keyboards")["value"], json!(["board"]));
        assert_eq!(get("xremap")["value"], json!([user.join("apps/new.yml")]));
        let board = get("keyboards.board");
        assert_eq!(board["source"], board["user_path"]);
        assert_eq!(board["value"]["keymap"], json!(user.join("board/keymap.c")));
        assert_eq!(
            board["value"]["via_layout"],
            json!(user.join("../external/layout.json"))
        );
        let rows = describe(home.path(), None).unwrap();
        assert!(rows.contains(&board));
        assert!(!json!(rows).to_string().contains("private"));
        assert!(describe(home.path(), Some("keyboards.old")).is_err());
    }

    #[test]
    fn remaps_switch_independently_and_empty_rules_do_not_restore_old_commands() {
        let home = tempfile::tempdir().unwrap();
        let old = home.path().join(".local/src/KBD");
        fs::create_dir_all(old.join("common")).unwrap();
        fs::write(old.join(MANIFEST), r#"{"keyboards":[{"id":"old"}]}"#).unwrap();
        fs::write(old.join("common/xremap-old.yml"), "").unwrap();
        let remaps = || describe(home.path(), Some("xremap")).unwrap().remove(0);
        let personal = home.path().join("Config/Input/Keyboard/xremap");
        assert_eq!(remaps()["source"], json!(old));
        assert_eq!(remaps()["user_path"], json!(personal));
        assert!(!personal.exists());
        fs::create_dir_all(personal.join("apps")).unwrap();
        assert_eq!(remaps()["value"], json!([]));
        fs::create_dir(personal.join("common")).unwrap();
        let files = ["common/xremap-z.yml", "apps/a.yml", "apps/z.yml"].map(|s| personal.join(s));
        for path in files.iter().rev() {
            fs::write(path, "private").unwrap();
        }
        assert_eq!(remaps()["source"], json!(personal));
        assert_eq!(remaps()["value"], json!(files));
        assert_eq!(keyboard_root(home.path()), old);
    }

    #[test]
    fn invalid_manifest_reports_location_only_and_remains_discoverable() {
        let home = tempfile::tempdir().unwrap();
        let user = home.path().join(USER_DIR);
        fs::create_dir_all(&user).unwrap();
        fs::write(user.join(MANIFEST), r#"{"keyboards":"private"}"#).unwrap();
        let error = describe(home.path(), None).unwrap_err();
        assert!(error.contains("keyboards.json"));
        assert!(!error.contains("private"));
        let rows = describe(home.path(), Some("manifest")).unwrap();
        assert_eq!(rows[0]["value"], json!(user.join(MANIFEST)));
    }
}
