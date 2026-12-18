use super::Layout;
use crate::state::memo::{Action, MemoState, MemoView, Mode, Preferences, edit::Format};
use crate::theme::{Theme, ThemeMode};
use crate::ui::layout::tests::StubTextMeasurer;

fn fixture(text: &str) -> MemoState {
    let mut memo = MemoState::default();
    memo.prefs = Preferences::default();
    memo.view = MemoView::Editor;
    memo.editor.text = text.into();
    memo.editor.cursor = text.len();
    memo
}

fn layout(memo: &mut MemoState, width: f32, pre: &str, drag: bool) {
    let theme = Theme::from_mode(ThemeMode::Dark);
    Layout::update(memo, &theme, &mut StubTextMeasurer, width, 16., pre, drag);
    for c in &memo.layout.cells {
        assert_eq!(
            c.item.text,
            c.item
                .spans
                .iter()
                .map(|s| s.text.as_str())
                .collect::<String>()
        );
        for glyph in &c.glyphs {
            assert!(memo.editor.text.get(glyph.source.clone()).is_some());
        }
    }
}

fn visible(memo: &MemoState) -> String {
    memo.layout.displayed_text()
}

#[test]
fn changing_theme_recolors_the_current_document_and_keeps_language_specific_spans() {
    let mut m = fixture(
        "> 인용\n\n- 항목 [링크](https://example.org)\n\n```python\n# 주석\n```\n\n```rust\n# 주석\n```\n",
    );
    let original = m.editor.text.clone();
    for mode in [ThemeMode::Light, ThemeMode::Dark] {
        let theme = Theme::from_mode(mode);
        Layout::update(&mut m, &theme, &mut StubTextMeasurer, 320., 16., "", false);
        let spans = || m.layout.cells.iter().flat_map(|c| &c.item.spans);
        let color = |label: &str| spans().find(|s| s.text == label).unwrap().color;
        assert_eq!(color("인용"), Some(theme.text_secondary));
        assert_eq!(color("•"), Some(theme.text_accent));
        assert_eq!(color("링크"), Some(theme.text_accent));
        let code: Vec<_> = m
            .layout
            .cells
            .iter()
            .filter(|c| c.item.text == "# 주석")
            .map(|c| &c.item.spans[0])
            .collect();
        assert_eq!(code.len(), 2);
        assert!(code.iter().all(|s| s.mono));
        assert_eq!(code[0].color, Some(theme.text_secondary));
        assert_eq!(code[1].color, Some(theme.text_primary));
        assert_eq!(m.editor.text, original);
    }
}

#[test]
fn adjacent_korean_formats_keep_both_edges_and_the_drag_anchor() {
    let mut m = fixture("**가**[나](https://example.org)\r\n");
    layout(&mut m, 260., "", false);
    assert_eq!(visible(&m), "가나\n");
    let seam = m.layout.cells[0].glyphs[1].x;
    assert_eq!(m.layout.hit(seam - 0.2, 4.), 5);
    assert_eq!(m.layout.hit(seam + 0.2, 4.), 8);
    m.editor.cursor = 5;
    layout(&mut m, 260., "", true);
    assert_eq!(visible(&m), "가나\n");
    layout(&mut m, 260., "", false);
    assert_eq!(visible(&m), "**가**나\n");
    m.editor.cursor = 8;
    layout(&mut m, 260., "한", false);
    assert_eq!(visible(&m), "가[한나](https://example.org)\n");
    let pre = m.layout.cells[0]
        .glyphs
        .iter()
        .find(|g| g.decor.preedit)
        .unwrap();
    assert_eq!(pre.source, 8..8);
    assert_eq!(m.layout.caret(8)[0], pre.x + pre.w);
    assert_eq!(m.editor.text, "**가**[나](https://example.org)\r\n");
}

