use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, Tag};
use rice_input::{InputBuffer, clamp_cursor};

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) enum Format {
    Bold,
    Italic,
    Strike,
    Code,
    Link,
    Heading,
    Task,
}

fn boundary(text: &str, p: usize, forward: bool) -> usize {
    let p = clamp_cursor(text, p);
    if text[..p].ends_with('\r') && text[p..].starts_with('\n') {
        if forward { p + 1 } else { p - 1 }
    } else {
        p
    }
}

pub(super) fn selection(b: &InputBuffer) -> Range<usize> {
    let position = |p| boundary(&b.text, p, false);
    let cursor = position(b.cursor);
    let anchor = b.sel_anchor.map_or(cursor, position);
    cursor.min(anchor)..cursor.max(anchor)
}

pub(super) fn replace(b: &mut InputBuffer, old: Range<usize>, new: &str, selected: Range<usize>) {
    let backwards = b.sel_anchor.is_some_and(|a| a > b.cursor);
    b.push_undo();
    b.text.replace_range(old, new);
    b.cursor = if backwards {
        selected.start
    } else {
        selected.end
    };
    b.sel_anchor = (!selected.is_empty()).then_some(if backwards {
        selected.end
    } else {
        selected.start
    });
}

pub(crate) fn format(b: &mut InputBuffer, kind: Format) {
    match kind {
        Format::Heading => {
            edit_lines(b, |_, line| {
                let at = indent_len(line);
                let body = &line[at..];
                let hashes = body.len() - body.trim_start_matches('#').len();
                if (1..=6).contains(&hashes) && separated(&body[hashes..]) {
                    Some((at..at + hashes + indent_len(&body[hashes..]), String::new()))
                } else {
                    Some((at..at, "# ".into()))
                }
            });
        }
        Format::Task => {
            edit_lines(b, |_, line| {
                let Some(item) = Item::parse(line) else {
                    let at = indent_len(line);
                    return Some((at..at, "- [ ] ".into()));
                };
                if let Some(at) = item.check {
                    let mark = if line.as_bytes()[at] == b' ' {
                        "x"
                    } else {
                        " "
                    };
                    Some((at..at + 1, mark.into()))
                } else {
                    let prefix = if item.body == item.indent + item.marker.len() {
                        " [ ] "
                    } else {
                        "[ ] "
                    };
                    Some((item.body..item.body, prefix.into()))
                }
            });
        }
        Format::Link => {
            let r = selection(b);
            if b.text[..r.start].ends_with('[') && b.text[r.end..].starts_with("]()") {
                b.cursor = r.end + 2;
                b.sel_anchor = None;
                return;
            }
            if b.text[..r.start].ends_with("](") && b.text[r.end..].starts_with(')') {
                return;
            }
            let link = format!("[{}]()", &b.text[r.clone()]);
            let dest = r.start + link.len() - 1;
            replace(b, r, &link, dest..dest);
        }
        Format::Bold => wrap(b, "**"),
        Format::Italic => wrap(b, "*"),
        Format::Strike => wrap(b, "~~"),
        Format::Code => wrap(b, "`"),
    }
}

