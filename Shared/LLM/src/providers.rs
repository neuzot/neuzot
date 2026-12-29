use crate::{CommandSpec, Effort, Selection, pipe_prompt};
use std::path::PathBuf;

/// Host paths and selected parameters. Credentials are applied only at spawn.
#[derive(Debug, Clone, Default)]
pub struct ProviderEnv {
    pub home: PathBuf,
    pub agy_home: PathBuf,
    pub codex_path: Option<String>,
    pub model: Option<String>,
    pub effort: Option<Effort>,
}

impl ProviderEnv {
    pub fn select<T>(&mut self, selection: &Selection<T>) {
        self.model.clone_from(&selection.model);
        self.effort = selection.effort;
    }

    fn codex_env(&self) -> Vec<(String, String)> {
        self.codex_path
            .iter()
            .map(|path| ("PATH".into(), path.clone()))
            .collect()
    }
}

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

/// Adapter trait encapsulating CLI invocation, environment isolation, and interactive OAuth
/// terminal launch for each AI backend (`gemini`, `agy`, `claude`, `codex`).
pub trait LlmProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn build_command(&self, full_prompt: &str, env: &ProviderEnv) -> CommandSpec;
    fn build_auth_terminal_command(&self, env: &ProviderEnv) -> CommandSpec;
}

pub struct GeminiAdapter;

impl LlmProvider for GeminiAdapter {
    fn id(&self) -> &'static str {
        "gemini"
    }

    fn build_command(&self, full_prompt: &str, _env: &ProviderEnv) -> CommandSpec {
        CommandSpec {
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
        }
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

pub(crate) fn agy_rust_toolchain_env(env: &ProviderEnv) -> Vec<(String, String)> {
    let home = &env.home;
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

impl LlmProvider for AgyAdapter {
    fn id(&self) -> &'static str {
        "agy"
    }

    fn build_command(&self, full_prompt: &str, env: &ProviderEnv) -> CommandSpec {
        let effective_model = env
            .model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .unwrap_or_default();
        let mut proc_env = vec![("HOME".into(), env.agy_home.to_string_lossy().into_owned())];
        proc_env.extend(agy_rust_toolchain_env(env));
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
        CommandSpec {
            program: "stdbuf".into(),
            args,
            cwd: None,
            env: proc_env,
        }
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
            env: agy_rust_toolchain_env(env),
        }
    }
}

pub struct ClaudeAdapter;

impl LlmProvider for ClaudeAdapter {
    fn id(&self) -> &'static str {
        "claude"
    }

    fn build_command(&self, full_prompt: &str, _env: &ProviderEnv) -> CommandSpec {
        CommandSpec {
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
        }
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

fn prompt_arg(prompt: &str) -> String {
    if pipe_prompt(prompt) {
        "Follow the request supplied on standard input.".into()
    } else {
        prompt.to_owned()
    }
}

impl LlmProvider for CodexAdapter {
    fn id(&self) -> &'static str {
        "codex"
    }

    fn build_command(&self, _full_prompt: &str, env: &ProviderEnv) -> CommandSpec {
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
        if let Some(id) = env.model.as_deref().filter(|id| !id.is_empty()) {
            args.extend(["--model".into(), id.into()]);
        }
        if let Some(effort) = env.effort {
            args.extend([
                "-c".to_string(),
                format!("model_reasoning_effort=\"{}\"", effort.suffix()),
            ]);
        }
        args.push("-".into());
        CommandSpec {
            program: PathBuf::from("stdbuf"),
            args,
            cwd: None,
            env: env.codex_env(),
        }
    }

    fn build_auth_terminal_command(&self, env: &ProviderEnv) -> CommandSpec {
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
            env: env.codex_env(),
        }
    }
}

pub struct Registry {
    backends: Vec<Box<dyn LlmProvider>>,
}

impl Registry {
    pub fn default_registry() -> Self {
        Self::with_sandbox(CodexSandbox::ReadOnly)
    }

    pub fn with_sandbox(sandbox: CodexSandbox) -> Self {
        Self {
            backends: vec![
                Box::new(GeminiAdapter),
                Box::new(AgyAdapter),
                Box::new(ClaudeAdapter),
                Box::new(CodexAdapter(sandbox)),
            ],
        }
    }

    pub fn resolve(&self, id: &str) -> Option<&dyn LlmProvider> {
        self.backends.iter().find(|b| b.id() == id).map(Box::as_ref)
    }

    pub fn contains(&self, id: &str) -> bool {
        self.resolve(id).is_some()
    }
}

pub fn is_supported_backend(id: &str) -> bool {
    AI_BACKENDS.iter().any(|(provider, _)| id == *provider)
}

#[cfg(test)]
mod tests;
