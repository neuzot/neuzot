//! Exercise both owners with the same catalog, without consulting installed CLIs.
use neuzot_ai_chat::policy::{self as chat, Task};
use neuzot_llm::{
    ChoiceError, CredentialProvider, Effort, LlmError, ModelProfile, Report, parse_agy_models,
    parse_codex_catalog,
};
use neuzot_shell_common::{
    config::{AppConfig, UiLanguage},
    services::ai_backend::{ReportDisplay, ShellCredentials},
};
use neuzot_translation::TranslateRequest;
use neuzot_translation_client::{
    policy::{Selection, TranslationReason, TranslationTask},
    routing::{Change, Problem, Setup, prepare},
};
use serde_json::json;

fn request(mode: &str, source: &str) -> TranslateRequest {
    TranslateRequest {
        mode: mode.into(),
        source_text: source.into(),
        target_lang: "en".into(),
        tone: "default".into(),
        alt_mode: false,
        wiki_mode: false,
        wiki_context: String::new(),
        browser_context: None,
        glossary: vec![],
        cli_backend: String::new(),
    }
}

#[test]
fn legacy_and_split_profiles_keep_their_json_contract() {
    let legacy = json!({
        "backend":"agy", "codex_model":"pinned", "agy_model":"gemini-4-neon-high"
    });
    let mut cfg: AppConfig = serde_json::from_value(json!({"ai":legacy})).unwrap();
    assert_eq!(serde_json::to_value(&cfg).unwrap()["ai"], legacy);
    let mut profiles = cfg.ai.profiles();
    assert_eq!(profiles.chat, profiles.translation);
    assert_eq!(profiles.chat.agy_effort, Some(Effort::High));
    profiles.translation.codex_effort = Some(Effort::XHigh);
    profiles.translation.agy_id = "gemini-4-hydrogen-low".into();
    profiles.translation.agy_effort = Some(Effort::Low);
    cfg.ai.set_profiles(profiles.clone());
    let mut expected = legacy;
    expected["profiles"] = json!({
        "chat": {"agy_id":"gemini-4-neon-high", "agy_effort":"high",
                 "codex_model":"pinned","codex_effort":null},
        "translation": {"agy_id":"gemini-4-hydrogen-low","agy_effort":"low",
                        "codex_model":"pinned","codex_effort":"xhigh"}
    });
    assert_eq!(serde_json::to_value(&cfg).unwrap()["ai"], expected);
    let reloaded: AppConfig = serde_json::from_value(json!({"ai":expected})).unwrap();
    assert_eq!(reloaded.ai.profiles(), profiles);
}

#[test]
fn same_catalog_has_distinct_chat_and_translation_tasks() {
    let models = parse_codex_catalog(
        br#"{"models":[
        {"slug":"gpt-6-luna","visibility":"list","supported_reasoning_levels":[{"effort":"low"}]},
        {"slug":"gpt-6.1-terra","visibility":"list","supported_reasoning_levels":[{"effort":"low"}]}
    ]}"#,
    );
    let setup = Setup {
        backend: "codex".into(),
        ..Default::default()
    };
    let task = Task::classify("hello", 0);
    let answer = chat::select("codex", task, &setup.profile, &models).unwrap();
    assert_eq!(answer.model.as_deref(), Some("gpt-6-luna"));
    let plan = prepare(request("deep", "hello"), &setup, &models).unwrap();
    assert_eq!(plan.selection.model.as_deref(), Some("gpt-6.1-terra"));
    assert_eq!(plan.selection.task, TranslationTask::PreciseTranslation);
    assert_eq!(
        plan.selection.translation_reason,
        Some(TranslationReason::Manual)
    );
    let value = serde_json::to_value(&plan.selection).unwrap();
    assert_eq!(
        value,
        json!({
            "provider":"codex","task":"PreciseTranslation","translation_reason":"Manual",
            "model":"gpt-6.1-terra","effort":"low","model_fixed":false,
            "effort_fixed":false,"input_limit":null
        })
    );
    assert_eq!(
        serde_json::from_value::<Selection>(value.clone()).unwrap(),
        plan.selection
    );
    assert!(serde_json::from_value::<chat::Selection>(value).is_err());
    assert!(serde_json::from_value::<Selection>(serde_json::to_value(&answer).unwrap()).is_err());
    assert!(
        Report::default()
            .details(&plan.selection, UiLanguage::En)
            .contains("Explicit translation mode")
    );
    assert_eq!(
        chat::select("google", task, &setup.profile, &[]),
        Err(ChoiceError::UnknownProvider)
    );
    let fast = prepare(request("fast", "hi"), &setup, &[]).unwrap();
    assert_eq!(fast.selection.label(), "Google");
    assert!(
        Report::default()
            .summary(&fast.selection, UiLanguage::En)
            .contains("Google")
    );
    assert_eq!(
        prepare(request("papago", "hi"), &setup, &[])
            .unwrap()
            .selection
            .label(),
        "Papago"
    );
}

