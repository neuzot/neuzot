use neuzot_appearance_settings::read_ui_config;
use neuzot_config::{Roots, SaveFailure, merge_changes, resolve, try_update_json, update_json};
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
    raw["ai"] = json!({"profiles": neuzot_llm::Profiles::default()});
    raw["translate"] = json!({"backend": neuzot_llm::DEFAULT_BACKEND_ID});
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
            assert_eq!(SaveFailure::classify(&error), SaveFailure::Stale);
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
        let error = blocked.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::WouldBlock);
        assert_eq!(SaveFailure::classify(&error), SaveFailure::LockBusy);
        document["version"] = json!(2);
        Ok(())
    })?;
    // An existing reader keeps the old document even after the path changes.
    assert_eq!(serde_json::from_reader::<_, Value>(old)?, json!({"version": 1}));
    assert_eq!(serde_json::from_slice::<Value>(&fs::read(&path)?)?, json!({"version": 2}));
    try_update_json(path, |_| Ok(()))
}

#[test]
fn checked_edit_can_veto_publication_while_the_document_is_locked() -> io::Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("settings.json");
    let original = br#"{"value":1,"extension":true}"#;
    fs::write(&path, original)?;
    let result = neuzot_config::try_update_json_checked(path.clone(), |data| {
        data["value"] = json!(2);
        Ok(|| {
            let busy = try_update_json(path.clone(), |_| panic!("lock released before check"));
            assert_eq!(SaveFailure::classify(&busy.unwrap_err()), SaveFailure::LockBusy);
            Err(ErrorKind::TimedOut.into())
        })
    });
    assert_eq!(result.unwrap_err().kind(), ErrorKind::TimedOut);
    assert_eq!(fs::read(path)?, original);
    assert_eq!(fs::read_dir(dir.path())?.count(), 2); // Original plus its lock.
    Ok(())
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
fn drawer_starts_collapsed_unless_explicitly_disabled() -> io::Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("ui.json");
    fs::write(&path, r#"{"appearance":{}}"#)?;
    assert!(read_ui_config(&path)?.start_collapsed);
    for value in [false, true] {
        let raw = json!({"appearance": {}, "start_collapsed": value});
        fs::write(&path, raw.to_string())?;
        assert_eq!(read_ui_config(&path)?.start_collapsed, value);
    }
    fs::write(&path, r#"{"appearance":{},"start_collapsed":"false"}"#)?;
    assert_eq!(read_ui_config(&path).unwrap_err().kind(), ErrorKind::InvalidData);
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

#[test]
fn layered_save_distinguishes_stale_schema_and_value_from_lock_contention() -> io::Result<()> {
    // As in locked_edit above, isolate immediate reacquisition from concurrent forks.
    if !crate::in_temp_home(
        "settings::layered_save_distinguishes_stale_schema_and_value_from_lock_contention", false,
    ) {
        return Ok(());
    }
    let dir = tempdir()?;
    let roots = Roots {
        os: dir.path().join("os"),
        host: dir.path().join("host"),
        user: dir.path().join("user"),
    };
    fs::create_dir(&roots.os)?;
    fs::create_dir(&roots.user)?;
    let name = "settings.json";
    let path = roots.user.join(name);
    let definition = roots.os.join(name);
    let mut schema = json!({"size":{"type":"integer","default":3,"min":1,"max":5}});
    fs::write(&definition, schema.to_string())?;
    fs::write(&path, r#"{"size":3}"#)?;
    let observed = roots.load(name, None);
    let save = || roots.try_update_user_changes(name, &observed, &[("size", Some(json!(4)))], |_, _| false);
    update_json(path.clone(), |raw| {
        assert_eq!(SaveFailure::classify(&save().unwrap_err()), SaveFailure::LockBusy);
        raw["size"] = json!(2);
        Ok(())
    })?;
    assert_eq!(SaveFailure::classify(&save().unwrap_err()), SaveFailure::Stale);
    assert_eq!(serde_json::from_slice::<Value>(&fs::read(&path)?)?, json!({"size":2}));
    fs::write(&path, r#"{"size":3}"#)?;
    schema["size"]["max"] = json!(6);
    fs::write(definition, schema.to_string())?;
    assert_eq!(SaveFailure::classify(&save().unwrap_err()), SaveFailure::Stale);
    assert_eq!(fs::read_to_string(path)?, r#"{"size":3}"#);
    Ok(())
}

#[test]
fn pending_popup_write_rejects_duplicates_and_preserves_busy_reply() -> io::Result<()> {
    use neuzot_popup_settings::{Control, Writer};
    let mut writer = Writer::<()>::default();
    let cfg = PopupTranslateConfig::default();
    let (tx, rx) = std::sync::mpsc::channel();
    writer.submit(Control::Enabled, &cfg, (), |_| Err(SaveFailure::LockBusy.into()),
        move |failure| tx.send(failure).unwrap())?;
    let error = writer.submit(Control::Enabled, &cfg, (), |_| panic!("duplicate write"),
        |_| panic!("duplicate notification")).unwrap_err();
    assert_eq!(SaveFailure::classify(&error), SaveFailure::Pending);
    assert_eq!(rx.recv().unwrap(), Some(SaveFailure::LockBusy));
    assert_eq!(SaveFailure::classify(&ErrorKind::WouldBlock.into()), SaveFailure::Unconfirmed);
    Ok(())
}

#[test]
fn merge_conflict_preserves_location_and_stage_without_values() -> io::Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("prefs.json");
    let before = json!({"mode":"old-value"});
    let edited = json!({"mode":"new-value"});
    let current = json!({"mode":"concurrent-value"});
    fs::write(&path, current.to_string())?;
    let error = update_json(path.clone(), |raw| merge_changes(raw, &before, &edited, &current))
        .unwrap_err();
    assert_eq!(SaveFailure::classify(&error), SaveFailure::Stale);
    assert_eq!(SaveFailure::stage(&error), "merge");
    assert!(error.to_string().contains(&format!("{} [mode]", path.display())));
    assert!(!error.to_string().contains("-value"));
    assert_eq!(serde_json::from_slice::<Value>(&fs::read(path)?)?, current);
    Ok(())
}

#[test]
fn mode_conflict_precedes_owner_check_and_preserves_owner_failure() {
    use neuzot_translation::{ModeError, TranslateConfig, TranslateMode};
    let mut cfg = TranslateConfig::default();
    let original = cfg.mode();
    let next = if original == TranslateMode::Fast { TranslateMode::Deep } else { TranslateMode::Fast };
    let stale = cfg.set_mode_if::<()>(next, original, || panic!("unexpected owner check"));
    assert!(matches!(stale, Err(ModeError::Conflict)));
    let denied = cfg.set_mode_if(original, next, || Err(ErrorKind::PermissionDenied));
    assert!(matches!(denied, Err(ModeError::BeforeWrite(ErrorKind::PermissionDenied))));
    assert_eq!(cfg.mode(), original);
}
