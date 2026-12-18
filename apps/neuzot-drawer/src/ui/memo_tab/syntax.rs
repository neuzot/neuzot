//! Markdown ranges refer to the original UTF-8 bytes, including CRLF.
//! The renderer never serializes events back into the editor.
use crate::state::memo::markdown;
use pulldown_cmark::{CodeBlockKind, Event, Tag, TagEnd};
use std::ops::Range;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Strong,
    Emphasis,
    Strike,
    InlineCode,
    Link,
    Image(String),
    Heading(u8),
    Quote,
    Bullet,
    Number,
    Task(bool),
    Code(String),
    Table,
    Rule,
    Escape,
    Definition,
}

#[derive(Debug)]
pub(super) struct Mark {
    pub source: Range<usize>,
    pub content: Range<usize>,
    pub kind: Kind,
    pub shown: bool,
}

#[derive(Default)]
pub(super) struct Line {
    pub source: Range<usize>,
    pub marks: Vec<usize>,
    pub cells: Vec<Range<usize>>,
    pub head: bool,
}

#[derive(Default)]
pub(super) struct Syntax {
    pub lines: Vec<Line>,
    pub marks: Vec<Mark>,
}

impl Syntax {
    fn line(&self, at: usize) -> usize {
        self.lines
            .partition_point(|line| line.source.start <= at)
            .saturating_sub(1)
    }

    fn add(&mut self, source: Range<usize>, content: Range<usize>, kind: Kind) {
        if source.is_empty() {
            return;
        }
        let first = self.line(source.start);
        let last = self.line(source.end - 1);
        for line in &mut self.lines[first..=last] {
            line.marks.push(self.marks.len());
        }
        self.marks.push(Mark {
            source,
            content,
            kind,
            shown: false,
        });
    }

    fn surround(&mut self, source: Range<usize>, count: usize, kind: Kind) {
        if source.len() >= count * 2 {
            self.add(
                source.clone(),
                source.start + count..source.end - count,
                kind,
            );
        }
    }

