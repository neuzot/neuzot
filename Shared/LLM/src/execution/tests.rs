use super::*;

#[test]
fn agy_keeps_only_final_delta_and_latest_usage() {
    let mut decoder = Decoder::new("agy", 1);
    let wire = r#"{"event":"init","init":{"model":"first","effort":"high"}}
{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"hidden"}}
{"event":"result","result":{"status":"SUCCESS","response":"ACK","usage":{"input_tokens":11}}}
{"event":"step_update","step_update":{"step_type":"reasoning","text_delta":"private"}}
{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"완료"}}
{"event":"result","result":{"status":"SUCCESS","response":"duplicate","model":"second","usage":{"input_tokens":73,"thinking_tokens":4,"cache_read_tokens":6}}}"#;
    let mut answer = String::new();
    for c in wire.chars() {
        answer.extend(decoder.ingest(&c.to_string(), false));
    }
    answer.extend(decoder.ingest("", true));
    let (error, report) = decoder.finish(None, 0);
    assert_eq!(error, None);
    assert_eq!(answer, "완료");
    assert_eq!(report.model.as_deref(), Some("second"));
    assert_eq!(report.effort, None);
    assert_eq!(
        (
            report.turns,
            report.input,
            report.reasoning,
            report.cache_read
        ),
        (2, Some(73), Some(4), Some(6))
    );
}

#[test]
fn agy_duplicate_result_is_rejected_without_exposing_second_answer() {
    let mut decoder = Decoder::new("agy", 0);
    let answers = decoder.ingest(
        r#"{"event":"result","result":{"status":"SUCCESS","response":"first"}}
{"event":"result","result":{"status":"SUCCESS","response":"second"}}"#,
        true,
    );
    assert_eq!(answers, ["first"]);
    assert_eq!(decoder.finish(None, 0).0, Some(LlmError::ExtraResult));
}

#[test]
fn failed_turns_do_not_forward_raw_diagnostics() {
    for (provider, wire) in [
        (
            "agy",
            r#"{"event":"result","result":{"status":"ERROR","error":"private","response":"private"}}"#,
        ),
        (
            "codex",
            r#"{"type":"turn.failed","error":{"message":"private"}}"#,
        ),
    ] {
        let mut decoder = Decoder::new(provider, 0);
        assert!(decoder.ingest(wire, true).is_empty());
        assert_eq!(decoder.finish(None, 0).0, Some(LlmError::TurnFailed));
    }
}

#[test]
fn blank_or_interrupted_text_is_never_a_success() {
    for error in [
        None,
        Some(LlmError::InputInterrupted),
        Some(LlmError::OutputLimit),
    ] {
        let mut decoder = Decoder::new("claude", 0);
        decoder.ingest(" \n", true);
        let (actual, report) = decoder.finish(error.clone(), 1);
        assert_eq!(actual, error.or(Some(LlmError::Incomplete)));
        assert_eq!(report.retries, 1);
    }
}
