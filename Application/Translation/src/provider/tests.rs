use super::*;
use neuzot_llm::Effort;
use neuzot_shell_common::translate_state::policy::TranslationTask;

fn request(mode: &str) -> TranslateRequest {
    TranslateRequest {
        mode: mode.into(),
        source_text: "original".into(),
        target_lang: "ko".into(),
        tone: "formal".into(),
        alt_mode: false,
        wiki_mode: false,
        wiki_context: String::new(),
        browser_context: None,
        glossary: vec![],
        cli_backend: "codex".into(),
    }
}

fn environment() -> TranslationEnv {
    TranslationEnv {
        llm: ProviderEnv::default(),
        papago_dir: "/fixture/papago".into(),
        node_bin: Some("/fixture/node".into()),
        has_trans: true,
    }
}

#[test]
fn codex_translation_uses_reviewed_parameters_and_supplies_the_prompt_once() {
    let req = request("deep");
    let mut env = environment();
    let mut selection = Selection::default_for("codex", TranslationTask::PreciseTranslation);
    selection.route.model = Some("reviewed".into());
    selection.route.effort = Some(Effort::Low);
    env.llm.select(&selection.route);
    let registry = TranslateProviderRegistry::default_registry();
    let provider = registry.resolve(&req.mode, &req.cli_backend);
    let command = provider.build_command(&req, &env).unwrap();
    let args = command.spec.args;
    assert!(args.windows(2).any(|w| w == ["--model", "reviewed"]));
    assert!(
        args.windows(2)
            .any(|w| w == ["-c", "model_reasoning_effort=\"low\""])
    );
    assert!(args.windows(2).any(|w| w == ["--sandbox", "read-only"]));
    assert!(!args.iter().any(|a| a.contains("original")));
    let input = command.input.stdin.unwrap();
    assert_eq!(input.recv().unwrap(), build_deep_translate_prompt(&req));
    assert!(input.recv().is_err());
}

#[test]
fn non_llm_providers_use_only_their_translation_parameters() {
    let registry = TranslateProviderRegistry::default_registry();
    let env = environment();
    let google = registry
        .resolve("fast", "codex")
        .build_command(&request("fast"), &env)
        .unwrap();
    assert_eq!(
        google.spec.args,
        ["-oL", "-eL", "trans", "-b", ":ko", "original"]
    );
    assert!(google.input.stdin.is_none());
    let papago = registry
        .resolve("papago", "codex")
        .build_command(&request("papago"), &env)
        .unwrap();
    assert_eq!(Some(papago.spec.program), env.node_bin);
    assert_eq!(papago.spec.cwd, Some(env.papago_dir));
    assert_eq!(papago.spec.args, ["./translate.js", "ko", "1", "original"]);
    assert!(papago.input.stdin.is_none());
}
