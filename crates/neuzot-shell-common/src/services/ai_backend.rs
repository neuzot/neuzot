use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, atomic::AtomicU32, mpsc};

use crate::services::process::{CommandSpec, ProviderEnv};

#[cfg(test)]
use crate::services::process::spawn_streaming_command_with_io;
mod catalog;
pub mod context;
pub mod execution;
pub mod policy;
mod wire;
pub use wire::{PromptInput, agy_turns, prompt_input, split_notice};
pub use catalog::{AiCatalog, installed_catalog};

pub const DEFAULT_BACKEND_ID: &str = "gemini";

pub const AI_BACKENDS: [(&str, &str); 4] = [
    ("gemini", "Gemini"),
    ("agy", "AGY"),
    ("claude", "Claude"),
    ("codex", "Codex"),
];

pub fn backend_display_name(id: &str) -> &'static str {
    AI_BACKENDS
        .iter()
        .find_map(|(backend_id, name)| (*backend_id == id).then_some(*name))
        .unwrap_or("Gemini")
}

/// UTF-8 텍스트/코드 첨부 파일 본문 최대 읽기 바이트 (64KB)
pub const MAX_TEXT_ATTACHMENT_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailableModel {
    pub input_limit: Option<usize>,
    pub name: String,
    pub variants: Vec<(Option<AiEffort>, String)>,
}

pub type AgyModel = AvailableModel;

impl AvailableModel {
    pub fn variant(&self, effort: Option<AiEffort>) -> Option<&str> {
        self.variants.iter().find(|(level, _)| *level == effort).map(|(_, id)| id.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AiEffort {
    Low,
    Medium,
    High,
    XHigh,
    Max,
    Ultra,
    Persistent,
}

impl AiEffort {
    pub const ALL: [AiEffort; 7] = [
        AiEffort::Low,
        AiEffort::Medium,
        AiEffort::High,
        AiEffort::XHigh,
        AiEffort::Max,
        AiEffort::Ultra,
        AiEffort::Persistent,
    ];

    pub fn parse(level: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.suffix() == level)
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::XHigh => "XHigh",
            Self::Max => "Max",
            Self::Ultra => "Ultra",
            Self::Persistent => "Persistent",
        }
    }

    pub const fn suffix(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
            Self::Max => "max",
            Self::Ultra => "ultra",
            Self::Persistent => "persistent",
        }
    }

    pub const fn is_high_tier(self) -> bool {
        !matches!(self, Self::Low | Self::Medium)
    }

}

/// Group only matching ID and display suffixes. Parentheses in names like
/// "Orchestrator (Argon)" are part of the name, not a reasoning level.
pub fn parse_agy_models(output: &str) -> Vec<AgyModel> {
    let mut groups: Vec<(String, AgyModel)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for line in output.lines() {
        let Some((id, label)) = line.trim().split_once('\t') else { continue };
        let label = label.trim();
        if id.is_empty() || !id.starts_with(|c: char| c.is_ascii_alphanumeric())
            || !id.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_./:".contains(&c))
            || label.is_empty() || label.chars().any(char::is_control) || !seen.insert(id)
        {
            continue;
        }
        let (base, name, effort) = AiEffort::ALL.iter().find_map(|&effort| {
            let base = id.strip_suffix(effort.suffix())?.strip_suffix('-')?;
            let name = label.strip_suffix(&format!(" ({})", effort.display_name()))?;
            Some((base, name, Some(effort)))
        }).unwrap_or((id, label, None));
        let existing = groups.iter_mut().find(|(key, m)| {
            key == base && m.name == name && effort.is_some() && m.variants[0].0.is_some()
        });
        if let Some((_, model)) = existing {
            model.variants.push((effort, id.into()));
        } else {
            groups.push((
                base.into(),
                AgyModel {
                    name: name.into(),
                    input_limit: None,
                    variants: vec![(effort, id.into())],
                },
            ));
        }
    }
    groups.into_iter().map(|(_, model)| model).collect()
}

pub fn agy_catalog(env: &ProviderEnv) -> Vec<AvailableModel> {
    Command::new("timeout")
        .args(["15s", "agy", "models"])
        .env("HOME", &env.agy_home)
        .envs(agy_rust_toolchain_env())
        .stdin(Stdio::null())
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| parse_agy_models(&String::from_utf8_lossy(&out.stdout)))
        .unwrap_or_default()
}

