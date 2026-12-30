//! Exercise the public runner with local fixtures only. Never invoke a provider CLI.
use neuzot_llm::{
    CommandSpec, CredentialProvider, LlmError, NoCredentials, PromptInput, Report, StreamEvent,
    kill_group, kill_pid, prompt_input, run_stream,
};
use std::{
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    time::Duration,
};
use zeroize::Zeroizing;

const TIMEOUT: Duration = Duration::from_secs(5);

fn shell(script: &str) -> CommandSpec {
    CommandSpec {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        cwd: None,
        env: Vec::new(),
    }
}

fn start(
    spec: CommandSpec,
    provider: &'static str,
    credentials: impl CredentialProvider,
    input: PromptInput,
    limit: usize,
) -> (Arc<AtomicU32>, Receiver<StreamEvent>) {
    let pid = Arc::new(AtomicU32::new(0));
    let (tx, rx) = mpsc::channel();
    run_stream(
        spec,
        provider,
        credentials,
        pid.clone(),
        input,
        limit,
        move |event| {
            let _ = tx.send(event);
        },
    );
    (pid, rx)
}

fn finish(rx: Receiver<StreamEvent>) -> (String, String, Option<LlmError>, Report) {
    let mut out = String::new();
    let mut err = String::new();
    loop {
        match rx.recv_timeout(TIMEOUT).unwrap() {
            StreamEvent::Chunk(text) => out.push_str(&text),
            StreamEvent::Stderr(text) => err.push_str(&text),
            StreamEvent::Done { error, report } => return (out, err, error, report),
        }
    }
}

struct MockCredentials;

impl CredentialProvider for MockCredentials {
    fn apply(
        &self,
        cmd: &mut Command,
        provider: &str,
    ) -> Result<Vec<Zeroizing<Vec<u8>>>, LlmError> {
        if !matches!(provider, "gemini" | "agy" | "codex") {
            return Err(LlmError::Credentials);
        }
        let keys = ["fixture-alpha", "fixture-beta"];
        cmd.env_clear().env("FIRST", keys[0]).env("SECOND", keys[1]);
        Ok(keys
            .into_iter()
            .map(|s| Zeroizing::new(s.as_bytes().to_vec()))
            .collect())
    }
}

#[test]
fn decoded_deltas_and_report_labels_cannot_echo_credentials() {
    let spec = shell(
        r#"
        printf '{"event":"init","init":{"model":"%s","effort":"%s"}}\n' "$FIRST" "$SECOND"
        printf '%s\n' \
            '{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"fixture"}}' \
            '{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"\u002dalpha"}}' \
            '{"event":"result","result":{"status":"SUCCESS"}}'
    "#,
    );
    let (_, rx) = start(spec, "agy", MockCredentials, PromptInput::default(), 1024);
    let (out, _, error, report) = finish(rx);
    assert_eq!(error, None);
    assert_eq!(out, "[redacted]");
    assert_eq!(report.model.as_deref(), Some("[redacted]"));
    assert_eq!(report.effort.as_deref(), Some("[redacted]"));
}

#[test]
fn credentials_are_masked_across_reads_in_both_pipes_and_in_final_error() {
    let spec = shell(
        r#"
        printf 'out:%s' "${FIRST%-alpha}"
        printf 'err:%s' "${SECOND%-beta}" >&2
        read -r resume || exit 2
        printf '%s' "${FIRST#fixture}"
        printf '%s' "${SECOND#fixture}" >&2
        exit 1
    "#,
    );
    let (tx, stdin) = mpsc::channel();
    let mut input = PromptInput::default();
    input.stdin = Some(stdin);
    let (_, rx) = start(spec, "gemini", MockCredentials, input, 1024);
    // Acknowledge both prefixes before releasing the suffixes. This forces
    // separate reads without assuming a pipe buffer size or scheduler order.
    let (mut out, mut err) = (String::new(), String::new());
    while out.len() < 4 || err.len() < 4 {
        match rx.recv_timeout(TIMEOUT).unwrap() {
            StreamEvent::Chunk(text) => out.push_str(&text),
            StreamEvent::Stderr(text) => err.push_str(&text),
            StreamEvent::Done { .. } => panic!("provider exited before the handshake"),
        }
    }
    assert_eq!((out.as_str(), err.as_str()), ("out:", "err:"));
    tx.send("continue\n".into()).unwrap();
    drop(tx);
    let (out, err, error, _) = finish(rx);
    assert_eq!(out, "[redacted]");
    assert_eq!(err, "[redacted]");
    assert_eq!(error, Some(LlmError::Stderr("err:[redacted]".into())));
}

#[test]
fn credential_refusal_prevents_spawn() {
    let dir = tempfile::tempdir().unwrap();
    let mut spec = shell("echo started > marker");
    spec.cwd = Some(dir.path().into());
    let (pid, rx) = start(
        spec,
        "claude",
        MockCredentials,
        PromptInput::default(),
        1024,
    );
    let (_, _, error, report) = finish(rx);
    assert_eq!(error, Some(LlmError::Credentials));
    assert_eq!(report.retries, 0);
    assert_eq!(pid.load(Ordering::SeqCst), 0);
    assert!(!dir.path().join("marker").exists());
}