#[test]
fn translation_retains_length_fidelity_and_consent_rules() {
    let models = parse_agy_models(
        "gemini-4-neon-low\tNeon (Low)\ngemini-4-neon-medium\tNeon (Medium)\ngemini-4-hydrogen-low\tHydrogen (Low)",
    );
    let mut setup = Setup {
        backend: "agy".into(),
        ..Default::default()
    };
    let short = prepare(request("auto", "fn main()"), &setup, &models).unwrap();
    assert_eq!(
        short.selection.model.as_deref(),
        Some("gemini-4-hydrogen-low")
    );
    assert_eq!(
        short.selection.translation_reason,
        Some(TranslationReason::Technical)
    );
    assert!(matches!(&short.changes[..], [Change::Auto(_)]));
    let long = prepare(request("auto", &"글".repeat(301)), &setup, &models).unwrap();
    assert_eq!(long.selection.model.as_deref(), Some("gemini-4-neon-low"));
    assert_eq!(
        long.selection.translation_reason,
        Some(TranslationReason::Long)
    );
    let deep = prepare(request("deep", "hi"), &setup, &models).unwrap();
    assert_eq!(
        deep.selection.model.as_deref(),
        Some("gemini-4-neon-medium")
    );
    let wiki = prepare(request("wiki", "hi"), &setup, &models).unwrap();
    assert_eq!(wiki.selection.task, TranslationTask::Wiki);
    assert_eq!(wiki.req.target_lang, "ko");
    setup.profile = ModelProfile::legacy("unavailable", None);
    let changed = prepare(request("deep", "hi"), &setup, &models).unwrap();
    assert!(matches!(
        &changed.changes[..],
        [Change::Profile {
            reason: ChoiceError::ModelUnavailable,
            ..
        }]
    ));
    assert!(changed.needs_review());
    assert_eq!(setup.profile.agy_id, "unavailable");
    assert_eq!(
        prepare(request("deep", "hi"), &setup, &[]),
        Err(Problem::Choice(ChoiceError::NoCatalog))
    );
}

#[test]
fn only_a_missing_managed_key_permits_cli_login() -> std::io::Result<()> {
    use neuzot_keyhub_client::credentials;
    use neuzot_shell_common::paths;
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};

    if !crate::in_temp_home(
        "model_policy::only_a_missing_managed_key_permits_cli_login",
        true,
    ) {
        return Ok(());
    }

    let file = paths::config_path("secrets.env");
    assert!(file.starts_with(std::env::current_dir()?));
    let original = b"export GEMINI_API_KEY='fixture-only'\nUNRELATED=ignored\n";
    fs::create_dir_all(file.parent().unwrap())?;
    fs::write(&file, original)?;

    assert_eq!(credentials::status(), credentials::Status::Inactive);
    let mut cmd = Command::new("stdbuf");
    cmd.args(["-oL", "-eL", "gemini"]);
    assert!(
        ShellCredentials
            .apply(&mut cmd, "gemini")
            .unwrap()
            .is_empty()
    );
    assert_eq!(cmd.get_envs().count(), 0);

    let mut expect_denied = || {
        assert!(matches!(
            ShellCredentials.apply(&mut cmd, "gemini"),
            Err(LlmError::Credentials)
        ));
        assert_eq!(cmd.get_envs().count(), 0);
    };
    let switching = paths::runtime_dir().join("neuzot-keyhub-switching");
    fs::write(&switching, "")?;
    expect_denied();
    fs::remove_file(switching)?;

    let personal = credentials::personal_dir()?;
    fs::create_dir_all(&personal)?;
    fs::set_permissions(&personal, fs::Permissions::from_mode(0o700))?;
    // An incomplete store must not be mistaken for an unconfigured one.
    assert_eq!(
        credentials::personal_status(),
        credentials::Status::Unavailable
    );
    expect_denied();

    let vault = personal.join("vault");
    fs::write(&vault, "fixture-only")?;
    fs::set_permissions(&vault, fs::Permissions::from_mode(0o600))?;
    // The private bus has no owner for this configured vault.
    assert_eq!(credentials::personal_status(), credentials::Status::Locked);
    expect_denied();

    fs::set_permissions(&personal, fs::Permissions::from_mode(0o755))?;
    assert_eq!(
        credentials::personal_status(),
        credentials::Status::Unavailable
    );
    expect_denied();
    assert_eq!(fs::read(file)?, original);
    Ok(())
}
