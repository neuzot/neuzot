//! No external CLI is on the subprocess PATH. Each stub records exactly what
//! crossed the process boundary, including EOF, instead of mocking a builder.
use calloop::channel::{self, Channel};
use neuzot_shell_common::{
    config::UiLanguage,
    services::{
        ai_backend::{
            self, AiEvent, CodexSandbox, MAX_TEXT_ATTACHMENT_BYTES as SIZE,
            context::{AiAttachment, AttachmentKind, ChatInput},
            execution::Report,
            policy::{self, Task},
        },
        process::kill_pid,
        translate_provider::{TranslateRequest, spawn_translate},
    },
    translate_state::routing::{self, Setup},
};
use std::{
    env, fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

#[test]
fn offline_provider_contracts() {
    if env::var_os("NEUZOT_FIXTURES").is_some() {
        let dir = env::current_dir().unwrap();
        assert_eq!(env::var_os("PATH").unwrap(), dir.as_os_str());
        assert_eq!(env::var_os("HOME").unwrap(), dir.as_os_str());
        run_fixtures(&dir);
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    symlink("/usr/bin/stdbuf", root.join("stdbuf")).unwrap();
    let status = Command::new(env::current_exe().unwrap())
        .args(["--exact", "offline_provider_contracts", "--nocapture"])
        .env_clear()
        .env("NEUZOT_FIXTURES", root)
        .env("PATH", root)
        .env("HOME", root)
        .env("XDG_RUNTIME_DIR", root)
        .current_dir(root)
        .status()
        .unwrap();
    assert!(status.success());
}

fn stub(root: &Path, name: &str, body: &str) {
    let file = root.join(name);
    let source = format!(
        "#!/bin/sh\nset -eu\ncd \"$NEUZOT_FIXTURES\"\nprintf '%s\\n' '{name}' >> calls\nprintf '%s\\n' \"$@\" > args\n{body}\n"
    );
    fs::write(&file, source).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
}

struct Outcome {
    text: String,
    err: Option<String>,
    ok: bool,
    report: Report,
}

fn next(rx: &Channel<AiEvent>) -> AiEvent {
    let start = Instant::now();
    loop {
        if let Ok(event) = rx.try_recv() {
            return event;
        }
        assert!(
            start.elapsed() < Duration::from_secs(6),
            "timeout reading stub"
        );
        thread::sleep(Duration::from_millis(3));
    }
}

fn collect(rx: &Channel<AiEvent>) -> Outcome {
    let mut text = String::new();
    loop {
        match next(rx) {
            AiEvent::ChatChunk { gen_id: 7, text: s }
            | AiEvent::TranslateChunk { gen_id: 7, text: s } => text.push_str(&s),
            AiEvent::ChatStderr { gen_id: 7, .. } => {}
            AiEvent::ChatDone {
                gen_id: 7,
                ok,
                err,
                report,
            }
            | AiEvent::TranslateDone {
                gen_id: 7,
                ok,
                err,
                report,
            } => {
                assert_eq!(ok, err.is_none());
                assert_eq!(report.retries, 0);
                if let Some(ms) = report.first_ms {
                    assert!(ms <= report.elapsed_ms);
                }
                return Outcome {
                    text,
                    ok,
                    err,
                    report,
                };
            }
            other => panic!("unexpected event {other:?}"),
        }
    }
}

fn models(provider: &str) -> Vec<ai_backend::AvailableModel> {
    match provider{
        "agy"=>ai_backend::parse_agy_models("gemini-4-neon-high\tNeon (High)\ngemini-4-neon-low\tNeon (Low)"),
        "codex"=>ai_backend::parse_codex_catalog(br#"{"models":[{"slug":"gpt-6.3-astra","visibility":"list","context_window":256000,"supported_reasoning_levels":[{"effort":"high"},{"effort":"low"}]}]}"#),
        _=>vec![],
    }
}

fn chat(provider: &str, pid: Arc<AtomicU32>) -> (String, Channel<AiEvent>) {
    let files: Vec<_> = (1..=4)
        .map(|i| {
            let mut content = "가".repeat((SIZE - 4) / 3);
            content.push_str(&format!("END{i}"));
            assert_eq!(content.len(), SIZE);
            AiAttachment {
                kind: AttachmentKind::FullText,
                label: format!("file{i}.rs"),
                content,
            }
        })
        .collect();
    let route = policy::select(
        provider,
        Task::Analysis,
        &Default::default(),
        &models(provider),
    )
    .unwrap();
    let prompt = ChatInput {
        request: "네 파일의 마지막 줄을 비교해 줘.",
        attachments: &files,
        references: &[],
        history: &[],
        selection: &route,
        language: UiLanguage::Ko,
    }
    .compose()
    .unwrap()
    .text;
    assert!(prompt.len() > 4 * SIZE);
    let (tx, rx) = channel::channel();
    let (_send, read) = mpsc::channel();
    ai_backend::spawn_chat(
        7,
        prompt.clone(),
        route,
        CodexSandbox::ReadOnly,
        pid,
        read,
        tx,
    );
    (prompt, rx)
}

fn request(provider: &str, mode: &str) -> TranslateRequest {
    TranslateRequest {
        source_text: "Hello {name}".into(),
        cli_backend: provider.into(),
        mode: mode.into(),
        target_lang: "ja".into(),
        tone: "default".into(),
        alt_mode: false,
        wiki_mode: false,
        wiki_context: "excluded".into(),
        browser_context: None,
        glossary: vec![("absent".into(), "unrelated".into())],
    }
}

fn translate(req: TranslateRequest) -> Outcome {
    let setup = Setup {
        backend: req.cli_backend.clone(),
        ..Default::default()
    };
    let plan = routing::prepare(req, &setup, &models(&setup.backend)).unwrap();
    assert!(plan.changes.is_empty());
    let (tx, rx) = channel::channel();
    spawn_translate(7, plan.req, plan.selection, Default::default(), tx);
    collect(&rx)
}

fn run_fixtures(root: &Path) {
    let read = |file: &str| fs::read_to_string(root.join(file)).unwrap();
    let calls = || read("calls").lines().count();
    for (i, provider) in ["agy", "codex", "gemini", "claude"]
        .iter()
        .copied()
        .enumerate()
    {
        let emit = match provider {
            "agy" => {
                r#"printf '%s\n' '{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"ACK"}}' '{"event":"result","result":{"status":"SUCCESS","response":"ACK\n","usage":{"input_tokens":50,"output_tokens":5,"cache_read_tokens":0}}}' '{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"완료"}}' '{"event":"result","result":{"status":"SUCCESS","response":"완료","usage":{"input_tokens":90,"output_tokens":7,"cache_read_tokens":7}}}'"#
            }
            "codex" => {
                r#"printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"완료"}}' '{"type":"turn.completed","usage":{"input_tokens":90,"output_tokens":2,"cached_input_tokens":7}}'"#
            }
            _ => "printf '완료'",
        };
        stub(root, provider, &format!("/bin/cat > stdin\n{emit}"));
        let (prompt, rx) = chat(provider, Default::default());
        let response = collect(&rx);
        assert!(response.ok, "{provider} {:?}", response.err);
        assert_eq!(response.text, "완료");
        assert_eq!(calls(), i + 1);
        let args = read("args");
        assert!(!args.contains("END1") && args.len() < 1024);
        let wire = read("stdin");
        if provider == "agy" {
            assert!(args.contains("--model\ngemini-4-neon-high"));
            assert!(args.contains("--input-format\nstream-json"));
            assert!(wire.ends_with('\n'));
            assert_eq!(wire.lines().count(), 2);
            let mut joined = String::new();
            for line in wire.lines() {
                let data: serde_json::Value = serde_json::from_str(line).unwrap();
                assert_eq!(data["event"], "user");
                let content = data["message"]["content"].as_str().unwrap();
                assert!(content.len() < 192_000);
                joined.push_str(content.split_once('\n').unwrap().1);
            }
            assert_eq!(joined, prompt);
            assert_eq!(response.report.turns, 2);
            assert_eq!(response.report.output, Some(7));
        } else {
            assert_eq!(wire, prompt);
        }
        if provider == "codex" {
            assert!(args.contains("--sandbox\nread-only"));
            assert!(args.contains("--model\ngpt-6.3-astra"));
            assert!(args.contains("model_reasoning_effort=\"high\""));
            assert!(args.contains("--ephemeral") && args.ends_with("-\n"));
        }
        if matches!(provider, "agy" | "codex") {
            assert_eq!(response.report.cache_read, Some(7));
            assert_eq!(response.report.input, Some(90));
        } else {
            assert!(response.report.input.is_none());
            assert!(!args.contains("--model"));
        }
        assert!(response.report.first_ms.is_some());
        assert!(response.report.model.is_none() && response.report.effort.is_none());
    }

    let before = calls();
    let fast = translate(request("codex", "fast"));
    assert!(!fast.ok);
    assert!(fast.err.unwrap().contains("trans"));
    assert_eq!(calls(), before, "no fallback when Google is missing");
    stub(root, "trans", "printf 'こんにちは'");
    let fast = translate(request("codex", "fast"));
    assert!(fast.ok);
    assert_eq!(fast.text, "こんにちは");
    assert_eq!(read("args"), "-b\n:ja\nHello {name}\n");
    assert!(read("calls").ends_with("trans\n"));
    let mut wiki = request("codex", "wiki");
    wiki.wiki_context = "Wayland".into();
    let reply = translate(wiki);
    assert!(reply.ok);
    let wire = read("stdin");
    assert!(wire.contains("Wiki") && wire.contains("Wayland") && !wire.contains("unrelated"));
    assert!(read("args").contains("model_reasoning_effort=\"low\""));
    let reply = translate(request("codex", "deep"));
    assert!(reply.ok);
    let wire = read("stdin");
    assert!(wire.contains("일본어") && !wire.contains("Wiki") && !wire.contains("excluded"));
    assert_eq!(calls(), before + 3);

    let before = calls();
    stub(
        root,
        "gemini",
        "/bin/cat >/dev/null\nprintf 'partial'\nprintf 'timeout' >&2\nexit 4",
    );
    let response = collect(&chat("gemini", Default::default()).1);
    assert!(!response.ok);
    assert_eq!(response.err.as_deref(), Some("timeout"));
    assert_eq!(response.text, "partial");
    assert_eq!(calls(), before + 1);
    stub(root, "claude", "exec 0<&-\nprintf 'OK'");
    let response = collect(&chat("claude", Default::default()).1);
    assert!(!response.ok, "a broken pipe must not appear successful");
    assert_eq!(calls(), before + 2);

    // Cancel a live request with a child still running, then reuse its PID
    // slot. No stale completion can clear the new owner or trigger a retry.
    stub(
        root,
        "agy",
        r#"/bin/cat >/dev/null
printf '%s\n' '{"event":"result","result":{"status":"SUCCESS","response":"ACK"}}'
printf '%s\n' '{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"received"}}'
/bin/sleep 2
printf 'late' > unexpected"#,
    );
    let pid = Arc::new(AtomicU32::new(0));
    let (_, rx) = chat("agy", pid.clone());
    assert!(matches!(next(&rx),AiEvent::ChatChunk{gen_id:7,text} if text=="received"));
    let child = pid.load(Ordering::SeqCst);
    assert!(child > 0 && child < (1 << 31));
    kill_pid(&pid);
    assert_eq!(pid.load(Ordering::SeqCst), 0);
    let replacement = collect(&chat("codex", pid.clone()).1);
    assert!(replacement.ok);
    for _ in 0..100 {
        if !Path::new(&format!("/proc/{child}")).exists() {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(!Path::new(&format!("/proc/{child}")).exists());
    assert!(!root.join("unexpected").exists());
    assert!(rx.try_recv().is_err());
    assert_eq!(calls(), before + 4);
    assert_eq!(pid.load(Ordering::SeqCst), 0);
}
