use super::*;

fn test_env(has_trans: bool, node_bin: Option<PathBuf>) -> ProviderEnv {
    ProviderEnv {
        secrets_path: None,
        agy_home: PathBuf::from("/tmp/agy-home"),
        agy_model: "m1".into(),
        codex_model: Some("codex-test".into()),
        codex_effort: None,
        papago_dir: PathBuf::from("/tmp/papago"),
        node_bin,
        has_trans,
    }
}

#[test]
fn provider_registry_routes_and_handles_missing_node() {
    let reg = TranslateProviderRegistry::default_registry();
    assert_eq!(reg.resolve("fast", "gemini", true).id(), "google");
    assert_eq!(reg.resolve("fast", "agy", false).id(), "google");
    assert_eq!(reg.resolve("papago", "gemini", true).id(), "papago");
    assert_eq!(reg.resolve("deep", "gemini", true).id(), "gemini");

    let req = TranslateRequest {
        source_text: "hello".into(),
        mode: "papago".into(),
        target_lang: "ko".into(),
        tone: "formal".into(),
        alt_mode: false,
        wiki_mode: false,
        browser_context: None,
        wiki_context: String::new(),
        glossary: vec![],
        cli_backend: "gemini".into(),
    };
    let p = reg.resolve("papago", "gemini", true);
    assert!(p.build_command(&req, &test_env(true, None)).is_err());
    let ok_spec = p
        .build_command(&req, &test_env(true, Some(PathBuf::from("/usr/bin/node"))))
        .unwrap();
    assert_eq!(
        ok_spec.spec.args,
        vec!["./translate.js", "ko", "1", "hello"]
    );
    assert_eq!(ok_spec.spec.cwd, Some(PathBuf::from("/tmp/papago")));
}

#[test]
fn all_deep_backends_use_their_own_adapter_and_model() {
    let registry = TranslateProviderRegistry::default_registry();
    let mut env = test_env(true, None);
    let mut req = TranslateRequest {
        source_text: "이 문장을 번역해 주세요".into(),
        mode: "deep".into(),
        target_lang: "en".into(),
        tone: "default".into(),
        alt_mode: false,
        wiki_mode: true,
        browser_context: None,
        wiki_context: String::new(),
        glossary: vec![],
        cli_backend: String::new(),
    };
    for (id, _) in AI_BACKENDS {
        req.cli_backend = id.into();
        let provider = registry.resolve("deep", id, true);
        assert_eq!(provider.id(), id);
        assert_eq!(registry.resolve("fast", id, false).id(), "google");
        assert_eq!(registry.resolve("fast", id, true).id(), "google");
        assert_eq!(registry.resolve("papago", id, true).id(), "papago");
        let command = provider.build_command(&req, &env).unwrap();
        let args = command.spec.args;
        assert_eq!(args[2], id);
        let model = args
            .windows(2)
            .find(|a| a[0] == "--model")
            .map(|a| a[1].as_str());
        assert_eq!(model, env.translation_model(id));
        let prompt = build_deep_translate_prompt(&req);
        if id == "codex" {
            assert_eq!(model, Some("codex-test"));
            assert_eq!(args.last().unwrap(), "-");
            assert!(args.windows(2).any(|a| a == ["--sandbox", "read-only"]));
            assert!(args.iter().all(|arg| !arg.contains(&req.source_text)));
            let input = command.input.stdin.unwrap();
            assert_eq!(input.try_recv().unwrap(), prompt);
            assert_eq!(
                input.try_recv(),
                Err(std::sync::mpsc::TryRecvError::Disconnected)
            );
        } else {
            assert!(command.input.stdin.is_none());
            assert_eq!(args.last().unwrap(), &prompt);
        }
    }
    env.codex_model = Some("  ".into());
    req.cli_backend = "codex".into();
    let command = registry
        .resolve("deep", "codex", true)
        .build_command(&req, &env)
        .unwrap();
    assert!(env.translation_model("codex").is_none());
    assert!(!command.spec.args.iter().any(|arg| arg == "--model"));
}

#[test]
fn only_wiki_receives_bounded_browser_context() {
    let mut content = serde_json::json!({"source":"browser","metadata":{
        "role":"code","language":"en","code_language":"rust",
        "url":"https://example.invalid/private","bounds":{"x":77},
        "context":{"before":"git https://private.invalid/\n","after":"한".repeat(180)}
    }});
    let context = BrowserContext::from_content(&content).unwrap();
    assert_eq!(context.after.chars().count(), 120);
    assert_eq!(context.before, "git");
    let req = TranslateRequest {
        source_text: "commit".into(),
        mode: "deep".into(),
        target_lang: "ko".into(),
        tone: "default".into(),
        alt_mode: false,
        wiki_mode: true,
        wiki_context: "개발".into(),
        browser_context: Some(context),
        glossary: vec![],
        cli_backend: "agy".into(),
    };
    let prompt = build_deep_translate_prompt(&req);
    assert!(prompt.contains("개발") && prompt.contains("rust") && prompt.contains("git"));
    assert!(
        prompt.ends_with(r#""commit""#)
            && !prompt.contains("private")
            && !prompt.contains("bounds")
    );
    let env = test_env(true, Some("node".into()));
    for provider in [
        &GoogleTranslateProvider as &dyn TranslateProvider,
        &PapagoTranslateProvider,
    ] {
        let args = provider.build_command(&req, &env).unwrap().spec.args;
        assert_eq!(args.last().unwrap(), "commit");
        assert!(!args.join(" ").contains("git"));
    }
    content["source"] = "atspi".into();
    assert!(BrowserContext::from_content(&content).is_none());
}