#[test]
fn nested_reveal_only_exposes_the_innermost_construct() {
    let mut m = fixture("# **앞 *여기* 뒤**와 ~~옆~~");
    m.editor.cursor = m.editor.text.find("여기").unwrap();
    layout(&mut m, 320., "", false);
    assert_eq!(visible(&m), "앞 *여기* 뒤와 옆");
    assert!(m.layout.cells[0].item.font_size > 16.);
    assert!(
        m.layout.cells[0]
            .item
            .spans
            .iter()
            .any(|s| s.text == "여기" && s.bold && s.italic)
    );
    m.prefs.always_show_markers = true;
    layout(&mut m, 320., "", false);
    assert_eq!(visible(&m), m.editor.text);
    m.prefs.mode = Mode::Preview;
    layout(&mut m, 320., "", false);
    assert_eq!(visible(&m), "앞 여기 뒤와 옆");
    assert!(m.layout.cells[0].glyphs.iter().any(|g| g.decor.strike));
}

#[test]
fn wrapped_rows_use_the_painted_clusters_in_both_directions() {
    let mut m = fixture("**첫째둘째셋째넷째**\r\n다음줄");
    layout(&mut m, 55., "", false);
    let g = &m.layout.cells[0].glyphs;
    assert!(g.last().unwrap().y > g[0].y);
    let second = g.iter().find(|g| g.y > 0.).unwrap().source.start;
    assert_eq!(m.layout.vertical(2, 1), second);
    assert_eq!(m.layout.vertical(second, -1), 2);
    let first = m.layout.hit(0.2, 5.);
    let last = m.layout.hit(46., m.layout.height - 3.);
    assert_eq!(&m.editor.text[first..last], "첫째둘째셋째넷째**\r\n다음줄");
    m.editor.sel_anchor = Some(last);
    m.editor.cursor = first;
    m.act(Action::Format(Format::Strike));
    assert!(m.editor.undo());
    assert_eq!(m.editor.text, "**첫째둘째셋째넷째**\r\n다음줄");
}

#[test]
fn rendered_table_uses_the_tallest_wrapped_cell_and_exact_source_bytes() {
    let mut m =
        fixture("| 기능 | 코드 |\n| --- | --- |\n| 열하나둘셋넷 | `코드` |\n| 다음 | 짧음 |\n");
    m.prefs.mode = Mode::Preview;
    layout(&mut m, 136., "", false);
    let cells = &m.layout.cells;
    assert_eq!(cells.len(), 7);
    assert!(cells[0].item.bold && cells[1].item.bold);
    assert_eq!(cells[2].item.top, cells[3].item.top);
    assert!(cells[2].item.height > cells[3].item.height);
    assert!(cells[4].item.top >= cells[2].item.top + cells[2].item.height);
    let g = &cells[3].glyphs[0];
    assert!(g.decor.code);
    let (x, y) = (g.x, g.y);
    assert_eq!(
        m.layout.hit(x + 0.1, y + 2.),
        m.editor.text.find("`코드").unwrap() + 1
    );
}

#[test]
fn preview_blocks_commands_and_remote_media_including_after_switches() {
    let mut m = fixture("![외부](https://example.org/a.png)\n- [ ] 할 일\n");
    m.prefs.mode = Mode::Preview;
    layout(&mut m, 260., "", false);
    assert!(m.layout.pictures.is_empty());
    let old = m.editor.text.clone();
    let at = old.find("[ ]").unwrap();
    m.act(Action::Format(Format::Bold));
    assert_eq!(m.shortcut(45, true), None);
    assert_eq!(m.editor.text, old);
    m.act(Action::Task(at));
    assert_eq!(m.editor.text, old.replacen("[ ]", "[x]", 1));
    assert!(m.editor.undo());
    assert!(!m.editor.undo());
    m.prefs.mode = Mode::Edit;
    assert_eq!(m.shortcut(45, false), None);
    assert_eq!(m.shortcut(45, true), Some(Action::Format(Format::Task)));
}

#[test]
fn scroll_anchor_survives_hidden_fences_without_moving_the_cursor() {
    let mut m = fixture("```rs\nfn main() {}\n```\n**위치**\n마지막");
    m.prefs.always_show_markers = true;
    layout(&mut m, 320., "", false);
    let anchor = m.editor.text.find("위치").unwrap();
    let original_cursor = m.editor.cursor;
    m.input_scroll = m.layout.caret(anchor)[1] + 3.;
    m.prefs.mode = Mode::Preview;
    layout(&mut m, 320., "", false);
    assert_eq!(m.input_scroll, m.layout.caret(anchor)[1] + 3.);
    assert_eq!(m.editor.cursor, original_cursor);
    assert_eq!(visible(&m), "fn main() {}\n위치\n마지막");
    assert!(m.layout.cells[0].item.spans.len() > 1);
}

