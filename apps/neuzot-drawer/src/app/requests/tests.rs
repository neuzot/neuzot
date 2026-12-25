use super::*;
use crate::{
    app::{
        AppCommand,
        reducer::{reduce, tests::mock_domain},
    },
    services::ai_backend::{
        self, AiEffort,
        context::{AiAttachment, AttachmentKind},
        execution::Report,
    },
    ui::ClickAction,
};

fn state(tab: TabId, text: &str) -> DomainState {
    let mut d = mock_domain();
    d.drawer.active_tab = tab;
    if tab == TabId::Ai {
        d.ai.input.insert_text(text);
    } else {
        d.translate.input.insert_text(text);
    }
    d
}
fn action(d: &mut DomainState, a: Action) -> Vec<SideEffect> {
    reduce(d, AppCommand::Click(ClickAction::Request(a)))
}
fn no_launch(fx: &[SideEffect]) {
    assert!(!fx.iter().any(|e| matches!(
        e,
        SideEffect::SpawnTranslate { .. } | SideEffect::SpawnAiChat { .. }
    )));
}
fn attach(d: &mut DomainState, label: &str, text: &str) {
    assert!(d.ai.push_attachment(AiAttachment {
        kind: AttachmentKind::FullText,
        label: label.into(),
        content: text.into()
    }));
}
fn submit(d: &mut DomainState) -> Vec<SideEffect> {
    reduce(d, AppCommand::SubmitActiveInput)
}

#[test]
fn large_agy_requests_preview_usage_before_sending_and_survive_cancel() {
    let mut d = state(TabId::Ai, "파일 비교");
    d.ai.cli_backend = "agy".into();
    d.ai.profile = Default::default();
    d.ai.agy_models = ai_backend::parse_agy_models("gemini-4-neon-high\tNeon (High)");
    for name in ["1.txt", "2.txt", "3.txt", "4.txt"] {
        attach(&mut d, name, &"x".repeat(65_536));
    }
    no_launch(&submit(&mut d));
    let panel = d.ai.panel.as_ref().unwrap();
    assert!(panel.summary.contains("AGY × 2") && !panel.can_save());
    no_launch(&action(&mut d, Action::Save));
    no_launch(&action(&mut d, Action::Cancel));
    assert_eq!(d.ai.attachments.len(), 4);
    assert_eq!(d.ai.input.text, "파일 비교");
    no_launch(&submit(&mut d));
    let fx = action(&mut d, Action::Once);
    assert!(
        fx.iter()
            .any(|e| matches!(e, SideEffect::SpawnAiChat{prompt,..} if prompt.len() > 4 * 65_536))
    );
}

#[test]
fn summary_preview_can_be_cancelled_and_excluded_content_never_reaches_cli() {
    let mut d = state(TabId::Ai, "/summary");
    d.ai.selected_item = Some("private_file.txt".into());
    no_launch(&submit(&mut d));
    assert!(d.active_input().is_none());
    assert_eq!(
        d.tab_escape_action(),
        Some(ClickAction::Request(Action::Cancel))
    );
    no_launch(&action(&mut d, Action::Cancel));
    assert!(d.ai.panel.is_none() && d.ai.messages.is_empty());
    assert_eq!(d.ai.input.text, "/summary");
    no_launch(&submit(&mut d));
    let index =
        d.ai.panel
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .position(|r| r.text == "private_file.txt")
            .unwrap();
    no_launch(&action(&mut d, Action::View(index)));
    no_launch(&action(&mut d, Action::Once));
    no_launch(&action(&mut d, Action::Back));
    no_launch(&action(&mut d, Action::Toggle(index)));
    let effects = action(&mut d, Action::Once);
    assert!(effects.iter().any(|fx|matches!(fx,SideEffect::SpawnAiChat{prompt,selection,..}
        if selection.task==Task::Summary && !prompt.contains("private_file.txt")&&prompt.contains("3~5"))));
    assert!(d.ai.input.text.is_empty() && d.ai.generating);
    assert!(!d.ai.messages[0].body().contains("private_file.txt"));
}