    pub fn parse(text: &str) -> Self {
        let mut doc = Self::default();
        let mut offset = 0;
        for line in text.split('\n') {
            let end = offset + line.strip_suffix('\r').unwrap_or(line).len();
            doc.lines.push(Line {
                source: offset..end,
                ..Line::default()
            });
            offset += line.len() + 1;
        }
        let mut table_row = 0;
        let mut images = Vec::new();
        let mut previous_end = 0;
        let parser = markdown::parse(text);
        for (_, def) in parser.reference_definitions().iter() {
            let start = def.span.start;
            let end = start + text[def.span.clone()].trim_end_matches(['\r', '\n']).len();
            doc.add(start..end, end..end, Kind::Definition);
        }
        for (event, bytes) in parser.into_offset_iter() {
            let child_end = std::mem::replace(&mut previous_end, bytes.end);
            let start = bytes.start;
            let raw = text[bytes].trim_end_matches(['\n', '\r']);
            let end = start + raw.len();
            let source = start..end;
            let line = doc.line(start);
            match event {
                Event::Start(Tag::Strong) => doc.surround(source, 2, Kind::Strong),
                Event::Start(Tag::Emphasis) => doc.surround(source, 1, Kind::Emphasis),
                Event::Start(Tag::Strikethrough) => {
                    let count = if raw.starts_with("~~") { 2 } else { 1 };
                    doc.surround(source, count, Kind::Strike);
                }
                Event::Code(_) => {
                    let ticks = raw.len() - raw.trim_start_matches('`').len();
                    doc.surround(source, ticks, Kind::InlineCode);
                }
                Event::Start(Tag::Image { dest_url, .. }) => {
                    images.push(dest_url.into_string());
                }
                Event::End(TagEnd::Link) if raw.starts_with('<') => {
                    doc.surround(source, 1, Kind::Link);
                }
                Event::End(tag @ (TagEnd::Link | TagEnd::Image)) => {
                    // The parser has already matched the label, including nested
                    // images, escapes and ']' inside inline code. Its final child
                    // ends at the closing bracket. An empty label has no child.
                    let (left, kind) = if tag == TagEnd::Image {
                        (start + 2, Kind::Image(images.pop().unwrap()))
                    } else {
                        (start + 1, Kind::Link)
                    };
                    let right = if child_end < end { child_end } else { left };
                    doc.add(source, left..right, kind);
                }
                Event::Start(Tag::Heading { level, .. }) => {
                    let (left, right) = if raw.starts_with('#') {
                        let tail = raw.trim_start_matches('#').trim_start();
                        let bare = tail.trim_end().trim_end_matches('#');
                        let content = if bare.ends_with(char::is_whitespace) || bare.is_empty() {
                            bare.trim_end()
                        } else {
                            tail
                        };
                        let left = end - tail.len();
                        (left, left + content.len())
                    } else {
                        (
                            start,
                            start + raw.rsplit_once('\n').map_or(raw, |p| p.0).trim_end().len(),
                        )
                    };
                    doc.add(source, left..right, Kind::Heading(level as u8));
                }
                Event::Start(Tag::BlockQuote(_)) => {
                    let last = doc.line(end.saturating_sub(1));
                    for row in line..=last {
                        let range = doc.lines[row].source.clone();
                        let begin = range.start.max(start);
                        if begin >= range.end {
                            continue;
                        }
                        let trimmed = text[begin..range.end].trim_start();
                        if let Some(rest) = trimmed.strip_prefix('>') {
                            let at = range.end - trimmed.len();
                            let body = range.end - rest.strip_prefix(' ').unwrap_or(rest).len();
                            doc.add(at..range.end, body..range.end, Kind::Quote);
                        }
                    }
                }
                Event::Start(Tag::Item) => {
                    let end = doc.lines[line].source.end;
                    let marker = text[start..end].split_whitespace().next().unwrap_or("");
                    let kind = if marker.starts_with(|c: char| c.is_ascii_digit()) {
                        Kind::Number
                    } else {
                        Kind::Bullet
                    };
                    doc.add(start..end, start + marker.len()..end, kind);
                }
                Event::TaskListMarker(done) => {
                    // An offset range may include indentation before the '['.
                    doc.add(end - 3..end, end..end, Kind::Task(done));
                }
                Event::Start(Tag::CodeBlock(block)) => {
                    let (content, language) = match block {
                        CodeBlockKind::Indented => (source.clone(), String::new()),
                        CodeBlockKind::Fenced(info) => {
                            let left = raw.find('\n').map_or(end, |i| start + i + 1);
                            let fence = raw.as_bytes()[0];
                            let width = raw.bytes().take_while(|&c| c == fence).count();
                            let right = raw
                                .rsplit_once('\n')
                                .and_then(|(_, last)| {
                                    let close = last.trim();
                                    (close.len() >= width && close.bytes().all(|c| c == fence))
                                        .then_some(end - last.len())
                                })
                                .unwrap_or(end);
                            (
                                left..right.max(left),
                                info.split_whitespace().next().unwrap_or("").to_owned(),
                            )
                        }
                    };
                    doc.add(source, content, Kind::Code(language));
                }
                Event::Start(Tag::Table(_)) => doc.add(source.clone(), source, Kind::Table),
                Event::Start(Tag::TableHead | Tag::TableRow) => {
                    table_row = line;
                    doc.lines[line].head = matches!(event, Event::Start(Tag::TableHead));
                }
                Event::Start(Tag::TableCell) => {
                    let row = &mut doc.lines[table_row];
                    let left = (end - raw.trim_start().len()).min(row.source.end);
                    let right = (start + raw.trim_end().len()).min(row.source.end).max(left);
                    row.cells.push(left..right);
                }
                Event::Rule => doc.add(source, end..end, Kind::Rule),
                Event::Text(s)
                    if start > 0
                        && text.as_bytes()[start - 1] == b'\\'
                        && raw.starts_with(|c: char| c.is_ascii_punctuation())
                        && s.starts_with(|c: char| c.is_ascii_punctuation())
                        && !doc.lines[line]
                            .marks
                            .iter()
                            .any(|&m| matches!(doc.marks[m].kind, Kind::Code(_))) =>
                {
                    doc.add(start - 1..start + 1, start..start + 1, Kind::Escape);
                }
                _ => {}
            }
        }
        doc
    }

    // A move within the same format changes only the caret. There is no
    // reason to run the Markdown parser or reflow any rows in that case.
    pub fn at(&self, cursor: usize) -> Option<usize> {
        let row = &self.lines[self.line(cursor)];
        row.marks
            .iter()
            .copied()
            .rev()
            .filter(|&i| {
                let m = &self.marks[i];
                m.source.contains(&cursor) || (m.source.end == cursor && row.source.end == cursor)
            })
            .min_by_key(|&i| self.marks[i].source.len())
    }

    pub fn expose(&mut self, all: bool, active: Option<usize>) {
        for mark in &mut self.marks {
            mark.shown = all;
        }
        let Some(i) = active else {
            return;
        };
        self.marks[i].shown = true;
        let list = |kind: &Kind| matches!(kind, Kind::Bullet | Kind::Number | Kind::Task(_));
        if list(&self.marks[i].kind) {
            let row = &self.lines[self.line(self.marks[i].source.start)];
            for &j in &row.marks {
                if list(&self.marks[j].kind) {
                    self.marks[j].shown = true;
                }
            }
        }
    }
}
