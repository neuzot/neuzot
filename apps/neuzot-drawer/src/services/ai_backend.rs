use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, atomic::AtomicU32, mpsc};

use crate::services::process::{
    CommandSpec, ProviderEnv, kill_pid, spawn_streaming_command_with_io,
};
use crate::state::ai_state::AiAttachment;

pub const DEFAULT_BACKEND_ID: &str = "gemini";

/// UTF-8 텍스트/코드 첨부 파일 본문 최대 읽기 바이트 (64KB)
pub const MAX_TEXT_ATTACHMENT_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiModel {
    Neon40,
    Carbon40,
    Argon40,
    Hydrogen40,
    Flash38,
    Opus55,
    Sonnet55,
}

impl AiModel {
    pub const ALL: [AiModel; 7] = [
        AiModel::Neon40,
        AiModel::Carbon40,
        AiModel::Argon40,
        AiModel::Hydrogen40,
        AiModel::Flash38,
        AiModel::Opus55,
        AiModel::Sonnet55,
    ];

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Neon40 => "Neon 4.0",
            Self::Carbon40 => "Carbon 4.0",
            Self::Argon40 => "Argon 4.0",
            Self::Hydrogen40 => "Hydrogen 4.0",
            Self::Flash38 => "Flash 3.8",
            Self::Opus55 => "Opus 5.5",
            Self::Sonnet55 => "Sonnet 5.5",
        }
    }

    pub const fn supports_xhigh(self) -> bool {
        matches!(self, Self::Neon40 | Self::Hydrogen40)
    }

    pub const fn base_id(self) -> &'static str {
        match self {
            Self::Neon40 => "gemini-4-neon",
            Self::Carbon40 => "gemini-4-carbon",
            Self::Argon40 => "gemini-4-argon",
            Self::Hydrogen40 => "gemini-4-hydrogen",
            Self::Flash38 => "gemini-3.8-flash",
            Self::Opus55 => "claude-opus-5-5",
            Self::Sonnet55 => "claude-sonnet-5-5",
        }
    }

    #[cfg(test)]
    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|&m| m == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or(Self::Neon40)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiEffort {
    Low,
    Medium,
    High,
    XHigh,
}

impl AiEffort {
    pub const ALL: [AiEffort; 4] = [
        AiEffort::Low,
        AiEffort::Medium,
        AiEffort::High,
        AiEffort::XHigh,
    ];

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::XHigh => "XHigh",
        }
    }

    pub const fn suffix(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
        }
    }

    pub const fn is_high_tier(self) -> bool {
        matches!(self, Self::High | Self::XHigh)
    }

    #[cfg(test)]
    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|&e| e == self).unwrap_or(1);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or(Self::Medium)
    }
}