#[test]
fn shortcut_is_local_and_cancelled_collection_cannot_start_a_request() {
    let mut d = state(TabId::Ai, "/keymap 왼쪽 포커스");
    d.locus.guide_hotkeys = crate::state::locus_state::parse_keybinds_json_hotkeys(
        r#"{"bindings":[{"mods":["alt"],"key":"Left","action":"focus-dir left"}]}"#,
        d.theme.ui_config.language,
    );
    let fx = submit(&mut d);
    no_launch(&fx);
    assert!(fx.iter().any(|effect| matches!(
        effect, SideEffect::Gather { job, .. }
        if matches!(job.as_ref(), Job::Shortcuts { rows, .. }
            if rows.len() == 1 && *rows == d.locus.guide_hotkeys)
    )));
    let id = d.ai.gen_id;
    no_launch(&action(&mut d, Action::Cancel));
    let mut effects = vec![];
    collected(
        &mut d,
        id,
        vec![],
        String::new(),
        Some("stale".into()),
        &mut effects,
    );
    assert!(effects.is_empty() && d.ai.messages.is_empty());
    no_launch(&submit(&mut d));
    let id = d.ai.gen_id;
    collected(
        &mut d,
        id,
        vec![],
        String::new(),
        Some("Alt + Left — 왼쪽".into()),
        &mut effects,
    );
    no_launch(&effects);
    assert!(effects.contains(&SideEffect::SaveAiSessions));
    assert_eq!(d.ai.messages[1].content, "Alt + Left — 왼쪽");
    assert_eq!(d.ai.sessions.len(), 1);
    assert_eq!(
        d.ai.messages[1].meta.as_ref().unwrap().route.provider,
        "local"
    );
}

