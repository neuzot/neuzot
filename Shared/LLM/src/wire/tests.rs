use super::*;

#[test]
fn multipart_frames_preserve_utf8_and_original_data() {
    let prompt = format!(
        "{}\n{}한\0끝",
        "a".repeat(AGY_PART_BYTES - 7),
        "b".repeat(AGY_PART_BYTES - 1)
    );
    let input = prompt_input("agy", prompt.clone());
    assert_eq!(agy_turns("agy", &prompt), 3);
    assert_eq!(input.context_turns, 2);
    let body = input.stdin.unwrap().recv().unwrap();
    let mut decoded = String::new();
    for (i, line) in body.lines().enumerate() {
        let frame: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(frame["event"], "user");
        let content = frame["message"]["content"].as_str().unwrap();
        let part = content
            .strip_prefix(if i == 2 { FINAL } else { HOLD })
            .unwrap();
        assert!(part.len() <= AGY_PART_BYTES);
        decoded.push_str(part);
    }
    assert_eq!(decoded, prompt);
}

#[test]
fn codex_always_pipes_and_short_interactive_prompts_keep_stdin_free() {
    for provider in ["gemini", "agy", "claude"] {
        assert!(prompt_input(provider, "hi".to_string()).stdin.is_none());
    }
    assert_eq!(
        prompt_input("codex", "hi".into())
            .stdin
            .unwrap()
            .recv()
            .unwrap(),
        "hi"
    );
    assert_eq!(agy_turns("agy", &"a".repeat(AGY_PART_BYTES)), 1);
    assert_eq!(agy_turns("codex", &"a".repeat(AGY_PART_BYTES + 1)), 1);
}
