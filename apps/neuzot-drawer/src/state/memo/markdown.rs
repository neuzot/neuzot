use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};
use rice_input::InputBuffer;

pub(crate) fn parse(text: &str) -> Parser<'_> {
    Parser::new_ext(
        text,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
    )
}

/// The parser's range includes the opening and closing fence. Both the
/// renderer and the language tools use the same range for the inner source.
#[derive(Debug, Clone)]
pub(crate) struct Fence {
    pub source: std::ops::Range<usize>,
    pub content: std::ops::Range<usize>,
    pub language: String,
}

impl Fence {
    pub fn covers(&self, at: usize) -> bool {
        self.source.start <= at && at <= self.source.end
    }
}

pub(crate) fn fence(text: &str, bytes: std::ops::Range<usize>, info: &str) -> Fence {
    let start = bytes.start;
    let raw = text[bytes].trim_end_matches(['\n', '\r']);
    let end = start + raw.len();
    let left = raw.find('\n').map_or(end, |n| start + n + 1);
    let delimiter = raw.as_bytes().first().copied().unwrap_or(b'`');
    let width = raw.bytes().take_while(|&c| c == delimiter).count();
    let right = raw
        .rsplit_once('\n')
        .and_then(|(_, last)| {
            let close = last.trim();
            (close.len() >= width && close.bytes().all(|c| c == delimiter))
                .then_some(end - last.len())
        })
        .unwrap_or(end);
    Fence {
        source: start..end,
        content: left..right.max(left),
        language: info.split_whitespace().next().unwrap_or("").to_owned(),
    }
}

pub(crate) fn fences(text: &str) -> impl Iterator<Item = Fence> + '_ {
    parse(text)
        .into_offset_iter()
        .filter_map(move |(event, bytes)| {
            if let Event::Start(Tag::CodeBlock(pulldown_cmark::CodeBlockKind::Fenced(info))) = event
            {
                Some(fence(text, bytes, &info))
            } else {
                None
            }
        })
}

pub(super) fn summary(text: &str) -> (String, String) {
    let mut title = String::new();
    let mut line = String::new();
    for event in parse(text) {
        match event {
            Event::Text(s) | Event::Code(s) => {
                for part in s.split_inclusive('\n') {
                    line.push_str(part);
                    if part.ends_with('\n') {
                        if !line.trim().is_empty() {
                            if !title.is_empty() {
                                return (title, line.trim().to_owned());
                            }
                            title = line.trim().to_owned();
                        }
                        line.clear();
                    }
                }
            }
            Event::End(TagEnd::TableCell) => line.push(' '),
            Event::SoftBreak
            | Event::HardBreak
            | Event::End(
                TagEnd::Heading(_)
                | TagEnd::Paragraph
                | TagEnd::Item
                | TagEnd::TableRow
                | TagEnd::TableHead
                | TagEnd::CodeBlock
                | TagEnd::BlockQuote(_),
            ) => {
                if !line.trim().is_empty() {
                    if !title.is_empty() {
                        break;
                    }
                    title = line.trim().to_owned();
                }
                line.clear();
            }
            _ => {}
        }
    }
    if title.is_empty() {
        (line.trim().to_owned(), String::new())
    } else {
        (title, line.trim().to_owned())
    }
}

// Click targets can outlive a relayout or an external refresh. Authorize the
// exact marker in the current source before making preview's only mutation.
pub(super) fn toggle_task(input: &mut InputBuffer, start: usize) {
    let Some(checked) =
        parse(&input.text)
            .into_offset_iter()
            .find_map(|(event, bytes)| match event {
                Event::TaskListMarker(checked) if bytes.end.checked_sub(3) == Some(start) => {
                    Some(checked)
                }
                _ => None,
            })
    else {
        return;
    };
    input.push_undo();
    input
        .text
        .replace_range(start + 1..start + 2, if checked { " " } else { "x" });
}

pub(crate) fn link(text: &str, start: usize) -> Option<String> {
    parse(text).into_offset_iter().find_map(|(event, range)| {
        let Event::Start(Tag::Link {
            link_type,
            dest_url,
            ..
        }) = event
        else {
            return None;
        };
        if range.start != start || dest_url.chars().any(char::is_control) {
            return None;
        }
        let url = if link_type == LinkType::Email {
            format!("mailto:{dest_url}")
        } else {
            dest_url.into_string()
        };
        let scheme = url.split_once(':')?.0.to_ascii_lowercase();
        matches!(scheme.as_str(), "http" | "https" | "mailto").then_some(url)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_title_and_body_keep_nested_label_text() {
        assert_eq!(
            summary("# **한글** [제목](https://example.org)\r\n\r\n- [x] ~~끝~~ *내용*"),
            ("한글 제목".into(), "끝 내용".into())
        );
        assert_eq!(
            summary("**첫 줄**\n둘째 줄\n셋째 줄"),
            ("첫 줄".into(), "둘째 줄".into())
        );
        assert_eq!(
            summary("```rs\r\n첫 줄\r\n둘째 줄\r\n```"),
            ("첫 줄".into(), "둘째 줄".into())
        );
        assert_eq!(
            summary("![사진](assets/file.png)"),
            ("사진".into(), String::new())
        );
    }

    #[test]
    fn preview_rechecks_source_before_clicks() {
        let mut b = InputBuffer::new();
        b.text = "- [ ] 한글\r\n\r\n    [ ]".into();
        b.cursor = b.text.len();
        b.sel_anchor = Some(1);
        let original = b.text.clone();
        toggle_task(&mut b, 2);
        toggle_task(&mut b, original.rfind('[').unwrap());
        assert_eq!(b.text, original.replacen("[ ]", "[x]", 1));
        assert_eq!((b.cursor, b.sel_anchor), (original.len(), Some(1)));
        toggle_task(&mut b, 2);
        assert_eq!(b.text, original);
        assert_eq!(
            link("[한글](https://example.org/a(b))", 0).as_deref(),
            Some("https://example.org/a(b)")
        );
        assert_eq!(link("[x](javascript:foo)", 0), None);
        assert_eq!(link("![x](https://example.org/x.png)", 0), None);
    }
}