#[test]
fn restored_followup_sends_only_the_original_second_file_and_delete_keeps_the_source() {
    use std::fs;
    let dir = std::env::temp_dir().join(format!("neuzot-followup-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut d = state(
        TabId::Ai,
        "네 파일의 마지막 줄을 파일 순서대로 한 줄씩, 총 네 줄로 써 줘.",
    );
    for key in ['A', 'B', 'C', 'D'] {
        let path = dir.join(format!("{}.txt", key.to_ascii_lowercase()));
        let bytes = format!("START-{key}\n{}\nEND-{key}\n", "x".repeat(65536 - 15));
        assert_eq!(bytes.len(), 65536);
        fs::write(&path, &bytes).unwrap();
        let file = ai_backend::load_file_attachment(&path).unwrap();
        assert_eq!(file.kind, AttachmentKind::FullText);
        assert_eq!(file.content, bytes);
        assert!(d.ai.push_attachment(file));
    }
    let sent = submit(&mut d);
    let outgoing = |effects: Vec<SideEffect>| {
        effects
            .into_iter()
            .find_map(|e| match e {
                SideEffect::SpawnAiChat { prompt, .. } => Some(prompt),
                _ => None,
            })
            .expect("expected a prepared chat request")
    };
    let original = outgoing(sent);
    for key in ['A', 'B', 'C', 'D'] {
        assert!(original.contains(&format!("START-{key}")));
        assert!(original.contains(&format!("END-{key}")));
    }
    let id = d.ai.gen_id;
    assert!(d.ai.push_chunk(id, "END-A\nEND-B\nEND-C\nEND-D"));
    assert!(d.ai.complete(id, true, None, Report::default()));
    assert!(d.ai.archive_current_session());
    let history = serde_json::to_vec(&d.ai.sessions).unwrap();
    let path = dir.join("b.txt");
    let saved = fs::read_to_string(&path).unwrap();
    let changed = saved.replacen("START-B", "NEW-B", 1);
    fs::write(&path, &changed).unwrap();

    let mut restored = state(TabId::Ai, "");
    restored.ai.sessions = serde_json::from_slice(&history).unwrap();
    assert!(restored.ai.load_session(0));
    restored
        .ai
        .input
        .insert_text("두 번째 파일 b.txt의 첫 줄만 원래 첨부본에서 다시 알려줘.");
    let followup = outgoing(submit(&mut restored));
    assert!(followup.contains(&serde_json::to_string(&saved).unwrap()));
    assert_eq!(followup.matches("START-").count(), 1);
    assert!(!followup.contains("NEW-B"));
    assert!(followup.len() < 65536 + 4096);
    let id = restored.ai.gen_id;
    let effects = reduce(
        &mut restored,
        AppCommand::Click(ClickAction::AiDeleteSession(0)),
    );
    assert!(effects.contains(&SideEffect::SaveAiSessions));
    assert!(!restored.ai.complete(id, true, None, Report::default()));
    assert!(restored.ai.sessions.is_empty());
    assert_eq!(fs::read_to_string(path).unwrap(), changed);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn decline_transferring_prior_snapshots_and_drop_completion_after_delete() {
    let mut d = state(TabId::Ai, "한 줄 요약");
    attach(&mut d, "memo.txt", "PRIVATE");
    submit(&mut d);
    let id = d.ai.gen_id;
    d.ai.push_chunk(id, "sensitive answer");
    assert!(d.ai.complete(id, true, None, Report::default()));
    assert!(d.ai.archive_current_session());
    d.ai.cli_backend = "claude".into();
    d.ai.input.insert_text("memo.txt 다시 봐");
    no_launch(&submit(&mut d));
    assert!(
        d.ai.panel.as_ref().unwrap().rows[0]
            .text
            .contains("PRIVATE")
    );
    no_launch(&action(&mut d, Action::Toggle(0)));
    let fx = action(&mut d, Action::Once);
    assert!(fx.iter().any(|e|matches!(e,SideEffect::SpawnAiChat{prompt,selection,..}
        if !prompt.contains("PRIVATE")&&!prompt.contains("sensitive answer")&&selection.provider=="claude")));
    let gen_id = d.ai.gen_id;
    let fx = reduce(&mut d, AppCommand::Click(ClickAction::AiDeleteSession(0)));
    assert!(fx.contains(&SideEffect::KillAiProcess) && fx.contains(&SideEffect::SaveAiSessions));
    assert!(!d.ai.push_chunk(gen_id, "late"));
    assert!(!d.ai.complete(gen_id, true, None, Report::default()));
    assert!(d.ai.messages.is_empty() && d.ai.sessions.is_empty() && d.ai.attachments.is_empty());
    assert!(!d.ai.archive_current_session());
}

#[test]
fn unsupported_effort_needs_an_explicit_choice_and_does_not_mutate_other_profile() {
    for choice in [Action::Cancel, Action::Once, Action::Save] {
        let mut d = state(TabId::Ai, "간단한 질문");
        d.ai.cli_backend = "agy".into();
        d.ai.agy_models = ai_backend::parse_agy_models(
            "gemini-4-hydrogen-low\tHydrogen (Low)\nclaude-test-high\tClaude Test (High)",
        );
        d.ai.profile.agy_id = "gemini-4-hydrogen-low".into();
        d.ai.profile.agy_effort = Some(AiEffort::High);
        let prior = d.translate.setup.clone();
        no_launch(&submit(&mut d));
        assert!(d.ai.panel.as_ref().unwrap().can_save());
        let fx = action(&mut d, choice);
        assert_eq!(d.translate.setup, prior);
        assert_eq!(
            fx.contains(&SideEffect::SaveChatConfig),
            choice == Action::Save
        );
        assert_eq!(
            d.ai.profile.agy_effort,
            if choice == Action::Save {
                None
            } else {
                Some(AiEffort::High)
            }
        );
        if choice == Action::Cancel {
            no_launch(&fx);
            assert!(!d.ai.input.text.is_empty());
        } else {
            assert!(fx.iter().any(|e|matches!(e,SideEffect::SpawnAiChat{selection,..} if selection.vendor()=="Google" && selection.effort==Some(AiEffort::Low))));
        }
    }
}

#[test]
fn interrupted_response_keeps_partial_answer_and_new_draft_separately() {
    let mut d = state(TabId::Ai, "요청 1");
    attach(&mut d, "one.rs", "FIRST");
    submit(&mut d);
    let id = d.ai.gen_id;
    d.ai.input.insert_text("새로운 초안");
    attach(&mut d, "two.rs", "SECOND");
    d.ai.push_chunk(id, "half");
    assert!(d.ai.complete(id, false, Some("timeout".into()), Report::default()));
    let answer = &d.ai.messages[1];
    assert!(answer.meta.as_ref().unwrap().incomplete && answer.content.contains("half"));
    assert!(d.ai.error.contains("timeout"));
    assert_eq!(d.ai.input.text, "새로운 초안");
    no_launch(&action(&mut d, Action::Retry));
    assert_eq!(d.ai.input.text, "요청 1");
    assert_eq!(d.ai.attachments[0].content, "FIRST");
    no_launch(&action(&mut d, Action::Retry));
    assert_eq!(d.ai.input.text, "새로운 초안");
    let fx = submit(&mut d);
    assert!(
        fx.iter()
            .any(|e| matches!(e,SideEffect::SpawnAiChat{prompt,..}
        if !prompt.contains("half")&&!prompt.contains("FIRST")&&prompt.contains("SECOND")))
    );
}

#[test]
fn one_time_translation_override_does_not_survive_edited_input_or_retry() {
    let mut d = state(TabId::Translate, "내용");
    d.translate.force_mode = TranslateMode::Fast;
    d.translate.alt_mode = true;
    let fx = submit(&mut d);
    no_launch(&fx);
    let fx = action(&mut d, Action::Once);
    assert!(
        fx.iter().any(
            |e| matches!(e,SideEffect::SpawnTranslate{req,..} if req.mode=="deep"&&req.alt_mode)
        )
    );
    assert_eq!(d.translate.force_mode, TranslateMode::Fast);
    d.translate.running = false;
    d.translate.error = "timeout".into();
    d.translate.input.insert_text(" 수정");
    no_launch(&action(&mut d, Action::RetryTranslation));
    assert!(d.ai.panel.is_some());
    d.translate.input.insert_text(" 더 수정");
    no_launch(&action(&mut d, Action::Save));
    assert_eq!(d.translate.force_mode, TranslateMode::Fast);
    no_launch(&submit(&mut d));
    let fx = action(&mut d, Action::Save);
    assert!(fx.contains(&SideEffect::SaveTranslationConfig));
    assert_eq!(d.translate.force_mode, TranslateMode::Deep);
    assert!(fx.iter().any(
        |e| matches!(e,SideEffect::SpawnTranslate{req,..} if req.source_text=="내용 수정 더 수정")
    ));
}

#[test]
fn deep_model_and_effort_are_independent_of_chat_and_manual_selections_win() {
    let mut d = state(TabId::Translate, "hello");
    d.translate.setup.backend = "codex".into();
    d.ai.codex_models=ai_backend::parse_codex_catalog(br#"{"models":[{"slug":"gpt-6.2-sol","visibility":"list","supported_reasoning_levels":[{"effort":"xhigh"},{"effort":"low"}]}]}"#);
    let prior = d.ai.profile.clone();
    action(&mut d, Action::TranslationModel);
    let fx = action(&mut d, Action::Pick(1));
    assert!(fx.contains(&SideEffect::SaveTranslationConfig));
    action(&mut d, Action::TranslationEffort);
    action(&mut d, Action::Pick(2));
    assert_eq!(
        d.translate.setup.profile.codex_effort,
        Some(AiEffort::XHigh)
    );
    assert_eq!(d.ai.profile, prior);
    d.translate.force_mode = TranslateMode::Wiki;
    let fx = submit(&mut d);
    assert!(fx.iter().any(|e|matches!(e,SideEffect::SpawnTranslate{req,selection,..}
        if req.wiki_mode&&req.target_lang=="ko"&&selection.model_fixed&&selection.effort_fixed&&selection.effort==Some(AiEffort::XHigh))));
}

#[test]
fn model_choices_survive_reordering_and_reject_removal() {
    let mut d = state(TabId::Translate, "한 줄");
    d.translate.setup.backend = "agy".into();
    d.ai.agy_models = ai_backend::parse_agy_models(
        "gemini-4-hydrogen-low\tHydrogen (Low)\nclaude-test-high\tClaude Test (High)",
    );
    let chosen = d.ai.agy_models[0].variants[0].1.clone();
    action(&mut d, Action::TranslationModel);
    d.ai.agy_models.reverse();
    let fx = action(&mut d, Action::Pick(1));
    assert!(fx.contains(&SideEffect::SaveTranslationConfig));
    assert_eq!(d.translate.setup.profile.agy_id, chosen);
    action(&mut d, Action::TranslationModel);
    d.ai.agy_models.remove(0);
    let fx = action(&mut d, Action::Pick(1));
    assert!(!fx.contains(&SideEffect::SaveTranslationConfig));
    assert!(!d.translate.error.is_empty());
    assert_eq!(d.translate.setup.profile.agy_id, chosen);
}

#[test]
fn failure_before_first_byte_reports_attempt_and_keeps_original_attachment() {
    let mut d = state(TabId::Ai, "검토");
    attach(&mut d, "status", "unchanged");
    submit(&mut d);
    let report = Report {
        retries: 1,
        elapsed_ms: 37,
        ..Default::default()
    };
    let id = d.ai.gen_id;
    assert!(d.ai.complete(id, false, None, report.clone()));
    assert_eq!(d.ai.messages[0].meta.as_ref().unwrap().report, Some(report));
    no_launch(&action(&mut d, Action::ChatInfo(0)));
    assert!(d.ai.panel.as_ref().unwrap().summary.contains("37 ms"));
    assert_eq!(d.ai.input.text, "검토");
    assert_eq!(d.ai.attachments[0].content, "unchanged");
}

#[test]
fn stale_material_and_renamed_attachments_require_another_review() {
    let mut d = state(TabId::Ai, "/summary");
    attach(&mut d, "expected", "DATA");
    no_launch(&submit(&mut d));
    d.ai.attachments[0].label = "private".into();
    no_launch(&action(&mut d, Action::Once));
    assert!(d.ai.messages.is_empty());
    no_launch(&submit(&mut d));
    no_launch(&reduce(&mut d, AppCommand::DismissOverlays));
    assert!(d.ai.panel.is_none());
    assert_eq!(d.ai.attachments.len(), 1);
    assert_eq!(d.ai.input.text, "/summary");
}

fn review_with_materials(query: &str, bytes: usize, second: String, history: bool) -> DomainState {
    let mut d = state(TabId::Ai, query);
    d.ai.cli_backend = "agy".into();
    d.ai.profile = Default::default();
    d.ai.agy_models = ai_backend::parse_agy_models(
        "gemini-4-neon-medium\tNeon (Medium)\ngemini-4-neon-high\tNeon (High)",
    );
    if history {
        d.ai.messages.push(ChatMessage {
            is_user: true,
            content: "PRIVATE_PRIOR".into(),
            model: None,
            meta: None,
        });
    }
    let id = d.ai.gen_id;
    d.ai.panel = Some(Panel::new(Purpose::Loading(id), "", "", vec![]));
    let mut effects = vec![];
    collected(
        &mut d,
        id,
        vec![
            Reference::new("src/main.rs", "x".repeat(bytes)),
            Reference::new("src/other.rs", second),
        ],
        "Skipped one file".into(),
        None,
        &mut effects,
    );
    no_launch(&effects);
    d
}

#[test]
fn routine_review_stays_medium_as_turns_change_without_restoring_excluded_history() {
    let mut d = review_with_materials("/review 이전 대화", 110_000, "y".repeat(100_000), true);
    let panel = d.ai.panel.as_ref().unwrap();
    assert!(panel.summary.contains("neon-medium") && panel.summary.contains("AGY × 2"));
    assert_eq!(panel.rows.len(), 3);
    no_launch(&action(&mut d, Action::Toggle(2)));
    no_launch(&action(&mut d, Action::Toggle(1)));
    let panel = d.ai.panel.as_ref().unwrap();
    assert!(panel.summary.contains("neon-medium") && !panel.summary.contains("AGY ×"));
    assert!(panel.summary.contains("Skipped one file"));
    assert!(!panel.rows[2].enabled);
    no_launch(&action(&mut d, Action::Toggle(1)));
    assert!(d.ai.panel.as_ref().unwrap().summary.contains("AGY × 2"));
    no_launch(&action(&mut d, Action::Toggle(1)));
    let fx = action(&mut d, Action::Once);
    assert!(
        fx.iter()
            .any(|e| matches!(e, SideEffect::SpawnAiChat{selection,prompt,..}
        if selection.effort == Some(AiEffort::Medium)
        && prompt.contains("src/main.rs") && !prompt.contains("src/other.rs")
        && !prompt.contains("PRIVATE_PRIOR") && agy_turns("agy",prompt)==1))
    );
}

#[test]
fn concurrent_call_review_uses_high_even_when_only_one_diff_remains() {
    let mut d = review_with_materials(
        "/review 두 함수는 다른 스레드에서 동시에 호출될 수 있어.",
        100,
        "second".into(),
        false,
    );
    assert!(d.ai.panel.as_ref().unwrap().summary.contains("neon-high"));
    no_launch(&action(&mut d, Action::Toggle(1)));
    let fx = action(&mut d, Action::Once);
    assert!(
        fx.iter()
            .any(|e| matches!(e, SideEffect::SpawnAiChat { selection, .. }
        if selection.effort == Some(AiEffort::High)))
    );
}

#[test]
fn excluded_history_stays_excluded_when_the_row_temporarily_does_not_fit() {
    let mut d = review_with_materials("/review 이전 대화", 190_000, "\u{1}".repeat(350_000), true);
    no_launch(&action(&mut d, Action::Toggle(1)));
    assert!(d.ai.panel.as_ref().unwrap().rows[2].enabled);
    no_launch(&action(&mut d, Action::Toggle(2)));
    no_launch(&action(&mut d, Action::Toggle(1)));
    assert_eq!(d.ai.panel.as_ref().unwrap().rows.len(), 2);
    no_launch(&action(&mut d, Action::Toggle(1)));
    assert!(!d.ai.panel.as_ref().unwrap().rows[2].enabled);
    let fx = action(&mut d, Action::Once);
    assert!(
        fx.iter()
            .any(|e| matches!(e, SideEffect::SpawnAiChat{prompt,..}
        if !prompt.contains("PRIVATE_PRIOR") && !prompt.contains("src/other.rs")))
    );
}

#[test]
fn reducing_an_oversized_diff_shows_remaining_split_before_send() {
    let mut d = review_with_materials("/review", 190_000, "\u{1}".repeat(350_000), false);
    let panel = d.ai.panel.as_ref().unwrap();
    assert!(!panel.summary.contains("AGY ×"));
    no_launch(&action(&mut d, Action::Toggle(1)));
    let panel = d.ai.panel.as_ref().unwrap();
    assert!(panel.summary.contains("neon-medium") && panel.summary.contains("AGY × 2"));
    no_launch(&action(&mut d, Action::Cancel));
    assert!(d.ai.messages.is_empty());
}
