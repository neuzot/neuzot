use neuzot_shell_common::{config, keyhub, paths};
use std::{
    env, fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
    process::Command,
    thread,
    time::Duration,
};

#[test]
fn isolated_client_and_service() {
    if env::var_os("KEYHUB_TEST_CHILD").is_some() {
        assert_eq!(
            env::current_exe().unwrap(),
            paths::home_dir().join("client")
        );
        run_client();
        return;
    }
    let root = env::temp_dir().join(format!("neuzot-keyhub-test-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    let client = root.join("client");
    let exe = env::current_exe().unwrap();
    if fs::hard_link(&exe, &client).is_err() {
        fs::copy(exe, &client).unwrap();
    }
    symlink(
        env!("CARGO_BIN_EXE_neuzot-keyhub"),
        root.join("neuzot-keyhub"),
    )
    .unwrap();
    let result = Command::new(client)
        .arg("--exact")
        .arg("isolated_client_and_service")
        .env_clear()
        .env("KEYHUB_TEST_CHILD", "1")
        .env("HOME", &root)
        .env("PATH", &root)
        .env("XDG_RUNTIME_DIR", &root)
        .status();
    fs::remove_dir_all(root).unwrap();
    assert!(result.unwrap().success());
}

fn run_client() {
    let home = paths::home_dir();
    let cfg = config::config_path();
    fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    fs::write(
        &cfg,
        r#"{"cliBackend":"agy","agyModel":"gemini-4-neon-high","extra":37,"ai":{"codex_model":"test","future":{"keep":true}}}"#,
    )
    .unwrap();
    for id in ["agy", "codex", "kitty"] {
        let p = home.join(id);
        fs::write(&p, "#!/bin/sh\nprintf '%s' \"$*\" > \"$HOME/args\"").unwrap();
        fs::set_permissions(p, fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::write(home.join("claude"), "not executable").unwrap();
    let state = keyhub::snapshot();
    assert!(state.online);
    assert_eq!(state.chat, "agy");
    assert_eq!(state.translation, "agy");
    assert!(keyhub::login("claude").is_err());
    assert!(keyhub::set_chat("other").is_err());
    assert!(keyhub::set_translation("gemini").is_err());
    keyhub::set_chat("codex").unwrap();
    assert_eq!(keyhub::translation_backend(), "agy");
    assert_eq!(config::load_app_config().ai.backend, "codex");
    assert_eq!(
        config::load_app_config().ai.codex_model.as_deref(),
        Some("test")
    );
    let data: serde_json::Value = serde_json::from_slice(&fs::read(&cfg).unwrap()).unwrap();
    assert_eq!(data["extra"], 37);
    keyhub::set_translation("codex").unwrap();
    keyhub::set_chat("agy").unwrap();
    assert_eq!(keyhub::translation_backend(), "codex");
    check_translation();
    check_profile_updates();
    keyhub::login("codex").unwrap();
    for _ in 0..50 {
        if fs::read_to_string(home.join("args")).is_ok_and(|v| !v.is_empty()) {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        fs::read_to_string(home.join("args")).unwrap(),
        "--title Codex OAuth Login -e codex login"
    );
    fs::remove_file(home.join("kitty")).unwrap();
    assert!(keyhub::login("codex").is_err());
    fs::write(&cfg, "broken").unwrap();
    assert!(keyhub::set_chat("agy").is_err());
    assert_eq!(fs::read_to_string(cfg).unwrap(), "broken");
    fs::remove_file(home.join("neuzot-keyhub")).unwrap();
    fs::remove_file(keyhub::socket_path().unwrap()).unwrap();
    let state = keyhub::snapshot();
    assert!(!state.online);
    assert_eq!(state.translation, "codex");
}

fn check_translation() {
    use neuzot_shell_common::services::{
        ai_backend::{
            AiEvent, parse_codex_catalog,
            policy::{self, Task},
        },
        translate_provider::{TranslateRequest, spawn_translate},
    };
    let home = paths::home_dir();
    symlink("/usr/bin/stdbuf", home.join("stdbuf")).unwrap();
    fs::write(
        home.join("codex"),
        r#"#!/bin/sh
printf '%s' "$*" > "$HOME/options"
/bin/cat > "$HOME/prompt"
printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"모의 번역"}}' '{"type":"turn.completed","usage":{"input_tokens":11,"output_tokens":3}}'
"#,
    )
    .unwrap();
    let req = TranslateRequest {
        source_text: "example selection".into(),
        cli_backend: keyhub::translation_backend(),
        mode: "deep".into(),
        target_lang: "ko".into(),
        tone: "default".into(),
        alt_mode: false,
        wiki_mode: false,
        wiki_context: String::new(),
        browser_context: None,
        glossary: Vec::new(),
    };
    let (tx, rx) = calloop::channel::channel();
    let catalog = parse_codex_catalog(br#"{"models":[{"visibility":"list","slug":"test","supported_reasoning_levels":[{"effort":"low"}]}]}"#);
    let profile = config::load_app_config().ai.profiles().translation;
    let choice = policy::select("codex", Task::Translation, &profile, &catalog).unwrap();
    spawn_translate(42, req, choice, Default::default(), tx);
    let mut output = String::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        assert!(
            std::time::Instant::now() < deadline,
            "translation timed out"
        );
        match rx.try_recv() {
            Ok(AiEvent::TranslateChunk { gen_id: 42, text }) => output.push_str(&text),
            Ok(AiEvent::TranslateDone {
                gen_id: 42,
                ok,
                err,
                report,
            }) => {
                assert_eq!(report.input, Some(11));
                assert!(report.model.is_none());
                assert!(ok, "{err:?}");
                break;
            }
            Ok(_) => panic!("unexpected event"),
            Err(_) => thread::sleep(Duration::from_millis(5)),
        }
    }
    assert_eq!(output, "모의 번역");
    let args = fs::read_to_string(home.join("options")).unwrap();
    assert!(args.contains("--model test"));
    assert!(args.contains(r#"model_reasoning_effort="low""#));
    assert!(!args.contains("example selection"));
    assert!(
        fs::read_to_string(home.join("prompt"))
            .unwrap()
            .contains("example selection")
    );
}

fn check_profile_updates() {
    use neuzot_shell_common::{
        services::ai_backend::AiEffort,
        translate_state::routing::{Consent, Setup},
    };
    let before = config::load_app_config().ai.profiles();
    assert_eq!(before.chat, before.translation);
    assert_eq!(before.chat.agy_id, "gemini-4-neon-high");
    assert_eq!(before.chat.agy_effort, Some(AiEffort::High));
    let handles: Vec<_> = (0..2)
        .map(|i| {
            thread::spawn(move || {
                config::update_app_config(|cfg| {
                    let mut p = cfg.ai.profiles();
                    if i == 0 {
                        p.chat.codex_model = Some("manual".into());
                        p.chat.codex_effort = Some(AiEffort::XHigh);
                        p.chat.agy_id.clear();
                        p.chat.agy_effort = None;
                    } else {
                        p.translation.codex_model = None;
                        p.translation.codex_effort = Some(AiEffort::Medium);
                    }
                    cfg.ai.set_profiles(p);
                })
                .unwrap();
            })
        })
        .collect();
    for t in handles {
        t.join().unwrap();
    }
    let reloaded = config::load_app_config();
    let profiles = reloaded.ai.profiles();
    assert_eq!(reloaded.ai.codex_model.as_deref(), Some("manual"));
    assert_eq!(profiles.chat.codex_effort, Some(AiEffort::XHigh));
    assert_eq!(profiles.chat.agy_id, "");
    assert_eq!(profiles.translation.agy_id, "gemini-4-neon-high");
    assert_eq!(profiles.translation.codex_model, None);
    assert_eq!(profiles.translation.codex_effort, Some(AiEffort::Medium));
    let snapshot = Setup::load();
    assert_eq!(snapshot.profile, profiles.translation);
    assert_eq!(snapshot.backend, "codex");
    assert!(snapshot.consent.is_none());
    let pair = Consent::pair(&snapshot.backend, &snapshot.profile);
    pair.save().unwrap();
    assert_eq!(Setup::load().consent, Some(pair));
    let data: serde_json::Value =
        serde_json::from_slice(&fs::read(config::config_path()).unwrap()).unwrap();
    assert_eq!(data["extra"], 37);
    assert_eq!(data["ai"]["future"]["keep"], true);
}
