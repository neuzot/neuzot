use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::path::PathBuf;
use std::sync::{Arc, atomic::AtomicU32};

use super::ai_backend::{
    execution::{self, Sink},
    policy::Selection,
};
use crate::services::ai_backend::{
    AI_BACKENDS, AiBackendRegistry, AiEvent, PromptInput, prompt_input,
};
use crate::services::process::{CommandSpec, ProviderEnv};

pub use neuzot_translation::{BrowserContext, TranslateRequest};
use neuzot_translation::build_deep_translate_prompt;

/// Keep stdin paired with the prepared command. Codex takes its prompt
/// through the pipe and requires EOF before generating a response.
pub struct TranslationCommand {
    pub spec: CommandSpec,
    pub input: PromptInput,
}

impl From<CommandSpec> for TranslationCommand {
    fn from(spec: CommandSpec) -> Self {
        Self {
            spec,
            input: PromptInput::default(),
        }
    }
}

/// Strategy trait for pluggable translation providers.
pub trait TranslateProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn build_command(
        &self,
        req: &TranslateRequest,
        env: &ProviderEnv,
    ) -> Result<TranslationCommand, String>;
}

pub struct GoogleTranslateProvider;

impl TranslateProvider for GoogleTranslateProvider {
    fn id(&self) -> &'static str {
        "google"
    }

    fn build_command(
        &self,
        req: &TranslateRequest,
        env: &ProviderEnv,
    ) -> Result<TranslationCommand, String> {
        if !env.has_trans {
            return Err(crate::config::UiLanguage::current()
                .pick(
                    "Google 번역 도구(trans)를 찾을 수 없습니다.",
                    "Google translation tool (trans) not found.",
                )
                .into());
        }
        Ok(CommandSpec {
            program: PathBuf::from("stdbuf"),
            args: vec![
                "-oL".into(),
                "-eL".into(),
                "trans".into(),
                "-b".into(),
                format!(":{}", req.target_lang),
                req.source_text.clone(),
            ],
            cwd: None,
            env: Vec::new(),
        }
        .into())
    }
}

pub struct PapagoTranslateProvider;

impl TranslateProvider for PapagoTranslateProvider {
    fn id(&self) -> &'static str {
        "papago"
    }

    fn build_command(
        &self,
        req: &TranslateRequest,
        env: &ProviderEnv,
    ) -> Result<TranslationCommand, String> {
        let Some(ref node_bin) = env.node_bin else {
            return Err("node binary not found".to_string());
        };
        let honorific_flag = if req.tone == "formal" { "1" } else { "0" };
        Ok(CommandSpec {
            program: node_bin.clone(),
            args: vec![
                "./translate.js".into(),
                req.target_lang.clone(),
                honorific_flag.into(),
                req.source_text.clone(),
            ],
            cwd: Some(env.papago_dir.clone()),
            env: Vec::new(),
        }
        .into())
    }
}

struct AiTranslateProvider(&'static str);

impl TranslateProvider for AiTranslateProvider {
    fn id(&self) -> &'static str {
        self.0
    }

    fn build_command(
        &self,
        req: &TranslateRequest,
        env: &ProviderEnv,
    ) -> Result<TranslationCommand, String> {
        let prompt = build_deep_translate_prompt(req);
        let registry = AiBackendRegistry::default_registry();
        let backend = registry.resolve(self.id());
        let spec = backend.build_chat_command(&prompt, env.translation_model(self.id()), env)?;
        Ok(TranslationCommand {
            spec,
            input: prompt_input(backend.id(), prompt),
        })
    }
}

pub struct TranslateProviderRegistry {
    providers: Vec<Box<dyn TranslateProvider>>,
}

impl TranslateProviderRegistry {
    pub fn default_registry() -> Self {
        let mut providers: Vec<Box<dyn TranslateProvider>> = vec![
            Box::new(GoogleTranslateProvider),
            Box::new(PapagoTranslateProvider),
        ];
        for (id, _) in AI_BACKENDS {
            providers.push(Box::new(AiTranslateProvider(id)));
        }
        Self { providers }
    }

    pub fn resolve(
        &self,
        mode: &str,
        cli_backend: &str,
        _has_trans: bool,
    ) -> &dyn TranslateProvider {
        let target_id = match mode {
            "papago" => "papago",
            "fast" => "google",
            _ if AI_BACKENDS.iter().any(|(id, _)| *id == cli_backend) => cli_backend,
            _ => crate::services::ai_backend::DEFAULT_BACKEND_ID,
        };
        self.providers
            .iter()
            .find(|p| p.id() == target_id)
            .expect("all supported translation providers are registered")
            .as_ref()
    }
}

pub fn spawn_translate(
    gen_id: u64,
    req: TranslateRequest,
    selection: Selection,
    pid_slot: Arc<AtomicU32>,
    tx: Sender<AiEvent>,
) {
    let mut env = ProviderEnv::from_system();
    let registry = TranslateProviderRegistry::default_registry();
    let provider = registry.resolve(&req.mode, &req.cli_backend, env.has_trans);
    let sink = Sink::Translation(gen_id);
    if provider.id() != selection.provider
        || !matches!(req.mode.as_str(), "fast" | "papago" | "deep" | "wiki")
        || (matches!(req.mode.as_str(), "deep" | "wiki") && provider.id() != req.cli_backend)
    {
        let _ = tx.send(sink.done(
            false,
            Some("Translation provider changed".into()),
            Default::default(),
        ));
        return;
    }
    env.select(&selection);
    match provider.build_command(&req, &env) {
        Ok(command) => execution::run(
            sink,
            command.spec,
            provider.id(),
            env,
            pid_slot,
            command.input,
            tx,
        ),
        Err(e) => {
            let _ = tx.send(sink.done(false, Some(e), Default::default()));
        }
    }
}

#[cfg(test)]
mod tests {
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
}