#[test]
fn raw_output_limit_counts_bytes_and_rejects_stderr_overflow() {
    for (script, expected) in [
        ("printf 한", None),
        ("printf 한a", Some(LlmError::OutputLimit)),
        ("printf ok; printf 한a >&2", Some(LlmError::OutputLimit)),
    ] {
        let (_, rx) = start(
            shell(script),
            "gemini",
            NoCredentials,
            PromptInput::default(),
            3,
        );
        let (out, _, error, report) = finish(rx);
        assert_eq!(error, expected);
        assert_eq!(report.retries, 0);
        if expected.is_none() {
            assert_eq!(out, "한");
        }
    }
}

#[test]
fn cancel_closes_the_entire_group_and_suppresses_stale_completion() {
    for (setup, cancel) in [
        ("", kill_pid as fn(&Arc<AtomicU32>)),
        ("trap '' TERM;", kill_group),
    ] {
        // A surviving descendant would keep the runner's output pipes open.
        let spec = shell(&format!("{setup} /usr/bin/sleep 10 & printf r; wait"));
        let (pid, rx) = start(spec, "gemini", NoCredentials, PromptInput::default(), 1024);
        assert!(matches!(rx.recv_timeout(TIMEOUT), Ok(StreamEvent::Chunk(s)) if s == "r"));
        cancel(&pid);
        assert_eq!(pid.load(Ordering::SeqCst), 0);
        assert!(matches!(
            rx.recv_timeout(TIMEOUT),
            Err(RecvTimeoutError::Disconnected)
        ));
    }
}

#[test]
fn agy_stream_emits_deltas_once_and_requires_a_single_successful_result() {
    let delta = r#"{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"text"}}"#;
    let result = r#"{"event":"result","result":{"status":"SUCCESS","response":"text"}}"#;
    for (tail, expected) in [
        (result.to_owned(), None),
        (String::new(), Some(LlmError::Incomplete)),
        ("{".into(), Some(LlmError::InvalidJson)),
        (format!("{result}\n{result}"), Some(LlmError::ExtraResult)),
    ] {
        let spec = shell(&format!("printf '%s\\n' '{delta}' '{tail}'"));
        let (_, rx) = start(spec, "agy", NoCredentials, PromptInput::default(), 1024);
        let (out, _, error, _) = finish(rx);
        assert_eq!(out, "text");
        assert_eq!(error, expected);
    }
}

#[test]
fn codex_stream_only_emits_assistant_messages_and_requires_completion() {
    let script = r#"printf '%s\n' \
        '{"type":"item.completed","item":{"type":"reasoning","text":"hidden"}}' \
        '{"type":"item.completed","item":{"type":"agent_message","text":"answer"}}'"#;
    for (last, expected) in [
        (
            r#"printf '{"type":"turn.completed","usage":{"input_tokens":11}}'"#,
            None,
        ),
        ("printf '{'", Some(LlmError::InvalidJson)),
        ("", Some(LlmError::Incomplete)),
    ] {
        let spec = shell(&format!("{script}\n{last}"));
        let (_, rx) = start(spec, "codex", NoCredentials, PromptInput::default(), 1024);
        let (out, _, error, report) = finish(rx);
        assert_eq!(out, "answer");
        assert_eq!(error, expected);
        if expected.is_none() {
            assert_eq!(report.input, Some(11));
        }
    }
}

#[test]
fn agy_split_prompt_requires_ack_and_hides_intermediate_turns() {
    let script = r#"
        [ "$(/usr/bin/wc -l)" -eq 2 ] || exit 2
        printf '%s\n' \
            '{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"hidden"}}' \
            '{"event":"result","result":{"status":"SUCCESS","response":"ACK"}}' \
            '{"event":"result","result":{"status":"SUCCESS","response":"answer"}}'
    "#;
    for (ack, expected) in [("ACK", None), ("unexpected", Some(LlmError::MissingAck))] {
        let input = prompt_input("agy", "a".repeat(180_001));
        let (_, rx) = start(
            shell(&script.replace("ACK", ack)),
            "agy",
            NoCredentials,
            input,
            1024,
        );
        let (out, _, error, report) = finish(rx);
        assert_eq!(error, expected);
        if expected.is_none() {
            assert_eq!(out, "answer");
            assert_eq!(report.turns, 2);
        } else {
            assert!(out.is_empty());
        }
    }
}

#[test]
fn json_login_challenges_only_reach_the_redacted_diagnostic_channel() {
    for (provider, frame) in [
        (
            "agy",
            r#"{"event":"result","result":{"status":"ERROR","error":"Login required: fixture\u002dalpha","response":"private"}}"#,
        ),
        (
            "codex",
            r#"{"type":"turn.failed","error":{"message":"Login required: fixture\u002dalpha"}}"#,
        ),
    ] {
        let spec = shell(&format!("printf '%s\\n' '{frame}'"));
        let (_, rx) = start(
            spec,
            provider,
            MockCredentials,
            PromptInput::default(),
            1024,
        );
        let (out, diagnostic, error, _) = finish(rx);
        assert!(out.is_empty());
        assert_eq!(diagnostic, "Login required: [redacted]");
        assert_eq!(error, Some(LlmError::TurnFailed));
    }
}

#[test]
fn failed_turn_takes_precedence_over_exit_and_unrelated_stderr() {
    for diagnostic in ["", "echo unrelated >&2"] {
        let script = format!(
            r#"printf '%s\n' '{{"type":"turn.failed"}}'
            {diagnostic}
            exit 1"#
        );
        let (_, rx) = start(
            shell(&script),
            "codex",
            NoCredentials,
            PromptInput::default(),
            1024,
        );
        let (out, _, error, report) = finish(rx);
        assert!(out.is_empty());
        assert_eq!(error, Some(LlmError::TurnFailed));
        assert_eq!(report.retries, 0);
    }
}
