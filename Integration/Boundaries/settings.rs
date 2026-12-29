use neuzot_appearance_settings::read_ui_config;
use neuzot_config::{Roots, merge_changes, resolve, try_update_json, update_json};
use neuzot_explorer_settings::{AppsChange, AppsViewModeConfig as View};
use neuzot_popup_settings::{Edit as PopupEdit, PopupTranslateConfig};
use neuzot_shell_common::config::{self, AppConfig};
use neuzot_translation::{
    library::{Edit, Glossary},
    store::{TermError, put_term, remove_term},
};
use serde_json::{Value, json};
use std::{fs, io, io::ErrorKind};
use tempfile::tempdir;

#[test]
fn app_config_owner_preserves_unknown_keys_and_rejects_invalid_files() -> io::Result<()> {
    if !crate::in_temp_home("settings::app_config_owner_preserves_unknown_keys_and_rejects_invalid_files", false) {
        return Ok(());
    }
    let path = config::config_path();
    assert!(path.starts_with(std::env::current_dir()?));
    fs::create_dir_all(path.parent().unwrap())?;
    let mut raw = json!({"extra": 42, "apps": {"preview": false, "future": [1, 2]}});
    fs::write(&path, raw.to_string())?;
    config::update_app_config(|cfg| cfg.apps.preview = true)?;
    raw["schema_version"] = json!(config::APP_CONFIG_SCHEMA);
    raw["apps"]["preview"] = json!(true);
    assert_eq!(serde_json::from_slice::<Value>(&fs::read(&path)?)?, raw);
    for invalid in [json!({"apps":{"view_mode":"invalid"}}),
                    json!({"schema_version":config::APP_CONFIG_SCHEMA + 1})] {
        let bytes = serde_json::to_vec(&invalid)?;
        fs::write(&path, &bytes)?;
        assert!(config::update_app_config(|cfg| cfg.apps.preview = true).is_err());
        assert_eq!(fs::read(&path)?, bytes);
    }
    Ok(())
}

#[test]
fn app_config_merge_preserves_extensions_and_concurrent_explorer_changes() -> io::Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("config.json");
    let mut raw = json!({
        "extension": [1, 2],
        "apps": {"view_mode": "list", "extra": {"color": "red"}},
        "translate": {"custom": true}
    });
    let before = serde_json::from_value::<AppConfig>(raw.clone())?.normalize();
    let mut edited = before.clone();
    edited.apps.preview = true;
    fs::write(&path, raw.to_string())?;
    update_json(path.clone(), |live| {
        AppsChange::View(View::List, View::Grid).apply(&mut live["apps"])
    })?;
    update_json(path.clone(), |live| {
        let current = serde_json::from_value::<AppConfig>(live.clone())?.normalize();
        merge_changes(live, &before, &edited, &current)
    })?;
    raw["apps"]["view_mode"] = json!("grid");
    raw["apps"]["preview"] = json!(true);
    assert_eq!(serde_json::from_slice::<Value>(&fs::read(path)?)?, raw);
    Ok(())
}

#[test]
fn explorer_rejects_stale_and_malformed_views_without_overwriting_them() -> io::Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("config.json");
    for mode in ["grid", "unknown"] {
        let raw = json!({"apps": {"view_mode": mode}}).to_string();
        fs::write(&path, &raw)?;
        let error = update_json(path.clone(), |live| {
            AppsChange::View(View::List, View::Files).apply(&mut live["apps"])
        }).unwrap_err();
        if mode == "grid" {
            assert_eq!(error.kind(), ErrorKind::WouldBlock);
        } else {
            assert!(serde_json::from_str::<AppConfig>(&raw).is_err());
        }
        assert_eq!(fs::read_to_string(&path)?, raw);
    }
    Ok(())
}

