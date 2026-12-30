use super::*;
use crate::{agy_turns, prompt_input};

#[test]
fn registry_ids_match_the_cli_and_auth_commands() {
    let registry = Registry::default_registry();
    assert_eq!(registry.backends.len(), AI_BACKENDS.len());
    for (id, name) in AI_BACKENDS {
        let provider = registry.resolve(id).unwrap();
        assert_eq!(provider.id(), id);
        assert_eq!(backend_display_name(id), name);
        let env = ProviderEnv::default();
        let spec = provider.build_command("test", &env);
        assert_eq!(spec.program, PathBuf::from("stdbuf"));
        assert_eq!(spec.args[..3], ["-oL", "-eL", id]);
        let auth = provider.build_auth_terminal_command(&env);
        assert_eq!(auth.program, PathBuf::from("kitty"));
        assert!(auth.args.iter().any(|arg| arg == id));
    }
    assert!(!is_supported_backend("missing"));
    assert!(registry.resolve("missing").is_none());
}

#[test]
fn prompt_transport_and_command_agree_for_short_large_and_nul_input() {
    let registry = Registry::default_registry();
    for (provider, _) in AI_BACKENDS {
        for prompt in ["hello".into(), "a".repeat(180_001), "x\0y".into()] {
            let spec = registry
                .resolve(provider)
                .unwrap()
                .build_command(&prompt, &ProviderEnv::default());
            let turns = agy_turns(provider, &prompt);
            let expected = provider == "codex" || pipe_prompt(&prompt);
            assert_eq!(!spec.args.contains(&prompt), expected);
            assert_eq!(
                spec.args.iter().any(|arg| arg == "--input-format"),
                provider == "agy" && expected
            );
            let input = prompt_input(provider, prompt);
            assert_eq!(input.context_turns + 1, turns);
            assert_eq!(input.stdin.is_some(), expected);
        }
    }
}

#[test]
fn codex_requires_an_explicit_sandbox_change_and_uses_the_selected_profile() {
    let mut env = ProviderEnv::default();
    let mut selected = Selection::default_for("codex", ());
    selected.model = Some("fixture-model".into());
    selected.effort = Some(Effort::Medium);
    env.select(&selected);
    for (registry, sandbox) in [
        (Registry::default_registry(), "read-only"),
        (
            Registry::with_sandbox(CodexSandbox::WorkspaceWrite),
            "workspace-write",
        ),
    ] {
        let spec = registry
            .resolve("codex")
            .unwrap()
            .build_command("not an argument", &env);
        assert!(
            spec.args
                .windows(2)
                .any(|pair| pair == ["--sandbox", sandbox])
        );
        assert!(
            spec.args
                .windows(2)
                .any(|pair| pair == ["--model", "fixture-model"])
        );
        assert!(
            spec.args
                .windows(2)
                .any(|pair| pair == ["-c", "model_reasoning_effort=\"medium\""])
        );
        assert_eq!(spec.args.last().unwrap(), "-");
    }
}