fn wrap(b: &mut InputBuffer, mark: &str) {
    let mut r = selection(b);
    let source = &b.text[r.clone()];
    if !source.trim().is_empty() {
        r.start += source.len() - source.trim_start().len();
        r.end -= source.len() - source.trim_end().len();
    }
    let body = &b.text[r.clone()];
    if let Some(inner) = body.strip_prefix(mark).and_then(|s| s.strip_suffix(mark))
        && !inner.is_empty()
        && inner.trim() == inner
        && !inner.contains(mark)
    {
        let plain = inner.to_owned();
        let selected = r.start..r.start + plain.len();
        replace(b, r, &plain, selected);
        return;
    }
    let ticks;
    let pad = mark == "`" && (body.starts_with('`') || body.ends_with('`'));
    let mark = if mark == "`" {
        let longest = body.split(|c| c != '`').map(str::len).max().unwrap_or(0);
        ticks = "`".repeat(longest + 1);
        &ticks[..]
    } else {
        mark
    };
    let space = if pad { " " } else { "" };
    let before = &b.text[..r.start];
    let after = &b.text[r.end..];
    let left = format!("{mark}{space}");
    let right = format!("{space}{mark}");
    // A single star toggles emphasis in ***text*** but leaves **text** intact.
    let stars = before.len() - before.trim_end_matches('*').len();
    if before.ends_with(&left) && after.starts_with(&right) && (mark != "*" || stars % 2 == 1) {
        let start = r.start - left.len();
        let end = r.end + right.len();
        let plain = body.to_owned();
        replace(b, start..end, &plain, start..start + plain.len());
    } else {
        let wrapped = format!("{left}{body}{right}");
        let start = r.start + left.len();
        let end = start + body.len();
        replace(b, r, &wrapped, start..end);
    }
}

fn indent_len(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}

fn separated(rest: &str) -> bool {
    rest.is_empty() || rest.starts_with([' ', '\t'])
}

struct Item<'a> {
    indent: usize,
    marker: &'a str,
    check: Option<usize>,
    body: usize,
}

impl<'a> Item<'a> {
    fn parse(line: &'a str) -> Option<Self> {
        let indent = indent_len(line);
        let rest = &line[indent..];
        let n = if rest.starts_with(['-', '*', '+']) {
            1
        } else {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            if !(1..=9).contains(&digits) || !rest[digits..].starts_with(['.', ')']) {
                return None;
            }
            digits + 1
        };
        if !separated(&rest[n..]) {
            return None;
        }
        let mut body = indent + n + indent_len(&rest[n..]);
        let check = if matches!(line.get(body..body + 3), Some("[ ]" | "[x]" | "[X]"))
            && separated(&line[body + 3..])
        {
            let at = body + 1;
            body += 3 + indent_len(&line[body + 3..]);
            Some(at)
        } else {
            None
        };
        Some(Self {
            indent,
            marker: &rest[..n],
            check,
            body,
        })
    }

    fn continuation(&self, line: &str) -> String {
        let mut next = line[..self.body].to_owned();
        if let Some(at) = self.check {
            next.replace_range(at..at + 1, " ");
        }
        if self.marker.len() > 1 {
            let width = self.marker.len() - 1;
            // Ordered markers have at most nine digits in CommonMark.
            let number = (self.marker[..width].parse::<u32>().unwrap() + 1).min(999_999_999);
            next.replace_range(
                self.indent..self.indent + width,
                &format!("{number:0width$}"),
            );
        }
        next
    }
}

fn protected(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    super::markdown::parse(text)
        .into_offset_iter()
        .filter_map(|(event, r)| {
            matches!(
                event,
                Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_))) | Event::Rule
            )
            .then_some(r)
        })
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |i| at + i)
}

// This editor keeps original line endings. A CRLF occupies two bytes but
// has no caret stop between them, even for horizontal motion and deletion.
pub(crate) fn skip_crlf(b: &mut InputBuffer, forward: bool) {
    b.cursor = boundary(&b.text, b.cursor, forward);
}

pub(crate) fn select_crlf(b: &mut InputBuffer, forward: bool) {
    if b.selection_range().is_some() {
        return;
    }
    if forward && b.text[b.cursor..].starts_with("\r\n") {
        b.sel_anchor = Some(b.cursor + 2);
    } else if !forward && b.text[..b.cursor].ends_with("\r\n") {
        b.sel_anchor = Some(b.cursor - 2);
    }
}

fn newline(text: &str, start: usize, end: usize) -> &'static str {
    if (end < text.len() && text[..end].ends_with('\r'))
        || (end == text.len() && text[..start].ends_with("\r\n"))
    {
        "\r\n"
    } else {
        "\n"
    }
}

