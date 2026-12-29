use std::{path::PathBuf, sync::{Arc, atomic::AtomicU32, mpsc::SyncSender}};
use neuzot_shell_common::{
    config::UiLanguage,
    services::{
        ai_backend::{
            AI_BACKENDS, AiBackendRegistry, AiEvent, DEFAULT_BACKEND_ID, PromptInput,
            execution, policy::Selection, prompt_input,
        },
        process::{CommandSpec, ProviderEnv},
    },
};
use neuzot_translation::{TranslateRequest, build_deep_translate_prompt};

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
            return Err(UiLanguage::current()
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
            _ => DEFAULT_BACKEND_ID,
        };
        self.providers
            .iter()
            .find(|p| p.id() == target_id)
            .expect("all supported translation providers are registered")
            .as_ref()
    }
}

pub(crate) fn start(
    req: &TranslateRequest,
    selection: &Selection,
    pid: Arc<AtomicU32>,
    tx: SyncSender<AiEvent>,
    bus: &zbus::Connection,
) -> Result<(), String> {
    let mut env = ProviderEnv::from_system();
    let registry = TranslateProviderRegistry::default_registry();
    let provider = registry.resolve(&req.mode, &req.cli_backend, env.has_trans);
    if provider.id() != selection.provider
        || !matches!(req.mode.as_str(), "fast" | "papago" | "deep" | "wiki")
        || (matches!(req.mode.as_str(), "deep" | "wiki") && provider.id() != req.cli_backend)
    {
        return Err("Translation provider changed".into());
    }
    env.select(selection);
    let command = provider.build_command(req, &env)?;
    // Command discovery may block. Revalidate after it, before dispatch.
    crate::verify(bus).map_err(|_| "Translation service owner changed".to_string())?;
    execution::run_translation(command.spec, provider.id(), env, pid, command.input, tx);
    Ok(())
}

#[cfg(test)]
mod tests;