#[test]
fn partial_markdown_keeps_valid_source_edges_while_typing() {
    let cases = [
        "\u{feff}# 한글과 🐈 **굵게**\r\n-    [x] 항목\r\n",
        "  > > ~취소~\r\n  > > **외부 [링크](https://a.b)**",
        "**왼쪽**[`]`한글](u) 와 \\* \\\\ _복합_",
        "```rs\r\nlet s = \"\\한글\";\r\n```\r\n끝",
        "|표|열|\n|:-|--:|\n|`y\\|z`|**값**|\n|빈칸|\n",
        "제목\n===\n\n2. [ ] 항목\n   3. [x] 중첩\n",
        "![한국어](<assets/가 나.png>) ![](https://example.invalid)",
        "문장 ***ㅁㅏ***과 👨‍👩‍👦, <https://x.test/임시>",
    ];
    for full in cases {
        let mut m = fixture("");
        for end in full.char_indices().map(|(k, _)| k).chain([full.len()]) {
            let text = &full[..end];
            m.editor.text = text.into();
            m.editor.cursor = end;
            for mode in [Mode::Edit, Mode::Preview] {
                m.prefs.mode = mode;
                layout(&mut m, 90., "", false);
                let [x, y, h] = m.layout.caret(end);
                let hit = m.layout.hit(x, y + h / 2.);
                assert!(text.is_char_boundary(hit));
            }
        }
    }
}

#[test]
fn links_keep_the_full_label_even_if_code_contains_brackets() {
    let mut m = fixture("[`]`와 **본문**](https://x.test/링크) [끝](https://end.test)");
    m.prefs.mode = Mode::Preview;
    layout(&mut m, 320., "", false);
    assert_eq!(visible(&m), "]와 본문 끝");
    assert_eq!(
        m.layout.cells[0].glyphs[0].decor.action,
        Some(Action::Link(0))
    );
    m.editor.text =
        "[![대체](asset.png)](https://x.test) []() [a\\]b](https://y.test) <https://z.test>".into();
    layout(&mut m, 320., "", false);
    assert_eq!(visible(&m), "대체  a]b https://z.test");
    assert_eq!(m.layout.pictures.len(), 1);
    assert_eq!(
        m.layout.cells[0].glyphs[0].decor.action,
        Some(Action::Link(0))
    );
}

#[test]
fn reference_destinations_are_source_only_and_the_label_is_clickable() {
    let mut m = fixture("[예제][id]\n\n[id]: https://example.org/page\n");
    m.prefs.mode = Mode::Preview;
    layout(&mut m, 320., "", false);
    assert_eq!(visible(&m), "예제\n\n");
    assert_eq!(
        m.layout.cells[0].glyphs[0].decor.action,
        Some(Action::Link(0))
    );
    m.prefs.mode = Mode::Edit;
    m.editor.cursor = m.editor.text.find("page").unwrap();
    layout(&mut m, 320., "", false);
    assert!(visible(&m).contains("[id]: https://example.org/page"));
    m.editor.cursor = m.editor.text.find("제").unwrap();
    layout(&mut m, 320., "", false);
    assert_eq!(visible(&m), "[예제][id]\n\n");
}

