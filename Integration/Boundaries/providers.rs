//! Provider ownership across chat, Translation1 and legacy configuration.
use neuzot_ai_chat::save_preferences;
use neuzot_config::{SaveFailure, try_update_json};
use neuzot_llm::{DEFAULT_BACKEND_ID, Effort, ModelProfile, parse_agy_models};
use neuzot_shell_common::{
    config::{self, AppsChange},
    paths,
    translate_state::{
        preferences::{Choice, Edit, commit_if},
        routing::Setup,
    },
};
use serde_json::{Value, json};
use std::{fs, io, io::ErrorKind, os::unix::fs::PermissionsExt};

fn config_json() -> io::Result<Value> {
    Ok(serde_json::from_slice(&fs::read(config::config_path())?)?)
}

#[test]
fn first_chat_save_pins_the_previous_translation_provider_and_model() -> io::Result<()> {
    if !crate::in_temp_home(
        "providers::first_chat_save_pins_the_previous_translation_provider_and_model",
        false,
    ) {
        return Ok(());
    }
    let path = config::config_path();
    let hub = paths::config_path("keyhub.json");
    fs::create_dir_all(path.parent().unwrap())?;
    let original = ModelProfile::legacy("neon-high", Some("old"));
    let chat = ModelProfile::legacy("neo-low", Some("new"));
    for (keyhub, legacy, expected) in [
        (Some("codex"), Some("agy"), "codex"),
        (None, Some("agy"), "agy"),
        (None, None, "claude"),
        (Some("invalid"), Some("invalid"), "claude"),
    ] {
        let bytes = keyhub.map(|id| format!("{{ \"translation\": \"{id}\", \"extra\": 23 }}\n"));
        if let Some(contents) = &bytes {
            fs::write(&hub, contents)?;
        } else if hub.try_exists()? {
            fs::remove_file(&hub)?;
        }
        let mut raw = json!({
            "schema_version": 2,
            "ai": {"backend": "claude", "agy_model": "neon-high", "codex_model": "old"},
            "translate": {"drawer_mode": "auto", "extension": true}
        });
        if let Some(id) = legacy {
            raw["translate"]["legacy_backend"] = json!(id);
        }
        fs::write(&path, raw.to_string())?;
        let setup = Setup::load();
        assert_eq!(setup.backend, expected);
        assert_eq!(setup.profile, original);
        assert_eq!(config_json()?, raw);
        config::save_apps_change(AppsChange::Preview(true))?;
        raw["apps"] = json!({"preview": true});
        assert_eq!(config_json()?, raw);

        config::update_app_config(|cfg| save_preferences(cfg, &chat, "gemini"))?;
        let saved = config_json()?;
        assert_eq!(saved["schema_version"], 3);
        raw["translate"]["backend"] = json!(expected);
        assert_eq!(saved["translate"], raw["translate"]);
        assert_eq!(saved["ai"]["backend"], "gemini");
        assert_eq!(
            saved["ai"]["profiles"],
            json!({"chat": chat, "translation": original})
        );
        assert_eq!(hub.try_exists()?, bytes.is_some());
        if let Some(contents) = bytes {
            assert_eq!(fs::read_to_string(&hub)?, contents);
        }
        fs::write(&hub, r#"{"translation":"gemini"}"#)?;
        config::update_app_config(|cfg| save_preferences(cfg, &chat, "agy"))?;
        assert_eq!(config_json()?["translate"], saved["translate"]);
        assert_eq!(Setup::load(), setup);
    }
    Ok(())
}

#[test]
fn legacy_keyhub_only_migrates_before_v3() -> io::Result<()> {
    if !crate::in_temp_home("providers::legacy_keyhub_only_migrates_before_v3", false) {
        return Ok(());
    }
    let path = config::config_path();
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(
        paths::config_path("keyhub.json"),
        r#"{"translation":"agy"}"#,
    )?;
    assert_eq!(Setup::load().backend, "agy");
    assert!(!path.try_exists()?);
    config::update_app_config(|_| {})?;
    assert_eq!(config_json()?["translate"]["backend"], "agy");

    fs::remove_file(paths::config_path("keyhub.json"))?;
    fs::write(&path, r#"{"cliBackend":"codex","agyModel":"neon-high"}"#)?;
    config::update_app_config(|cfg| {
        save_preferences(cfg, &ModelProfile::default(), DEFAULT_BACKEND_ID)
    })?;
    assert_eq!(Setup::load().backend, "codex");
    assert_eq!(Setup::load().profile.agy_id, "neon-high");
    assert_eq!(config::load_app_config().ai.backend, DEFAULT_BACKEND_ID);

    fs::write(
        paths::config_path("keyhub.json"),
        r#"{"translation":"agy"}"#,
    )?;
    let mut raw = json!({
        "schema_version": 3,
        "ai": {"backend": "claude"},
        "translate": {"legacy_backend": "codex"}
    });
    for id in [None, Some("unsupported")] {
        if let Some(id) = id {
            raw["translate"]["backend"] = json!(id);
        }
        fs::write(&path, raw.to_string())?;
        assert_eq!(Setup::load().backend, DEFAULT_BACKEND_ID);
        config::update_app_config(|_| {})?;
        assert_eq!(config_json()?, raw);
        config::update_app_config(|cfg| save_preferences(cfg, &ModelProfile::default(), "agy"))?;
        assert_eq!(config_json()?["translate"], raw["translate"]);
        assert_eq!(Setup::load().backend, DEFAULT_BACKEND_ID);
    }
    Ok(())
}

fn backend(before: &str, next: &str, verify: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    let edit = Edit::Backend {
        before: before.into(),
        next: next.into(),
    };
    commit_if(
        edit,
        |_| panic!("provider selection does not require a model catalog"),
        verify,
    )
}

fn install_cli_fixture(id: &str) -> io::Result<()> {
    fs::create_dir_all("bin")?;
    let path = std::path::Path::new("bin").join(id);
    fs::write(&path, "#!/bin/sh\nexit 1\n")?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

#[test]
fn sparse_v3_does_not_import_chat_models_or_create_another_owners_profile() -> io::Result<()> {
    if !crate::in_temp_home(
        "providers::sparse_v3_does_not_import_chat_models_or_create_another_owners_profile",
        false,
    ) {
        return Ok(());
    }
    let path = config::config_path();
    fs::create_dir_all(path.parent().unwrap())?;
    let mut raw = json!({
        "schema_version": 3,
        "ai": {"backend": "claude", "codex_model": "old-chat-only"},
        "translate": {"backend": "codex"}
    });
    for null_profiles in [false, true] {
        if null_profiles {
            raw["ai"]["profiles"] = Value::Null;
        }
        fs::write(&path, raw.to_string())?;
        assert_eq!(Setup::load().profile, ModelProfile::default());
        config::update_app_config(|_| {})?;
        assert_eq!(config_json()?, raw);
        let chat = ModelProfile::legacy("", Some("new-chat-only"));
        config::update_app_config(|cfg| save_preferences(cfg, &chat, "agy"))?;
        let saved = config_json()?;
        assert_eq!(saved["translate"], raw["translate"]);
        assert!(saved["ai"]["profiles"].get("translation").is_none());
        assert_eq!(Setup::load().profile, ModelProfile::default());

        fs::write(&path, raw.to_string())?;
        commit_if(
            Edit::Profile {
                backend: "codex".into(),
                before: ModelProfile::default(),
                choice: Choice::Effort(Some(Effort::Low)),
            },
            |_| {
                neuzot_llm::parse_codex_catalog(
                br#"{"models":[{"slug":"test","visibility":"list","supported_reasoning_levels":[{"effort":"low"}]}]}"#,
            )
            },
            || Ok(()),
        )?;
        let saved = config_json()?;
        assert_eq!(saved["ai"]["codex_model"], "old-chat-only");
        assert!(saved["ai"]["profiles"].get("chat").is_none());
        assert_eq!(Setup::load().profile.codex_effort, Some(Effort::Low));
    }
    Ok(())
}

#[test]
fn backend_write_is_guarded_and_preserves_chat_and_split_profiles() -> io::Result<()> {
    if !crate::in_temp_home(
        "providers::backend_write_is_guarded_and_preserves_chat_and_split_profiles",
        false,
    ) {
        return Ok(());
    }
    let path = config::config_path();
    fs::create_dir_all(path.parent().unwrap())?;
    install_cli_fixture("codex")?;
    install_cli_fixture("unsupported")?;
    fs::write("bin/claude", "not executable")?;
    let mut raw = json!({
        "schema_version": 2,
        "ai": {"backend": "claude", "profiles": {
            "chat": {"codex_model": "chat"},
            "translation": {"codex_model": "translation", "extension": true}
        }},
        "translate": {"backend": "agy", "legacy_backend": "claude", "extension": 5}
    });
    let bytes = raw.to_string();
    fs::write(&path, &bytes)?;
    fs::write(
        paths::config_path("keyhub.json"),
        r#"{"translation":"gemini"}"#,
    )?;
    assert_eq!(Setup::load().backend, "agy");
    for invalid in ["unsupported", "claude", "gemini"] {
        let error = backend("agy", invalid, || {
            panic!("invalid provider reached owner check")
        })
        .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
    }
    let stale = backend("gemini", "codex", || {
        panic!("stale edit reached owner check")
    })
    .unwrap_err();
    assert_eq!(SaveFailure::classify(&stale), SaveFailure::Stale);
    assert_eq!(SaveFailure::stage(&stale), "backend");
    let denied = backend("agy", "codex", || Err(ErrorKind::PermissionDenied.into())).unwrap_err();
    assert_eq!(denied.kind(), ErrorKind::PermissionDenied);
    assert_eq!(fs::read_to_string(&path)?, bytes);

    let mut verified = false;
    backend("agy", "codex", || {
        let busy = try_update_json(path.clone(), |_| panic!("missing lock")).unwrap_err();
        assert_eq!(SaveFailure::classify(&busy), SaveFailure::LockBusy);
        verified = true;
        Ok(())
    })?;
    assert!(verified);
    raw["schema_version"] = json!(3);
    raw["translate"]["backend"] = json!("codex");
    assert_eq!(config_json()?, raw);
    let setup = Setup::load();
    assert_eq!(setup.backend, "codex");
    assert_eq!(setup.profile.codex_model.as_deref(), Some("translation"));
    let edit = Edit::Profile {
        backend: setup.backend,
        before: setup.profile,
        choice: Choice::Model(None),
    };
    commit_if(edit, |_| panic!("no catalog needed for reset"), || Ok(()))?;
    raw["ai"]["profiles"]["translation"]["codex_model"] = Value::Null;
    assert_eq!(config_json()?, raw);
    Ok(())
}

#[test]
fn profile_edit_rechecks_provider_after_catalog_lookup() -> io::Result<()> {
    if !crate::in_temp_home(
        "providers::profile_edit_rechecks_provider_after_catalog_lookup",
        false,
    ) {
        return Ok(());
    }
    let path = config::config_path();
    fs::create_dir_all(path.parent().unwrap())?;
    install_cli_fixture("codex")?;
    let mut raw = json!({"schema_version": 3, "translate": {"backend": "agy"}});
    fs::write(&path, raw.to_string())?;
    let setup = Setup::load();
    let edit = Edit::Profile {
        backend: setup.backend,
        before: setup.profile,
        choice: Choice::Effort(Some(Effort::Low)),
    };
    let error = commit_if(
        edit,
        |_| {
            backend("agy", "codex", || Ok(())).unwrap();
            parse_agy_models("gemini-neon-low\tNeon (Low)")
        },
        || panic!("provider changed during lookup"),
    )
    .unwrap_err();
    assert_eq!(SaveFailure::classify(&error), SaveFailure::Stale);
    assert_eq!(SaveFailure::stage(&error), "profile");
    raw["translate"]["backend"] = json!("codex");
    assert_eq!(config_json()?, raw);
    Ok(())
}

#[test]
fn backend_wire_edit_rejects_extra_fields() {
    let body = json!({"Backend": {"before": "agy", "next": "codex"}});
    let mut extra = body.clone();
    extra["Backend"]["approved"] = json!(true);
    assert!(serde_json::from_value::<Edit>(extra).is_err());
    assert!(matches!(
        serde_json::from_value::<Edit>(body),
        Ok(Edit::Backend { .. })
    ));
}