pub fn fetch_agy_models(tx: Sender<AiEvent>) {
    std::thread::spawn(move || {
        let models = agy_catalog(&ProviderEnv::from_system());
        let _ = tx.send(AiEvent::AgyModels(models));
    });
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChatMessage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub is_user: bool,
    pub content: String,
}

#[derive(Debug, Clone)]
pub enum AiEvent {
    AgyModels(Vec<AgyModel>),
    Catalog {
        request: u64,
        catalog: AiCatalog,
    },
    ChatChunk {
        gen_id: u64,
        text: String,
    },
    ChatStderr {
        gen_id: u64,
        text: String,
    },
    ChatDone {
        gen_id: u64,
        ok: bool,
        err: Option<String>,
        report: execution::Report,
    },
    FilePicked {
        gen_id: u64,
        path: PathBuf,
    },
    TranslateChunk {
        gen_id: u64,
        text: String,
    },
    TranslateDone {
        gen_id: u64,
        ok: bool,
        err: Option<String>,
        report: execution::Report,
    },
    PopupTarget {
        gen_id: u64,
        context: Option<Box<super::translate_provider::BrowserContext>>,
        result: Result<Option<(String, &'static str)>, String>,
    },
    ClipboardDone { request_id: u64, text: String },
}

/// Adapter trait encapsulating CLI invocation, environment isolation, and interactive OAuth
/// terminal launch for each AI backend (`gemini`, `agy`, `claude`, `codex`).
pub trait AiBackendAdapter: Send + Sync {
    fn id(&self) -> &'static str;
    fn build_chat_command(
        &self,
        full_prompt: &str,
        model_id: Option<&str>,
        env: &ProviderEnv,
    ) -> Result<CommandSpec, String>;
    fn build_auth_terminal_command(&self, env: &ProviderEnv) -> CommandSpec;
}

pub struct GeminiAdapter;

impl AiBackendAdapter for GeminiAdapter {
    fn id(&self) -> &'static str {
        "gemini"
    }

    fn build_chat_command(
        &self,
        full_prompt: &str,
        _model_id: Option<&str>,
        _env: &ProviderEnv,
    ) -> Result<CommandSpec, String> {
        Ok(CommandSpec {
            program: PathBuf::from("stdbuf"),
            args: vec![
                "-oL".into(),
                "-eL".into(),
                "gemini".into(),
                "-p".into(),
                prompt_arg(full_prompt),
            ],
            cwd: None,
            env: Vec::new(),
        })
    }

    fn build_auth_terminal_command(&self, _env: &ProviderEnv) -> CommandSpec {
        CommandSpec {
            program: PathBuf::from("kitty"),
            args: vec![
                "--title".into(),
                "Gemini OAuth Login".into(),
                "-e".into(),
                "gemini".into(),
            ],
            cwd: None,
            env: Vec::new(),
        }
    }
}

pub struct AgyAdapter;

fn agy_rust_toolchain_env() -> Vec<(String, String)> {
    let home = crate::paths::home_dir();
    let mut vars = Vec::new();
    if std::env::var_os("RUSTUP_HOME").is_none_or(|v| v.is_empty()) {
        vars.push((
            "RUSTUP_HOME".into(),
            home.join(".rustup").to_string_lossy().into_owned(),
        ));
    }
    if std::env::var_os("CARGO_HOME").is_none_or(|v| v.is_empty()) {
        vars.push((
            "CARGO_HOME".into(),
            home.join(".cargo").to_string_lossy().into_owned(),
        ));
    }
    vars
}

impl AiBackendAdapter for AgyAdapter {
    fn id(&self) -> &'static str {
        "agy"
    }

    fn build_chat_command(
        &self,
        full_prompt: &str,
        model_id: Option<&str>,
        env: &ProviderEnv,
    ) -> Result<CommandSpec, String> {
        let effective_model = model_id
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .unwrap_or(env.agy_model.as_str());
        let mut proc_env = vec![("HOME".into(), env.agy_home.to_string_lossy().into_owned())];
        proc_env.extend(agy_rust_toolchain_env());
        let mut args = ["-oL", "-eL", "agy"].map(String::from).to_vec();
        if !effective_model.is_empty() {
            args.extend(["--model".into(), effective_model.to_owned()]);
        }
        args.extend(["--output-format".into(), "stream-json".into()]);
        if pipe_prompt(full_prompt) {
            args.extend(["--input-format".into(), "stream-json".into()]);
        } else {
            args.extend(["-p".into(), full_prompt.into()]);
        }
        Ok(CommandSpec {
            program: "stdbuf".into(),
            args,
            cwd: None,
            env: proc_env,
        })
    }

    fn build_auth_terminal_command(&self, env: &ProviderEnv) -> CommandSpec {
        CommandSpec {
            program: PathBuf::from("kitty"),
            args: vec![
                "--title".into(),
                "AGY OAuth Login".into(),
                "-e".into(),
                "env".into(),
                format!("HOME={}", env.agy_home.display()),
                "agy".into(),
            ],
            cwd: None,
            env: agy_rust_toolchain_env(),
        }
    }
}