#[test]
fn source_gutters_and_wrapped_preedit_keep_original_offsets_in_both_modes() {
    use super::layout::Block;
    use crate::state::memo::analysis::Fold;
    let raw = "\u{feff}{\r\n  \"한글\": [\r\n    \"긴 문장 한글 뒤에 따옴표\"\r\n  ]\r\n}";
    let mut m = MemoState::analyzed("한글.json", raw);
    assert!(m.analysis.issue().is_none());
    let at = raw.find("뒤에").unwrap();
    m.editor.cursor = at;
    layout(&mut m, 144., "조합", false);
    let line = &m.layout.cells[2];
    let pre = line.glyphs.iter().find(|g| g.decor.preedit).unwrap();
    assert_eq!(pre.source, at..at);
    assert!(pre.y > line.item.top);
    assert_eq!(m.layout.hit(pre.x + 0.25, pre.y + 1.), at);
    layout(&mut m, 144., "", false);
    let action = m.shortcut(26, true).unwrap();
    assert!(matches!(action, Action::Fold(Fold::Lines(_))));
    m.act(action);
    layout(&mut m, 144., "", false);
    assert!(!visible(&m).contains("뒤에"));
    m.act(m.shortcut(27, true).unwrap());
    layout(&mut m, 144., "", false);
    assert!(visible(&m).contains("뒤에"));
    m.prefs.mode = Mode::Preview;
    layout(&mut m, 144., "", false);
    assert!(visible(&m).contains("한글"));
    assert!(
        m.layout
            .blocks
            .iter()
            .any(|b| matches!(b, Block::Toggle(_, Fold::Branch { .. })))
    );
    assert_eq!(m.editor.text, raw);
    assert!(!m.editor.undo());
}

#[test]
fn compact_table_retains_all_fields_even_if_only_a_header_is_supplied() {
    for raw in ["가,나,다,라,마", "가,나,다,라,마\r\nA,B,C,D,E"] {
        let mut m = MemoState::analyzed("좁은 표.csv", raw);
        m.prefs.mode = Mode::Preview;
        layout(&mut m, 162., "", false);
        assert!(m.layout.cells.iter().all(|cell| cell.item.width > 110.));
        for field in raw.split([',', '\r', '\n']) {
            assert!(visible(&m).contains(field));
        }
        assert_eq!(m.editor.text, raw);
    }
}

#[test]
fn diagnostics_and_keyboard_navigation_use_source_graphemes() {
    use crate::config::UiLanguage::{En, Ko};
    let raw = "{\n  \"한👩‍💻\": ]\n}";
    let mut m = MemoState::analyzed("한글.json", raw);
    let label = super::diagnostic(&m, Ko).unwrap();
    assert!(label.contains("2행 9열"), "{label}");
    assert!(super::diagnostic(&m, En).unwrap().contains("Ln 2 Col 9"));
    m.prefs.mode = Mode::Preview;
    m.input_scroll_max = 500.;
    assert!(m.scroll_preview(109, 150., 20.));
    assert_eq!(m.input_scroll, 130.);
    assert!(m.scroll_preview(107, 150., 20.));
    assert_eq!(m.input_scroll, 500.);
    assert!(m.scroll_preview(102, 150., 20.));
    assert_eq!(m.input_scroll, 0.);
    m.prefs.mode = Mode::Edit;
    m.act(Action::Diagnostic);
    assert_eq!(m.editor.cursor, raw.find(']').unwrap());
    assert_eq!(m.editor.text, raw);
}

#[test]
fn long_csv_keys_are_shown_once_when_a_table_reflows() {
    let key = "한글".repeat(210);
    let raw = format!("{key},항목,열\n{}", "1,2,3\n".repeat(240));
    let mut m = MemoState::analyzed("large.csv", &raw);
    m.prefs.mode = Mode::Preview;
    layout(&mut m, 162., "", false);
    let screen = visible(&m);
    assert_eq!(screen.matches(&key).count(), 1);
    assert_eq!(screen.matches("#1").count(), 241);
    assert_eq!(screen.matches("#3").count(), 241);
    assert_eq!(m.editor.text, raw);
}

#[test]
fn embedded_tree_keeps_one_language_header_and_the_following_paragraph() {
    use super::layout::Block;
    let raw = "처음\n\n\x60\x60\x60json\n{\"한글\":true}\n\x60\x60\x60\n끝";
    let mut m = MemoState::analyzed("note.md", raw);
    layout(&mut m, 240., "", false);
    assert!(
        m.layout
            .blocks
            .iter()
            .any(|b| matches!(b, Block::Header(_, language) if language == "JSON"))
    );
    m.prefs.mode = Mode::Preview;
    layout(&mut m, 240., "", false);
    assert!(
        !m.layout
            .blocks
            .iter()
            .any(|b| matches!(b, Block::Header(..)))
    );
    assert_eq!(visible(&m).matches("JSON").count(), 1);
    assert!(visible(&m).contains("끝"));
    assert_eq!(m.editor.text, raw);
}
