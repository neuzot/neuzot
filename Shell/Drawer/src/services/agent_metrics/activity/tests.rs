use super::super::tests::fixture;
use super::*;
use serde_json::{Value, json};
use std::{fs, fs::OpenOptions, io::Write, path::Path};

const NOW: u64 = 1_700_000_000;

fn log(path: &Path, events: impl IntoIterator<Item = Value>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut out = OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .unwrap();
    for mut event in events {
        let at = event["at"].as_u64().unwrap_or(NOW);
        event["timestamp"] = json!(
            chrono::DateTime::from_timestamp(at as i64, 0)
                .unwrap()
                .to_rfc3339()
        );
        writeln!(out, "{event}").unwrap();
    }
}
fn event(payload: Value) -> Value {
    json!({"type":"event_msg","payload":payload})
}

#[test]
fn codex_reads_confirmed_changes_and_final_text_only() {
    let f = fixture();
    let agents = AgentPaths::from_home(&f.0);
    let path = f.0.join(".codex/sessions/2023/11/14/test.jsonl");
    log(
        &path,
        [
            json!({"type":"session_meta","payload":{"cwd":"/tmp/app"}}),
            json!({"at":NOW-34,"type":"event_msg","payload":{"type":"task_started","turn_id":"a"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"developer","content":"private"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"# AGENTS.md instructions for test"}]}}),
            event(
                json!({"type":"item_completed","item":{"type":"UserMessage","content":[{"type":"text","text":"  변경 \n 사항 "},{"type":"image","text":"private"}]}}),
            ),
            event(
                json!({"type":"item_completed","item":{"type":"AgentMessage","phase":"commentary","content":"private"}}),
            ),
            event(
                json!({"type":"item_completed","item":{"type":"FileChange","status":"failed","changes":{"bad":{}}}}),
            ),
            event(
                json!({"type":"item_completed","item":{"type":"FileChange","status":"completed","changes":{"a.rs":{"move_path":"b.rs","unified_diff":"private"}}}}),
            ),
            event(json!({"type":"patch_apply_end","success":true,"changes":{"b.rs":{}}})),
            event(json!({"type":"token_count","info":{"total_token_usage":{"total_tokens":75}}})),
            json!({"type":"token_usage_record","payload":{"turn_token_usage":{"total_tokens":90}}}),
            event(json!({"type":"token_count","info":{"total_token_usage":{"total_tokens":90}}})),
            event(json!({"type":"turn_aborted","turn_id":"different"})),
        ],
    );
    let collect = |prev| Feed::collect(&agents, NOW, prev);
    let active = collect(None);
    let t = &active.tasks[0];
    assert_eq!(t.request, "변경 사항");
    assert!(t.summary.is_empty() && t.status_at(NOW) == Status::Running);
    assert!(t.status_at(NOW + 901) == Status::Unfinished);
    assert_eq!(t.files, ["a.rs", "b.rs"]);
    assert_eq!(t.tokens, Some(90));
    assert_eq!(t.project, "/tmp/app");
    assert!(!format!("{active:?}").contains("변경"));
    assert!(Arc::ptr_eq(t, &collect(Some(&active)).tasks[0]));
    log(
        &path,
        [
            event(
                json!({"type":"item_completed","item":{"type":"AgentMessage","phase":"final_answer","content":[{"type":"text","text":"완료"}]}}),
            ),
            event(json!({"type":"task_complete"})),
        ],
    );
    let end = collect(Some(&active));
    assert_eq!(end.tasks[0].id, t.id);
    assert_eq!(end.tasks[0].summary, "완료");
    assert!(end.tasks[0].status == Status::Done);
    assert_eq!(end.tasks[0].last - end.tasks[0].start, 34);
    fs::copy(&path, path.with_file_name("fork.jsonl")).unwrap();
    assert_eq!(collect(Some(&end)).tasks.len(), 1);
    fs::write(&path, "").unwrap();
    fs::remove_file(path.with_file_name("fork.jsonl")).unwrap();
    assert!(collect(Some(&end)).tasks.is_empty());
}

