use super::*;
use crate::state::memo::{Action, Menu, Picker};

fn document(name: &str, text: &str) -> MemoState {
    let mut memo = MemoState::at(std::env::temp_dir());
    memo.enter_editor(name.into(), Some(text.into()));
    memo
}

fn finish(memo: &mut MemoState) {
    while let Some(job) = memo.next_job(Style::default()) {
        memo.receive_analysis(job.run(), true);
    }
}

#[test]
fn stale_analysis_and_formatter_never_modify_a_newer_buffer() {
    let mut memo = document("f.json", r#"{"a":1}"#);
    let stale = memo.next_job(Style::default()).unwrap();
    memo.editor.insert_text("!");
    assert!(memo.next_job(Style::default()).is_none());
    memo.receive_analysis(stale.run(), true);
    assert!(memo.analysis.sections.is_empty());
    finish(&mut memo);
    assert!(memo.analysis.issue().is_some());
    assert!(memo.editor.undo());
    finish(&mut memo);
    assert!(memo.analysis.issue().is_none());

    for cause in 0..6 {
        let mut memo = document("f.json", r#"{"a":1}"#);
        finish(&mut memo);
        memo.act(Action::Reformat);
        let edit = memo.next_job(Style::default()).unwrap();
        match cause {
            0 => memo.editor.cursor = 0,
            1 => memo.editor.sel_anchor = Some(0),
            2 => memo.prefs.mode = Mode::Preview,
            3 => memo.enter_editor("other.json".into(), Some(memo.editor.text.clone())),
            4 => memo.editor.insert_text("changed"),
            _ => {}
        }
        let expected = memo.editor.text.clone();
        memo.receive_analysis(edit.run(), cause != 5);
        assert_eq!(memo.editor.text, expected, "cause {cause}");
    }
}

#[test]
fn selected_fragment_and_fenced_edits_keep_their_source_and_undo_boundaries() {
    let raw = "앞\r\n~~~json extra\r\n{\"한\":2,\"키\":1}\r\n~~~\r\n끝";
    let mut memo = document("f.md", raw);
    memo.editor.cursor = raw.find('한').unwrap();
    finish(&mut memo);
    let section = &memo.analysis.sections[0];
    assert_eq!(&raw[section.content.clone()], "{\"한\":2,\"키\":1}\r\n");
    memo.act(Action::Reformat);
    finish(&mut memo);
    assert_eq!(
        memo.editor.text,
        "앞\r\n~~~json extra\r\n{\r\n  \"한\": 2,\r\n  \"키\": 1\r\n}\r\n~~~\r\n끝"
    );
    assert!(memo.editor.undo());
    assert_eq!(memo.editor.text, raw);
    assert!(!memo.editor.undo());

    let raw = r#"{"item":{"한":2},"b":"정렬 안 함"}"#;
    let mut memo = document("f.json", raw);
    memo.editor.cursor = raw.rfind('{').unwrap();
    memo.editor.sel_anchor = Some(raw.find('}').unwrap() + 1);
    memo.act(Action::Reformat);
    finish(&mut memo);
    assert_eq!(
        memo.editor.text,
        "{\"item\":{\n  \"한\": 2\n},\"b\":\"정렬 안 함\"}"
    );
    assert!(memo.editor.cursor < memo.editor.sel_anchor.unwrap());
    assert!(memo.editor.undo());
    assert_eq!(memo.editor.text, raw);
}

#[test]
fn folds_are_ephemeral_and_do_not_enter_source_or_history() {
    let raw = "{\r\n  \"한글\": {\r\n    \"a\": 1\r\n  }\r\n}";
    let mut memo = document("f.JSON", raw);
    finish(&mut memo);
    let start = memo.analysis.lines().next().unwrap().start;
    memo.editor.cursor = raw.find('한').unwrap();
    memo.act(Action::Fold(Fold::Lines(start)));
    assert!(memo.editor.cursor < start);
    assert!(memo.analysis.folded.contains(&Fold::Lines(start)));
    memo.prefs.mode = Mode::Preview;
    memo.act(Action::Fold(Fold::Branch { block: 0, row: 0 }));
    assert_eq!(memo.analysis.folded.len(), 2);
    assert_eq!(memo.editor.text, raw);
    assert!(!memo.editor.undo());
    memo.prefs.mode = Mode::Edit;
    memo.editor.insert_text(" ");
    finish(&mut memo);
    assert!(memo.analysis.folded.is_empty());
}

#[test]
fn literal_non_markdown_and_override_do_not_acquire_markdown_side_effects() {
    let mut memo = document("sample.txt", "- [ ] test");
    for key in [(48, false), (23, false), (37, false), (45, true)] {
        assert_eq!(memo.shortcut(key.0, key.1), None);
    }
    memo.act(Action::Task(2));
    memo.insert_newline(false);
    assert_eq!(memo.editor.text, "- [ ] test\n");
    memo.menu = Some(Menu::Formats(Picker::Document, Format::Json));
    memo.act(Action::Choose(Format::Json));
    assert_eq!(memo.file_format(), Format::Plain);
    assert_eq!(memo.format(), Format::Json);
    assert_eq!(memo.editor.text, "- [ ] test\n");
    assert!(memo.editor.undo());
    assert_eq!(memo.editor.text, "- [ ] test");
}

#[test]
fn selection_wrap_handles_backticks_and_reverse_utf8_selections() {
    let raw = "앞\r\n가\x60\x60\x60나\r\n끝";
    let mut memo = document("f.md", raw);
    memo.editor.cursor = raw.find('가').unwrap();
    memo.editor.sel_anchor = Some(raw.find('나').unwrap() + 3);
    memo.act(Action::Pick(Picker::Fence));
    memo.act(Action::Choose(Format::Rust));
    assert_eq!(
        memo.editor.text,
        "앞\r\n\x60\x60\x60\x60rust\r\n가\x60\x60\x60나\r\n\x60\x60\x60\x60\r\n끝"
    );
    let (a, b) = memo.editor.selection_range().unwrap();
    assert_eq!(&memo.editor.text[a..b], "가\x60\x60\x60나");
    assert!(memo.editor.undo());
    assert_eq!(memo.editor.text, raw);
}

#[test]
fn changing_ui_language_only_translates_generated_protocol_headings() {
    let raw = "POST / HTTP/1.1\r\nStatus: Request\r\nContent-Type: application/json\r\n\r\n{\"Body\":\"Response\"}";
    let mut m = MemoState::analyzed("sample.http", raw);
    for (language, title) in [(UiLanguage::Ko, "요청"), (UiLanguage::En, "Request")] {
        if let Some(job) = m.next_job(Style {
            light: false,
            language,
        }) {
            m.receive_analysis(job.run(), true);
        }
        let Preview::Outline(rows) = &m.analysis.sections[0].data.preview else {
            panic!()
        };
        assert_eq!(rows[0].label, title);
        assert_eq!(rows[2].label, "Status");
        assert_eq!(rows[2].value, "Request");
        assert_eq!(rows.last().unwrap().label, "Body");
        assert_eq!(rows.last().unwrap().value, "\"Response\"");
        assert_eq!(m.editor.text, raw);
    }
}

#[test]
fn stale_selection_diagnostics_are_discarded_and_code_editing_preserves_crlf() {
    let raw = "{\r\n  \"key\": 1\r\n}";
    let mut m = MemoState::analyzed("sample.json", raw);
    m.editor.cursor = raw.find(':').unwrap();
    m.editor.sel_anchor = Some(0);
    m.act(Action::Reformat);
    let pending = m.next_job(Style::default()).unwrap();
    m.editor.sel_anchor = None;
    m.receive_analysis(pending.run(), true);
    assert!(m.analysis.issue().is_none());
    m.insert_newline(false);
    assert_eq!(m.editor.text, "{\r\n  \"key\"\r\n  : 1\r\n}");
    assert!(m.editor.undo());
    m.editor.cursor = 0;
    m.editor.sel_anchor = Some(raw.len());
    assert!(m.indent_selection(false));
    assert_eq!(m.editor.text, "  {\r\n    \"key\": 1\r\n  }");
    assert!(m.indent_selection(true));
    assert_eq!(m.editor.text, raw);
    assert!(m.editor.cursor < m.editor.sel_anchor.unwrap());
}