pub struct ClaudeAdapter;

impl AiBackendAdapter for ClaudeAdapter {
    fn id(&self) -> &'static str {
        "claude"
    }

    fn build_chat_command(
        &self,
        full_prompt: &str,
        _model_id: Option<&str>,
        _env: &ProviderEnv,
    ) -> Result<CommandSpec, String> {
        Ok(CommandSpec {
            program: PathBuf::from("stdbuf"),
            args: vec![
                "-oL".into(),
                "-eL".into(),
                "claude".into(),
                "-p".into(),
                prompt_arg(full_prompt),
            ],
            cwd: None,
            env: Vec::new(),
        })
    }

    fn build_auth_terminal_command(&self, _env: &ProviderEnv) -> CommandSpec {
        CommandSpec {
            program: PathBuf::from("kitty"),
            args: vec![
                "--title".into(),
                "Claude OAuth Login".into(),
                "-e".into(),
                "claude".into(),
            ],
            cwd: None,
            env: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum CodexSandbox {
    #[default]
    ReadOnly,
    WorkspaceWrite,
}

impl CodexSandbox {
    pub fn toggled(self) -> Self {
        match self {
            Self::ReadOnly => Self::WorkspaceWrite,
            Self::WorkspaceWrite => Self::ReadOnly,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::WorkspaceWrite => "workspace-write",
        }
    }
}

pub struct CodexAdapter(CodexSandbox);

pub fn parse_codex_catalog(cache: &[u8]) -> Vec<AvailableModel> {
    let mut result = Vec::new();
    let Ok(data) = serde_json::from_slice::<serde_json::Value>(cache) else {
        return result;
    };
    let Some(models) = data["models"].as_array() else {
        return result;
    };
    let mut seen = std::collections::HashSet::new();
    for model in models {
        let Some(id) = model["slug"].as_str() else {
            continue;
        };
        if model["visibility"] != "list"
            || !id.starts_with(|c: char| c.is_ascii_alphanumeric())
            || id.contains(char::is_whitespace)
            || id.contains(char::is_control)
            || !seen.insert(id)
        {
            continue;
        }
        let mut variants = Vec::new();
        if let Some(levels) = model["supported_reasoning_levels"].as_array() {
            for level in levels {
                if let Some(e) = level["effort"].as_str().and_then(AiEffort::parse) {
                    variants.push((Some(e), id.to_string()));
                }
            }
        }
        if variants.is_empty() {
            variants.push((None, id.to_string()));
        }
        let input_limit = model["context_window"]
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
            .filter(|v| *v > 0);
        result.push(AvailableModel {
            name: id.into(),
            variants,
            input_limit,
        });
    }
    result
}

fn codex_home() -> PathBuf {
    std::env::var_os("CODEX_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::paths::home_dir().join(".codex"))
}

pub fn codex_catalog() -> Vec<AvailableModel> {
    std::fs::read(codex_home().join("models_cache.json"))
        .map(|cache| parse_codex_catalog(&cache))
        .unwrap_or_default()
}

// A systemd user service may not inherit the interactive shell's fnm PATH.
fn codex_path_env() -> Vec<(String, String)> {
    if crate::services::process::command_exists("codex") {
        return Vec::new();
    }
    let bin = crate::paths::data_home().join("fnm/aliases/default/bin");
    if !bin.join("codex").is_file() {
        return Vec::new();
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::iter::once(bin).chain(std::env::split_paths(&path));
    std::env::join_paths(dirs)
        .ok()
        .and_then(|p| p.into_string().ok())
        .map(|value| vec![("PATH".into(), value)])
        .unwrap_or_default()
}

// Keep small interactive OAuth prompts working, but keep large requests well
// below Linux MAX_ARG_STRLEN. The command and pipe always use the same test.
pub fn pipe_prompt(prompt: &str) -> bool {
    prompt.len() >= 48 * 1024 || prompt.contains('\0')
}

fn prompt_arg(prompt: &str) -> String {
    if pipe_prompt(prompt) {
        "Follow the request supplied on standard input.".into()
    } else {
        prompt.to_owned()
    }
}

fn chat_input(backend: &str, prompt: String, interactive: mpsc::Receiver<String>) -> PromptInput {
    let mut input = prompt_input(backend, prompt);
    input.stdin.get_or_insert(interactive);
    input
}

impl AiBackendAdapter for CodexAdapter {
    fn id(&self) -> &'static str {
        "codex"
    }

    fn build_chat_command(
        &self,
        _full_prompt: &str,
        model_id: Option<&str>,
        env: &ProviderEnv,
    ) -> Result<CommandSpec, String> {
        let mut args = [
            "-oL",
            "-eL",
            "codex",
            "exec",
            "--skip-git-repo-check",
            "--sandbox",
            self.0.label(),
            "--ephemeral",
            "--json",
        ]
        .map(String::from)
        .to_vec();
        if let Some(id) = model_id.filter(|id| !id.is_empty()) {
            args.extend(["--model".into(), id.into()]);
        }
        if let Some(effort) = env.codex_effort {
            args.extend([
                "-c".to_string(),
                format!("model_reasoning_effort=\"{}\"", effort.suffix()),
            ]);
        }
        args.push("-".into());
        Ok(CommandSpec {
            program: PathBuf::from("stdbuf"),
            args,
            cwd: None,
            env: codex_path_env(),
        })
    }

    fn build_auth_terminal_command(&self, _env: &ProviderEnv) -> CommandSpec {
        CommandSpec {
            program: PathBuf::from("kitty"),
            args: vec![
                "--title".into(),
                "Codex OAuth Login".into(),
                "-e".into(),
                "codex".into(),
                "login".into(),
            ],
            cwd: None,
            env: codex_path_env(),
        }
    }
}

pub struct AiBackendRegistry {
    backends: Vec<Box<dyn AiBackendAdapter>>,
}

impl AiBackendRegistry {
    pub fn default_registry() -> Self {
        Self::with_sandbox(CodexSandbox::ReadOnly)
    }

    fn with_sandbox(sandbox: CodexSandbox) -> Self {
        Self {
            backends: vec![
                Box::new(GeminiAdapter),
                Box::new(AgyAdapter),
                Box::new(ClaudeAdapter),
                Box::new(CodexAdapter(sandbox)),
            ],
        }
    }

    pub fn resolve(&self, id: &str) -> &dyn AiBackendAdapter {
        self.backends
            .iter()
            .find(|b| b.id() == id)
            .unwrap_or(&self.backends[0])
            .as_ref()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.backends.iter().any(|b| b.id() == id)
    }
}

pub fn is_supported_backend(id: &str) -> bool {
    AiBackendRegistry::default_registry().contains(id)
}

pub fn auth_terminal_command(backend_id: &str, env: &ProviderEnv) -> CommandSpec {
    let registry = AiBackendRegistry::default_registry();
    registry.resolve(backend_id).build_auth_terminal_command(env)
}

pub fn spawn_auth_terminal(backend_id: &str) {
    let _ = try_spawn_auth_terminal(backend_id);
}

pub fn try_spawn_auth_terminal(backend_id: &str) -> std::io::Result<()> {
    if !is_supported_backend(backend_id) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let env = ProviderEnv::from_system();
    let spec = auth_terminal_command(backend_id, &env);
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args);
    if let Some(ref cwd) = spec.cwd {
        cmd.current_dir(cwd);
    }
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || { let _ = child.wait(); });
    Ok(())
}

pub fn build_chat_prompt(prompt: &str, history: &[ChatMessage], env_context: Option<&str>) -> String {
    let mut full_prompt = String::new();
    if let Some(ctx) = env_context {
        full_prompt.push_str(ctx);
    }
    let recent: Vec<&ChatMessage> = history
        .iter()
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if !recent.is_empty() {
        full_prompt.push_str("[이전 대화 맥락]\n");
        for m in recent {
            let role = if m.is_user { "User" } else { "Assistant" };
            full_prompt.push_str(&format!("{role}: {}\n", m.content));
        }
        full_prompt.push_str("\n[질문 / 지시사항]\n");
    }
    full_prompt.push_str(prompt);
    full_prompt
}

pub fn spawn_chat(
    gen_id: u64,
    full_prompt: String,
    selection: policy::Selection,
    sandbox: CodexSandbox,
    pid_slot: Arc<AtomicU32>,
    stdin_rx: mpsc::Receiver<String>,
    tx: Sender<AiEvent>,
) {
    let sink = execution::Sink::Chat(gen_id);
    let mut env = ProviderEnv::from_system();
    env.select(&selection);
    let registry = AiBackendRegistry::with_sandbox(sandbox);
    if !registry.contains(&selection.provider) {
        let _ = tx.send(sink.done(
            false,
            Some("Unsupported AI provider".into()),
            Default::default(),
        ));
        return;
    }
    let backend = registry.resolve(&selection.provider);
    match backend.build_chat_command(&full_prompt, selection.model.as_deref(), &env) {
        Ok(spec) => execution::run(
            sink,
            spec,
            backend.id(),
            env,
            pid_slot,
            chat_input(backend.id(), full_prompt, stdin_rx),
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

    fn test_env() -> ProviderEnv {
        ProviderEnv {
            secrets_path: None,
            agy_home: PathBuf::from("/tmp/agy-home"),
            agy_model: "test-model".into(),
            codex_model: None,
            codex_effort: None,
            papago_dir: PathBuf::from("/tmp/papago"),
            node_bin: Some(PathBuf::from("/usr/bin/node")),
            has_trans: true,
        }
    }

    #[test]
    fn agy_catalog_keeps_only_reported_ids_and_efforts() {
        let models = parse_agy_models(concat!(
            "Fetching available models...\n",
            "foo-medium\tFoo (Medium)\nfoo-low\tFoo (Low)\nfoo-medium\tFoo (Medium)\n",
            "foo-invalid id\tBad\n--flag\tBad\n",
            "orchestrator-argon\tOrchestrator (Argon)\n",
        ));
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].name, "Foo");
        assert_eq!(models[0].variants.len(), 2);
        assert_eq!(models[0].variant(Some(AiEffort::Low)), Some("foo-low"));
        assert_eq!(models[0].variant(Some(AiEffort::High)), None);
        assert_eq!(models[1].name, "Orchestrator (Argon)");
        assert_eq!(models[1].variant(None), Some("orchestrator-argon"));
        assert!(parse_agy_models("login required").is_empty());
    }

    #[test]
    fn codex_cache_only_lists_visible_models_in_order() {
        let cache = br#"{"models":[{"slug":"first","visibility":"list"},
            {"slug":"internal","visibility":"hide"},{"slug":"first","visibility":"list"},
            {"slug":"second","visibility":"list"}]}"#;
        assert_eq!(
            parse_codex_catalog(cache)
                .iter()
                .map(|m| m.name.as_str())
                .collect::<Vec<_>>(),
            ["first", "second"]
        );
        assert!(parse_codex_catalog(b"invalid").is_empty());
    }

    #[test]
    fn codex_stream_finishes_without_waiting_for_interactive_input() {
        use std::time::Duration;
        let (interactive, rx) = mpsc::channel();
        let prompt = "--help\n한글".repeat(12000);
        let input = chat_input("codex", prompt.clone(), rx);
        assert!(interactive.send("extra".into()).is_err());
        let (tx, result) = mpsc::channel();
        let output = tx.clone();
        spawn_streaming_command_with_io(
            CommandSpec {
                program: "cat".into(),
                args: vec![],
                cwd: None,
                env: vec![],
            },
            None, None, "test", Arc::new(AtomicU32::new(0)), input.stdin,
            move |chunk| { let _ = output.send(Some(chunk)); },
            None::<fn(String)>,
            move |ok, _| { if ok { let _ = tx.send(None); } },
        );
        let mut actual = String::new();
        while let Some(chunk) = result.recv_timeout(Duration::from_secs(3)).unwrap() {
            actual.push_str(&chunk);
        }
        assert_eq!(actual, prompt);
    }

    #[test]
    fn backend_registry_resolves_and_builds_chat_commands() {
        let reg = AiBackendRegistry::default_registry();
        let env = test_env();

        let gem = reg.resolve("gemini");
        assert_eq!(gem.id(), "gemini");
        let g_spec = gem.build_chat_command("hi", None, &env).unwrap();
        assert_eq!(g_spec.program, PathBuf::from("stdbuf"));
        assert_eq!(g_spec.args, vec!["-oL", "-eL", "gemini", "-p", "hi"]);
        assert!(g_spec.env.is_empty());

        let agy = reg.resolve("agy");
        assert_eq!(agy.id(), "agy");
        let a_default = agy.build_chat_command("hi", None, &env).unwrap();
        assert_eq!(
            a_default.args,
            vec![
                "-oL",
                "-eL",
                "agy",
                "--model",
                "test-model",
                "--output-format",
                "stream-json",
                "-p",
                "hi"
            ]
        );
        assert_eq!(
            a_default.env.first(),
            Some(&("HOME".into(), "/tmp/agy-home".into()))
        );
        if std::env::var_os("RUSTUP_HOME").is_none_or(|v| v.is_empty()) {
            let expected_rustup = crate::paths::home_dir()
                .join(".rustup")
                .to_string_lossy()
                .into_owned();
            assert!(
                a_default
                    .env
                    .contains(&("RUSTUP_HOME".into(), expected_rustup))
            );
        }
        if std::env::var_os("CARGO_HOME").is_none_or(|v| v.is_empty()) {
            let expected_cargo = crate::paths::home_dir()
                .join(".cargo")
                .to_string_lossy()
                .into_owned();
            assert!(
                a_default
                    .env
                    .contains(&("CARGO_HOME".into(), expected_cargo))
            );
        }

        let a_explicit = agy
            .build_chat_command("hi", Some("claude-opus-5-5-high"), &env)
            .unwrap();
        assert_eq!(
            a_explicit.args,
            vec![
                "-oL",
                "-eL",
                "agy",
                "--model",
                "claude-opus-5-5-high",
                "--output-format",
                "stream-json",
                "-p",
                "hi",
            ]
        );

        let claude = reg.resolve("claude");
        assert_eq!(claude.id(), "claude");
        let c_spec = claude.build_chat_command("hi", None, &env).unwrap();
        assert_eq!(c_spec.args, vec!["-oL", "-eL", "claude", "-p", "hi"]);

        let codex = reg.resolve("codex");
        assert_eq!(codex.id(), "codex");
        let write = AiBackendRegistry::with_sandbox(CodexSandbox::WorkspaceWrite);
        let selected = write.resolve("codex").build_chat_command("hi", Some("test-model"), &env).unwrap();
        assert!(selected.args.windows(2).any(|args| args == ["--sandbox", "workspace-write"]));
        assert!(selected.args.ends_with(&["--model".into(), "test-model".into(), "-".into()]));
        let x_spec = codex.build_chat_command("hi", None, &env).unwrap();
        assert_eq!(
            x_spec.args,
            vec![
                "-oL",
                "-eL",
                "codex",
                "exec",
                "--skip-git-repo-check",
                "--sandbox",
                "read-only",
                "--ephemeral",
                "--json",
                "-"
            ]
        );

        // Unknown falls back to default (gemini)
        assert_eq!(reg.resolve("unknown").id(), "gemini");
        assert!(is_supported_backend("claude"));
        assert!(is_supported_backend("codex"));
        assert!(!is_supported_backend("unknown"));
    }

    #[test]
    fn auth_terminal_command_isolates_agy_home_and_supports_all_backends() {
        let env = test_env();

        let agy_auth = auth_terminal_command("agy", &env);
        assert_eq!(agy_auth.program, PathBuf::from("kitty"));
        assert_eq!(
            agy_auth.args,
            vec![
                "--title",
                "AGY OAuth Login",
                "-e",
                "env",
                "HOME=/tmp/agy-home",
                "agy",
            ]
        );

        let gem_auth = auth_terminal_command("gemini", &env);
        assert_eq!(
            gem_auth.args,
            vec!["--title", "Gemini OAuth Login", "-e", "gemini"]
        );

        let claude_auth = auth_terminal_command("claude", &env);
        assert_eq!(
            claude_auth.args,
            vec!["--title", "Claude OAuth Login", "-e", "claude"]
        );

        let codex_auth = auth_terminal_command("codex", &env);
        assert_eq!(
            codex_auth.args,
            vec!["--title", "Codex OAuth Login", "-e", "codex", "login"]
        );
    }

    #[test]
    fn chat_prompt_keeps_last_six_messages_in_order() {
        let history: Vec<ChatMessage> = (0..8)
            .map(|i| ChatMessage {
                model: None,
                is_user: i % 2 == 0,
                content: format!("msg-{i}"),
            })
            .collect();
        let built = build_chat_prompt("now", &history, Some("[CTX]\n"));
        assert!(built.starts_with("[CTX]\n[이전 대화 맥락]\n"));
        assert!(!built.contains("msg-0"));
        assert!(!built.contains("msg-1"));
        assert!(built.contains("User: msg-2"));
        assert!(built.contains("Assistant: msg-7"));
        assert!(built.ends_with("[질문 / 지시사항]\nnow"));
    }

}