/// Resolves the exact `agy models` identifier for the selected `(model, effort)` pair.
/// Models that do not support `xhigh` automatically fall back to `high`.
pub fn resolve_agy_model_id(model: AiModel, effort: AiEffort) -> String {
    let effective_effort = match effort {
        AiEffort::XHigh if !model.supports_xhigh() => AiEffort::High,
        other => other,
    };
    format!("{}-{}", model.base_id(), effective_effort.suffix())
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChatMessage {
    pub is_user: bool,
    pub content: String,
}

#[derive(Debug, Clone)]
pub enum AiEvent {
    ChatChunk { gen_id: u64, text: String },
    ChatStderr { gen_id: u64, text: String },
    ChatDone { gen_id: u64, ok: bool, err: Option<String> },
    FilePicked { path: PathBuf },
    TranslateChunk { gen_id: u64, text: String },
    TranslateDone { gen_id: u64, ok: bool, err: Option<String> },
    CursorOcrDone { text: Option<String>, err: Option<String> },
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
                full_prompt.to_string(),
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
        Ok(CommandSpec {
            program: PathBuf::from("stdbuf"),
            args: vec![
                "-oL".into(),
                "-eL".into(),
                "agy".into(),
                "--model".into(),
                effective_model.to_string(),
                "-p".into(),
                full_prompt.to_string(),
            ],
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
                full_prompt.to_string(),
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

pub struct CodexAdapter;

impl AiBackendAdapter for CodexAdapter {
    fn id(&self) -> &'static str {
        "codex"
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
                "codex".into(),
                "exec".into(),
                full_prompt.to_string(),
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
                "Codex OAuth Login".into(),
                "-e".into(),
                "codex".into(),
            ],
            cwd: None,
            env: Vec::new(),
        }
    }
}

pub struct AiBackendRegistry {
    backends: Vec<Box<dyn AiBackendAdapter>>,
}

impl AiBackendRegistry {
    pub fn default_registry() -> Self {
        Self {
            backends: vec![
                Box::new(GeminiAdapter),
                Box::new(AgyAdapter),
                Box::new(ClaudeAdapter),
                Box::new(CodexAdapter),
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
    let _ = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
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

#[allow(clippy::too_many_arguments)]
pub fn spawn_chat(
    gen_id: u64,
    prompt: String,
    history: Vec<ChatMessage>,
    backend_id: String,
    model_id: Option<String>,
    pid_slot: Arc<AtomicU32>,
    stdin_rx: mpsc::Receiver<String>,
    tx: Sender<AiEvent>,
) {
    kill_pid(&pid_slot);

    let full_prompt = build_chat_prompt(&prompt, &history, None);
    let env = ProviderEnv::from_system();
    let registry = AiBackendRegistry::default_registry();
    let backend = registry.resolve(&backend_id);

    let spec = match backend.build_chat_command(&full_prompt, model_id.as_deref(), &env) {
        Ok(s) => s,
        Err(e) => {
            let _ = tx.send(AiEvent::ChatDone {
                gen_id,
                ok: false,
                err: Some(e),
            });
            return;
        }
    };

    let tx_chunk = tx.clone();
    let tx_err = tx.clone();
    spawn_streaming_command_with_io(
        spec,
        env.secrets_path,
        "CLI",
        pid_slot,
        Some(stdin_rx),
        move |text| {
            let _ = tx_chunk.send(AiEvent::ChatChunk { gen_id, text });
        },
        Some(move |text| {
            let _ = tx_err.send(AiEvent::ChatStderr { gen_id, text });
        }),
        move |ok, err| {
            let _ = tx.send(AiEvent::ChatDone { gen_id, ok, err });
        },
    );
}

/// Reads a selected file for AI prompt attachment:
/// - UTF-8 text/code files <= 64KB: stores full file text as attachment content.
/// - UTF-8 text/code files > 64KB: stores 64KB UTF-8-safe excerpt + full file path note.
/// - Binary / non-UTF-8 / image files: stores `[Attached file path: /path/to/file]`.
pub fn load_file_attachment(path: &Path) -> Result<AiAttachment, String> {
    let label = path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("file")
        .to_string();

    let file = File::open(path).map_err(|e| format!("파일 열기 실패 ({label}): {e}"))?;
    let mut buf = Vec::new();
    file.take((MAX_TEXT_ATTACHMENT_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|e| format!("파일 읽기 실패 ({label}): {e}"))?;

    let truncated = buf.len() > MAX_TEXT_ATTACHMENT_BYTES;
    let slice = if truncated {
        &buf[..MAX_TEXT_ATTACHMENT_BYTES]
    } else {
        &buf[..]
    };

    let has_nul = slice.contains(&0);
    let utf8_text: Option<&str> = if has_nul {
        None
    } else {
        match std::str::from_utf8(slice) {
            Ok(s) => Some(s),
            Err(e) if truncated && e.error_len().is_none() => {
                std::str::from_utf8(&slice[..e.valid_up_to()]).ok()
            }
            Err(_) => None,
        }
    };

    let content = match utf8_text {
        Some(text) if !truncated => text.to_string(),
        Some(excerpt) => format!(
            "{excerpt}\n\n... [Truncated at 64KB — full file path: {}]",
            path.display()
        ),
        None => format!("[Attached file path: {}]", path.display()),
    };

    Ok(AiAttachment { label, content })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_env() -> ProviderEnv {
        ProviderEnv {
            secrets_path: None,
            agy_home: PathBuf::from("/tmp/agy-home"),
            agy_model: "test-model".into(),
            papago_dir: PathBuf::from("/tmp/papago"),
            node_bin: Some(PathBuf::from("/usr/bin/node")),
            has_trans: true,
        }
    }

    #[test]
    fn resolve_agy_model_id_maps_all_models_and_xhigh_fallback() {
        assert_eq!(
            resolve_agy_model_id(AiModel::Neon40, AiEffort::Low),
            "gemini-4-neon-low"
        );
        assert_eq!(
            resolve_agy_model_id(AiModel::Neon40, AiEffort::Medium),
            "gemini-4-neon-medium"
        );
        assert_eq!(
            resolve_agy_model_id(AiModel::Neon40, AiEffort::High),
            "gemini-4-neon-high"
        );
        assert_eq!(
            resolve_agy_model_id(AiModel::Neon40, AiEffort::XHigh),
            "gemini-4-neon-xhigh"
        );
        assert_eq!(
            resolve_agy_model_id(AiModel::Hydrogen40, AiEffort::XHigh),
            "gemini-4-hydrogen-xhigh"
        );

        // Models without xhigh automatically fall back to high
        assert_eq!(
            resolve_agy_model_id(AiModel::Carbon40, AiEffort::XHigh),
            "gemini-4-carbon-high"
        );
        assert_eq!(
            resolve_agy_model_id(AiModel::Argon40, AiEffort::XHigh),
            "gemini-4-argon-high"
        );
        assert_eq!(
            resolve_agy_model_id(AiModel::Flash38, AiEffort::XHigh),
            "gemini-3.8-flash-high"
        );
        assert_eq!(
            resolve_agy_model_id(AiModel::Opus55, AiEffort::XHigh),
            "claude-opus-5-5-high"
        );
        assert_eq!(
            resolve_agy_model_id(AiModel::Sonnet55, AiEffort::XHigh),
            "claude-sonnet-5-5-high"
        );
        assert_eq!(
            resolve_agy_model_id(AiModel::Opus55, AiEffort::Medium),
            "claude-opus-5-5-medium"
        );
        assert_eq!(
            resolve_agy_model_id(AiModel::Sonnet55, AiEffort::Low),
            "claude-sonnet-5-5-low"
        );
    }

    #[test]
    fn model_and_effort_cycle_wrap_around() {
        let mut m = AiModel::Neon40;
        for expected in [
            AiModel::Carbon40,
            AiModel::Argon40,
            AiModel::Hydrogen40,
            AiModel::Flash38,
            AiModel::Opus55,
            AiModel::Sonnet55,
            AiModel::Neon40,
        ] {
            m = m.next();
            assert_eq!(m, expected);
        }

        let mut e = AiEffort::Low;
        for expected in [
            AiEffort::Medium,
            AiEffort::High,
            AiEffort::XHigh,
            AiEffort::Low,
        ] {
            e = e.next();
            assert_eq!(e, expected);
        }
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
            vec!["-oL", "-eL", "agy", "--model", "test-model", "-p", "hi"]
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
        let x_spec = codex.build_chat_command("hi", None, &env).unwrap();
        assert_eq!(x_spec.args, vec!["-oL", "-eL", "codex", "exec", "hi"]);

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
            vec!["--title", "Codex OAuth Login", "-e", "codex"]
        );
    }

    #[test]
    fn chat_prompt_keeps_last_six_messages_in_order() {
        let history: Vec<ChatMessage> = (0..8)
            .map(|i| ChatMessage {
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

    #[test]
    fn load_file_attachment_handles_small_text_large_utf8_and_binary() {
        let dir = std::env::temp_dir().join(format!(
            "rice-shell-att-test-{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);

        // 1) UTF-8 text file <= 64KB
        let small_path = dir.join("hello.rs");
        std::fs::write(&small_path, "fn main() {\n    println!(\"안녕\");\n}\n").unwrap();
        let small = load_file_attachment(&small_path).unwrap();
        assert_eq!(small.label, "hello.rs");
        assert!(small.content.contains("println!(\"안녕\")"));
        assert!(!small.content.contains("Truncated"));

        // 2) UTF-8 text file > 64KB with multibyte Korean boundary
        let large_path = dir.join("large_korean.txt");
        let large_text = "가나다라마바사\n".repeat(4000); // > 80KB
        assert!(large_text.len() > MAX_TEXT_ATTACHMENT_BYTES);
        std::fs::write(&large_path, &large_text).unwrap();
        let large = load_file_attachment(&large_path).unwrap();
        assert_eq!(large.label, "large_korean.txt");
        assert!(large.content.starts_with("가나다라마바사"));
        assert!(large.content.contains("Truncated at 64KB"));
        assert!(large.content.contains(&large_path.display().to_string()));

        // 3) Binary / image file
        let bin_path = dir.join("shot.png");
        std::fs::write(&bin_path, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0xFF])
            .unwrap();
        let bin = load_file_attachment(&bin_path).unwrap();
        assert_eq!(bin.label, "shot.png");
        assert_eq!(
            bin.content,
            format!("[Attached file path: {}]", bin_path.display())
        );

        // 4) Prompt expansion includes attached content cleanly
        let mut ai = crate::state::ai_state::AiState::new("agy".into());
        assert!(ai.push_attachment(small));
        let expanded = ai.expand_prompt("코드 리뷰해줘");
        assert!(expanded.starts_with("코드 리뷰해줘\n\n[Attached: hello.rs]\n"));
        assert!(expanded.contains("fn main()"));
        assert!(ai.attachments.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