#[test]
fn partial_writes_bad_records_and_legacy_token_deltas() {
    let f = fixture();
    let agents = AgentPaths::from_home(&f.0);
    let path = f.0.join(".codex/sessions/2023/11/14/tasks.jsonl");
    let usage =
        |n| event(json!({"type":"token_count","info":{"total_token_usage":{"total_tokens":n}}}));
    log(
        &path,
        [
            event(json!({"type":"task_started"})),
            usage(60),
            usage(60),
            event(json!({"type":"turn_aborted"})),
        ],
    );
    let mut out = OpenOptions::new().append(true).open(&path).unwrap();
    write!(out, r#"{{"type":"event_msg""#).unwrap();
    let first = Feed::collect(&agents, NOW, None);
    assert!(!first.partial && first.tasks[0].status == Status::Stopped);
    assert_eq!(first.tasks[0].tokens, Some(60));
    writeln!(out, " malformed").unwrap();
    writeln!(out, "{}", "ignored".repeat(160000)).unwrap();
    log(
        &path,
        [
            event(json!({"type":"task_started"})),
            event(json!({"type":"user_message","message":"next"})),
            usage(120),
            usage(155),
            event(json!({"type":"task_failed"})),
        ],
    );
    let second = Feed::collect(&agents, NOW, Some(&first));
    assert!(second.partial);
    assert_eq!(second.tasks.len(), 2);
    let task = second.tasks.iter().find(|t| t.request == "next").unwrap();
    assert!(task.status == Status::Failed);
    assert_eq!(task.tokens, Some(95));
}

#[test]
fn weekly_limit_order_and_safe_excerpts() {
    let f = fixture();
    let agents = AgentPaths::from_home(&f.0);
    let path = f.0.join(".local/share/big-pickle/runs.jsonl");
    log(
        &path,
        (0..120).map(|i| json!({"at":NOW-i,"title":"test","exit_code":0})),
    );
    let feed = Feed::collect(&agents, NOW, None);
    assert_eq!(feed.tasks.len(), LIMIT);
    assert_eq!(feed.tasks[0].last, NOW);
    assert_eq!(feed.tasks[LIMIT - 1].last, NOW - 99);
    let aged = Feed::collect(&agents, NOW + 7 * DAY, Some(&feed));
    assert_eq!(aged.tasks.len(), 1);
    assert_eq!(excerpt(" 한\u{202e}글\t  test ", 5), "한글 te…");
    let mut task = Task::new("Test", 4, NOW);
    for i in 0..45 {
        task.change(&format!("{i}"));
    }
    assert_eq!(task.files.len(), 32);
    assert!(task.file_count.is_none());
}

#[test]
fn agents_keep_separate_turns_usage_and_file_provenance() {
    let f = fixture();
    let agents = AgentPaths::from_home(&f.0);
    let events = |i: usize| agents.event_dirs()[i].1.join("a/events.jsonl");
    log(
        &events(0),
        [
            json!({"kind":"turn_started","turnId":"u"}),
            json!({"kind":"item_created","item":{"kind":"user_message","displayText":"ask","workspace":"/a"}}),
            json!({"kind":"item_created","item":{"kind":"tool_call","callId":"e","toolName":"edit","arguments":{"path":"a.rs"}}}),
            json!({"kind":"item_created","item":{"kind":"tool_result","callId":"e","status":"completed"}}),
            json!({"kind":"usage","usage":{"totalTokens":200,"turns":1}}),
            json!({"kind":"usage","usage":{"totalTokens":200,"turns":1}}),
            json!({"kind":"item_updated","item":{"kind":"assistant_text","status":"completed","text":"answer"}}),
            json!({"kind":"turn_started","child":true}),
            json!({"kind":"turn_completed"}),
        ],
    );
    log(
        &events(1),
        [
            json!({"type":"session.start","data":{"context":{"gitRoot":"/b"}}}),
            json!({"type":"user.message","data":{"messageId":"u","content":"request"}}),
            json!({"type":"tool.execution_start","data":{"toolCallId":"t","toolName":"write","arguments":{"file_path":"b.rs"}}}),
            json!({"type":"tool.execution_complete","data":{"toolCallId":"t","success":false}}),
            json!({"type":"assistant.message","data":{"phase":"final_answer","content":"response"}}),
            json!({"type":"session.usage_record","data":{"usage":{"inputTokens":20,"outputTokens":4}}}),
            json!({"type":"user.message","data":{"source":"memory","content":""}}),
        ],
    );
    log(
        &f.0.join(".local/share/big-pickle/runs.jsonl"),
        [json!({"duration_sec":12,"exit_code":1,"title":"task","files_changed":7})],
    );
    let feed = Feed::collect(&agents, NOW, None);
    assert_eq!(feed.tasks.len(), 3);
    let get = |name| feed.tasks.iter().find(|t| t.agent == name).unwrap();
    let kun = get("Kun");
    assert_eq!((kun.summary.as_str(), kun.tokens), ("answer", Some(200)));
    assert_eq!(kun.files, ["a.rs"]);
    assert!(kun.status == Status::Done);
    let cop = get("Copilot");
    assert_eq!(
        (
            cop.project.as_str(),
            cop.request.as_str(),
            cop.summary.as_str()
        ),
        ("/b", "request", "response")
    );
    assert!(cop.status == Status::Done && cop.files.is_empty());
    assert_eq!(cop.tokens, Some(24));
    let pickle = get("Big Pickle");
    assert_eq!(
        (pickle.last - pickle.start, pickle.file_count),
        (12, Some(7))
    );
    assert!(pickle.status == Status::Failed);
}

#[test]
fn sidebar_and_activity_use_the_mapped_profiles_without_aliases_or_double_counting() {
    let f = fixture();
    let base = f.0.join(".AI");
    fs::create_dir_all(base.join("t3/userdata")).unwrap();
    fs::create_dir_all(base.join("agy/conversations")).unwrap();
    fs::write(
        base.join("environment.toml"),
        r#"version = 1
[roots]
t3 = "t3"
[links]
"~/.codex" = "custom"
"~/.gemini/antigravity-cli" = "agy"
"~/.copilot" = "cop"
"~/.kun" = "kun"
"#,
    )
    .unwrap();
    for (root, name) in [(base.join("custom"), "mapped"), (f.0.join(".codex"), "old")] {
        log(
            &root.join("sessions/2023/11/14/test.jsonl"),
            [
                json!({"type":"turn_context","payload":{"model":name}}),
                event(json!({"type":"task_started"})),
                event(json!({"type":"user_message","message":name})),
                event(json!({"type":"task_complete"})),
            ],
        );
    }
    log(
        &base.join("kun/data/threads/1/events.jsonl"),
        [json!({"kind":"turn_started","turnId":"k"})],
    );
    log(
        &base.join("cop/session-state/2/events.jsonl"),
        [json!({"type":"user.message","data":{"messageId":"u","content":"ask"}})],
    );
    let agents = AgentPaths::from_home(&f.0);
    let (codex, agy, rates) = super::super::paths(&agents);
    assert_eq!(codex, base.join("custom/sessions"));
    assert_eq!(agy, base.join("agy/conversations"));
    assert_eq!(rates, base.join("t3/userdata/usage-model-rates.json"));

    let status = crate::services::sidebar_status::Monitor::default().sample(&f.0, &agents);
    assert_eq!(status.codex.model.as_deref(), Some("mapped"));
    let feed = Feed::collect(&agents, NOW, None);
    for name in ["Codex", "Copilot", "Kun"] {
        assert!(status.activity.iter().any(|(agent, _)| *agent == name));
        assert_eq!(
            feed.tasks.iter().filter(|task| task.agent == name).count(),
            1
        );
    }
    assert!(feed.tasks.iter().any(|task| task.request == "mapped"));
}