#[test]
fn locked_edit_rejects_competing_writer_and_replaces_the_document() -> io::Result<()> {
    // A concurrent fork can retain the lock descriptor until exec. Keep this
    // immediate reacquisition check in a process without unrelated workers.
    if !crate::in_temp_home("settings::locked_edit_rejects_competing_writer_and_replaces_the_document", false) {
        return Ok(());
    }
    let dir = tempdir()?;
    let path = dir.path().join("settings.json");
    fs::write(&path, r#"{"version":1}"#)?;
    let old = fs::File::open(&path)?;
    update_json(path.clone(), |document| {
        let blocked = try_update_json(path.clone(), |_| panic!("competing edit ran"));
        assert_eq!(blocked.unwrap_err().kind(), ErrorKind::WouldBlock);
        document["version"] = json!(2);
        Ok(())
    })?;
    // An existing reader keeps the old document even after the path changes.
    assert_eq!(serde_json::from_reader::<_, Value>(old)?, json!({"version": 1}));
    assert_eq!(serde_json::from_slice::<Value>(&fs::read(&path)?)?, json!({"version": 2}));
    try_update_json(path, |_| Ok(()))
}

#[test]
fn invalid_layered_edit_rejects_the_whole_batch() -> io::Result<()> {
    let dir = tempdir()?;
    let roots = Roots {
        os: dir.path().join("os"),
        host: dir.path().join("host"),
        user: dir.path().join("user"),
    };
    let name = "settings.json";
    fs::create_dir(&roots.os)?;
    fs::create_dir(&roots.user)?;
    let schema = json!({
        "enabled": {"type": "boolean", "default": false},
        "size": {"type": "integer", "default": 3, "min": 1, "max": 5}
    });
    fs::write(roots.os.join(name), schema.to_string())?;
    let path = roots.user.join(name);
    fs::write(&path, r#"{"extra":42}"#)?;
    let current = roots.load(name, None);
    let changes = [("enabled", Some(json!(true))), ("size", Some(json!(6)))];
    let result = roots.update_user_changes(name, &current, &changes, |_, _| false);
    assert_eq!(result.unwrap_err().kind(), ErrorKind::InvalidInput);
    assert_eq!(fs::read_to_string(&path)?, r#"{"extra":42}"#);
    roots.update_user_changes(name, &current, &changes[..1], |_, _| false)?;
    assert_eq!(serde_json::from_slice::<Value>(&fs::read(path)?)?, json!({"extra":42,"enabled":true}));
    Ok(())
}

#[test]
fn appearance_rejects_out_of_range_values_without_legacy_fallback() -> io::Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("ui.json");
    // Supply appearance explicitly so the reader never opens legacy drawer state.
    fs::write(&path, r#"{"appearance":{"font_size":32}}"#)?;
    assert_eq!(read_ui_config(&path)?.appearance.font_size, Some(32.0));
    fs::write(&path, r#"{"appearance":{"font_size":33}}"#)?;
    assert_eq!(read_ui_config(&path).unwrap_err().kind(), ErrorKind::InvalidData);
    Ok(())
}

#[test]
fn popup_edits_must_satisfy_both_installed_and_bundled_limits() -> io::Result<()> {
    let schema = r#"{"width":{"type":"integer","default":640,"min":400,"max":1400}}"#;
    let current = resolve(schema, None, Some(r#"{"width":800}"#), None);
    assert_eq!(PopupTranslateConfig::from_settings(&current)?.width, 800);
    PopupEdit::from_editor(&current, "width", Some(json!(400)))?;
    for width in [380, 1300] {
        let edit = PopupEdit::from_editor(&current, "width", Some(json!(width)));
        assert_eq!(edit.unwrap_err().kind(), ErrorKind::InvalidInput);
    }
    Ok(())
}

#[test]
fn glossary_conflicts_only_on_the_observed_term() {
    let mut terms: Glossary = vec![("bank".into(), "은행".into())];
    let Some(Edit::Put { source, translation, expected }) = Edit::put(&terms, "bank", "둑") else {
        panic!("missing glossary edit");
    };
    assert_eq!(expected, ["은행"]);
    assert_eq!(put_term(&mut terms, "river", "강", &[]), Ok(true));
    assert_eq!(put_term(&mut terms, "bank", "강둑", &expected), Ok(true));
    let latest = terms.clone();
    let stale = put_term(&mut terms, &source, &translation, &expected);
    assert_eq!(stale, Err(TermError::Conflict));
    assert_eq!(remove_term(&mut terms, "bank", "은행"), Err(TermError::Conflict));
    assert_eq!(put_term(&mut terms, "bank", "강둑", &expected), Ok(false));
    assert_eq!(terms, latest);
}