pub(crate) fn enter(b: &mut InputBuffer, shift: bool) {
    if !shift && list_enter(b) {
        return;
    }
    let r = selection(b);
    let br = newline(
        &b.text,
        line_start(&b.text, r.start),
        line_end(&b.text, r.start),
    );
    let at = r.start + br.len();
    replace(b, r, br, at..at);
}

fn list_enter(b: &mut InputBuffer) -> bool {
    let r = selection(b);
    let start = line_start(&b.text, r.start);
    let end = line_end(&b.text, r.start);
    let raw = &b.text[start..end];
    let line = raw.strip_suffix('\r').unwrap_or(raw);
    let Some(item) = Item::parse(line) else {
        return false;
    };
    if r.start < start + item.body || protected(&b.text[..end]).any(|block| block.end > start) {
        return false;
    }
    if r.is_empty() && line[item.body..].trim().is_empty() {
        let empty = start..start + line.len();
        replace(b, empty, "", start..start);
    } else {
        let newline = newline(&b.text, start, end);
        let next = format!("{newline}{}", item.continuation(line));
        let cursor = r.start + next.len();
        replace(b, r, &next, cursor..cursor);
    }
    true
}

pub(crate) fn indent(b: &mut InputBuffer, outdent: bool) -> bool {
    let mut width = None;
    edit_lines(b, |before, line| {
        let item = Item::parse(line)?;
        let step = *width.get_or_insert_with(|| {
            let previous = before
                .lines()
                .rev()
                .map_while(Item::parse)
                .find(|p| p.indent < item.indent || (!outdent && p.indent == item.indent));
            match previous {
                Some(p) if outdent => (item.indent - p.indent).min(p.marker.len() + 1),
                Some(p) => p.marker.len() + 1,
                _ => item.marker.len() + 1,
            }
        });
        if outdent {
            let spaces = line[..item.indent]
                .bytes()
                .take_while(|&c| c == b' ')
                .count();
            let n = if line.starts_with('\t') {
                1
            } else {
                step.min(spaces)
            };
            (n != 0).then_some((0..n, String::new()))
        } else {
            Some((0..0, " ".repeat(step)))
        }
    })
}

fn edit_lines(
    b: &mut InputBuffer,
    change: impl FnMut(&str, &str) -> Option<(Range<usize>, String)>,
) -> bool {
    transform_lines(b, true, change)
}

fn transform_lines(
    b: &mut InputBuffer,
    markdown: bool,
    mut change: impl FnMut(&str, &str) -> Option<(Range<usize>, String)>,
) -> bool {
    let mut selected = selection(b);
    let first = line_start(&b.text, selected.start);
    let last = if !selected.is_empty() && b.text[..selected.end].ends_with('\n') {
        selected.end - 1
    } else {
        line_end(&b.text, selected.end)
    };
    let mut blocks = protected(if markdown { &b.text[..last] } else { "" }).peekable();
    let mut output = String::new();
    let mut copied = first;
    let mut pos = first;
    for raw in b.text[first..last].split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        while blocks.peek().is_some_and(|block| block.end <= pos) {
            blocks.next();
        }
        if blocks
            .peek()
            .is_none_or(|block| block.start > pos + line.len())
            && (selected.is_empty() || !line.trim().is_empty())
            && let Some((range, insert)) = change(&b.text[..pos], line)
        {
            output.push_str(&b.text[copied..pos + range.start]);
            let at = first + output.len();
            for point in [&mut selected.start, &mut selected.end] {
                if *point >= at && range.len() != insert.len() {
                    *point = at + insert.len() + (*point - at).saturating_sub(range.len());
                }
            }
            output.push_str(&insert);
            copied = pos + range.end;
        }
        pos += raw.len() + 1;
    }
    drop(blocks);
    if copied == first && output.is_empty() {
        return false;
    }
    replace(b, first..copied, &output, selected);
    true
}

pub(crate) fn code_enter(b: &mut InputBuffer) {
    let selected = selection(b);
    let start = line_start(&b.text, selected.start);
    let br = newline(&b.text, start, line_end(&b.text, selected.start));
    let line = &b.text[start..selected.start];
    let inserted = format!("{br}{}", &line[..indent_len(line)]);
    let at = selected.start + inserted.len();
    replace(b, selected, &inserted, at..at);
}

pub(crate) fn code_indent(b: &mut InputBuffer, outdent: bool) -> bool {
    if !outdent && b.selection_range().is_none() {
        let at = b.cursor;
        replace(b, at..at, "  ", at + 2..at + 2);
        return true;
    }
    transform_lines(b, false, |_, line| {
        if !outdent {
            return Some((0..0, "  ".into()));
        }
        let n = if line.starts_with('\t') {
            1
        } else {
            line.bytes().take(2).take_while(|&c| c == b' ').count()
        };
        (n > 0).then_some((0..n, String::new()))
    })
}

pub(super) fn fence(b: &mut InputBuffer, format: neuzot_formats::Format) {
    let range = selection(b);
    let s = &b.text[range.clone()];
    let n = s.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let ticks = "`".repeat((n + 1).max(3));
    let line = line_start(&b.text, range.start);
    let br = newline(&b.text, line, line_end(&b.text, range.start));
    let before = if line == range.start { "" } else { br };
    let after = if range.end == b.text.len() || b.text[range.end..].starts_with(['\n', '\r']) {
        ""
    } else {
        br
    };
    let mut wrapped = format!("{before}{ticks}{}{br}", format.fence());
    let start = range.start + wrapped.len();
    wrapped.push_str(s);
    if !s.ends_with('\n') {
        wrapped.push_str(br);
    }
    wrapped.push_str(&ticks);
    wrapped.push_str(after);
    replace(b, range, &wrapped, start..start + s.len());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buffer(marked: &str) -> InputBuffer {
        let mut b = InputBuffer::new();
        for ch in marked.chars() {
            match ch {
                '|' => b.cursor = b.text.len(),
                '^' => b.sel_anchor = Some(b.text.len()),
                _ => b.text.push(ch),
            }
        }
        b
    }

    fn expect(b: &InputBuffer, marked: &str) {
        let expected = buffer(marked);
        assert_eq!(b.text, expected.text);
        assert_eq!(
            (b.cursor, b.sel_anchor),
            (expected.cursor, expected.sel_anchor),
            "{marked}"
        );
    }

    #[test]
    fn line_end_motion_deletion_and_insertion_keep_crlf_whole() {
        let mut b = buffer("|첫째\r\n둘째");
        b.move_end(false);
        skip_crlf(&mut b, false);
        expect(&b, "첫째|\r\n둘째");
        b.move_right(true);
        skip_crlf(&mut b, true);
        expect(&b, "첫째^\r\n|둘째");
        b.sel_anchor = None;
        select_crlf(&mut b, false);
        b.backspace();
        expect(&b, "첫째|둘째");
        assert!(b.undo());
        enter(&mut b, true);
        expect(&b, "첫째\r\n\r\n|둘째");
        b.move_left(false);
        skip_crlf(&mut b, false);
        select_crlf(&mut b, true);
        b.delete_forward();
        expect(&b, "첫째\r\n|둘째");
    }

    #[test]
    fn repeated_inline_format_preserves_a_backwards_utf8_selection() {
        for (kind, wrapped) in [
            (Format::Bold, "앞 **|한글🐾^** 뒤"),
            (Format::Italic, "앞 *|한글🐾^* 뒤"),
            (Format::Strike, "앞 ~~|한글🐾^~~ 뒤"),
            (Format::Code, "앞 `|한글🐾^` 뒤"),
        ] {
            let original = "앞 |한글🐾^ 뒤";
            let mut b = buffer(original);
            format(&mut b, kind);
            expect(&b, wrapped);
            format(&mut b, kind);
            expect(&b, original);
            assert!(b.undo());
            assert_eq!(b.text, buffer(wrapped).text);
            assert!(b.undo());
            expect(&b, "앞 |한글🐾 뒤");
            assert!(!b.undo());
        }
    }

    #[test]
    fn stale_byte_offsets_are_clamped_and_italic_keeps_bold() {
        let mut b = buffer("가나다");
        b.cursor = usize::MAX;
        b.sel_anchor = Some(2);
        b.preedit = "음".into();
        format(&mut b, Format::Bold);
        expect(&b, "**^가나다|**");
        assert_eq!(b.preedit, "음");
        format(&mut b, Format::Italic);
        expect(&b, "***^가나다|***");
        format(&mut b, Format::Italic);
        expect(&b, "**^가나다|**");
    }

    #[test]
    fn selecting_the_markers_also_toggles_formatting() {
        let mut b = buffer("앞 |**한글**^ 뒤");
        format(&mut b, Format::Bold);
        expect(&b, "앞 |한글^ 뒤");
        let mut b = buffer("^**한글**|");
        format(&mut b, Format::Italic);
        expect(&b, "*^**한글**|*");
    }

    #[test]
    fn inline_format_keeps_soft_breaks_and_outer_whitespace() {
        let mut b = buffer("|  가\r\n나 \r\n^끝");
        format(&mut b, Format::Bold);
        expect(&b, "  **|가\r\n나^** \r\n끝");
        format(&mut b, Format::Bold);
        expect(&b, "  |가\r\n나^ \r\n끝");
    }

    #[test]
    fn empty_pair_is_ready_to_type_and_code_can_contain_backticks() {
        let mut b = buffer("한|글");
        format(&mut b, Format::Bold);
        expect(&b, "한**|**글");
        format(&mut b, Format::Bold);
        expect(&b, "한|글");

        let mut b = buffer("예시 ^a`b`|");
        format(&mut b, Format::Code);
        expect(&b, "예시 `` ^a`b`| ``");
        format(&mut b, Format::Code);
        expect(&b, "예시 ^a`b`|");
    }

    #[test]
    fn link_places_caret_in_the_empty_destination() {
        let mut b = buffer("앞 |참고 문서^ 뒤");
        format(&mut b, Format::Link);
        expect(&b, "앞 [참고 문서](|) 뒤");
        format(&mut b, Format::Link);
        b.insert_text("https://example.invalid");
        expect(&b, "앞 [참고 문서](https://example.invalid|) 뒤");
        assert!(b.undo());
        assert!(b.undo());
        expect(&b, "앞 |참고 문서 뒤");

        let mut b = buffer("[^기존 링크|]()");
        format(&mut b, Format::Link);
        expect(&b, "[기존 링크](|)");
        assert!(!b.undo());
    }

    #[test]
    fn heading_skips_blank_and_unselected_lines_and_undo_is_atomic() {
        let mut b = buffer("  |제목\r\n\r\n다음\r\n^원문");
        format(&mut b, Format::Heading);
        expect(&b, "  # |제목\r\n\r\n# 다음\r\n^원문");
        assert!(b.undo());
        expect(&b, "  |제목\r\n\r\n다음\r\n원문");
        assert!(!b.undo());

        let mut b = buffer("### 제목|");
        format(&mut b, Format::Heading);
        expect(&b, "제목|");
    }

    #[test]
    fn task_adds_a_box_or_flips_existing_boxes_without_changing_list_style() {
        let mut b = buffer("^계획\n  9) 검토\n  + [X] 완료\n- [ ] 진행|\n보존");
        format(&mut b, Format::Task);
        expect(
            &b,
            "- [ ] ^계획\n  9) [ ] 검토\n  + [ ] 완료\n- [x] 진행|\n보존",
        );
        format(&mut b, Format::Task);
        expect(
            &b,
            "- [x] ^계획\n  9) [x] 검토\n  + [x] 완료\n- [ ] 진행|\n보존",
        );

        let mut b = buffer("|");
        format(&mut b, Format::Task);
        expect(&b, "- [ ] |");

        let mut b = buffer("- [^ |] 확인");
        format(&mut b, Format::Task);
        expect(&b, "- [^x|] 확인");
    }

    #[test]
    fn enter_continues_numbered_tasks_and_replaces_the_selection() {
        for (before, after) in [
            ("  009) [X] 여행|계획", "  009) [X] 여행\n  010) [ ] |계획"),
            ("1. 첫째\r\n2. 둘째|", "1. 첫째\r\n2. 둘째\r\n3. |"),
            ("\t+ [x] 조사\r|\n끝", "\t+ [x] 조사\r\n\t+ [ ] |\r\n끝"),
            ("- 앞|🚲한글^뒤", "- 앞\n- |뒤"),
            ("* [참조](URL)|", "* [참조](URL)\n* |"),
        ] {
            let mut b = buffer(before);
            assert!(list_enter(&mut b), "{before}");
            expect(&b, after);
            assert!(b.undo());
            assert_eq!(b.text, buffer(before).text);
            assert!(!b.undo());
        }
    }

    #[test]
    fn enter_on_an_empty_item_exits_in_place() {
        for item in ["- ", "  * [ ] ", "  7. [X]", "+\t", "3)   "] {
            let mut b = buffer(&format!("위\r\n{item}|\r\n아래"));
            assert!(list_enter(&mut b));
            expect(&b, "위\r\n|\r\n아래");
            assert!(!list_enter(&mut b));
        }
    }

    #[test]
    fn tab_moves_a_selected_subtree_and_shift_tab_reverses_it() {
        let original = "1. 부모\r\n|2. 자식\r\n   - [x] 손자\r\n^3. 다음";
        let mut b = buffer(original);
        assert!(indent(&mut b, false));
        expect(&b, "1. 부모\r\n   |2. 자식\r\n      - [x] 손자\r\n^3. 다음");
        assert!(indent(&mut b, true));
        expect(&b, original);
        assert!(b.undo());
        assert!(b.undo());
        assert_eq!(b.text, buffer(original).text);
        assert!(!b.undo());
    }

    #[test]
    fn shift_tab_removes_one_level_per_press() {
        let mut b = buffer("- 부모\n- 자식|");
        assert!(indent(&mut b, false));
        assert!(indent(&mut b, false));
        expect(&b, "- 부모\n    - 자식|");
        assert!(indent(&mut b, true));
        expect(&b, "- 부모\n  - 자식|");
        assert!(indent(&mut b, true));
        expect(&b, "- 부모\n- 자식|");
        assert!(!indent(&mut b, true));
    }

    #[test]
    fn enter_and_tab_ignore_prose_rules_and_fenced_examples() {
        for text in [
            "일반 문단|",
            "*강조*|",
            "-아님|",
            "1234567890. 숫자|",
            "2.3 값|",
            "  - - -|",
            "~~~\n- [x] 코드|\n~~~",
            "````rust\n```\n  + 코드|\n````",
            "- ```rust|\n  코드\n  ```",
        ] {
            let mut b = buffer(text);
            assert!(!list_enter(&mut b), "{text}");
            assert!(!indent(&mut b, false), "{text}");
            assert!(!indent(&mut b, true), "{text}");
            expect(&b, text);
            assert!(!b.undo());
        }
    }

    #[test]
    fn mixed_selection_only_indents_actual_list_lines() {
        let mut b = buffer("^본문\n- 목록\n~~~\n- 예제\n~~~\n+ 뒤|");
        assert!(indent(&mut b, false));
        expect(&b, "^본문\n  - 목록\n~~~\n- 예제\n~~~\n  + 뒤|");
        assert!(b.undo());
        expect(&b, "본문\n- 목록\n~~~\n- 예제\n~~~\n+ 뒤|");
        assert!(!b.undo());
    }
}
