use super::syntax::{Kind, Line, Mark, Syntax};
use crate::renderer::{TextAlign, TextItem, TextSpan};
use crate::state::memo::Action;
use crate::theme::Theme;
use crate::ui::markdown::{basic_code_spans, tokens};
use std::ops::Range;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Decoration {
    pub checkbox: Option<bool>,
    pub strike: bool,
    pub code: bool,
    pub preedit: bool,
    pub action: Option<Action>,
}

pub(super) struct Piece {
    display: Range<usize>,
    source: Range<usize>,
    replaced: bool,
    decor: Decoration,
}

pub(super) struct Projection {
    pub item: TextItem,
    pieces: Vec<Piece>,
}

#[derive(Default)]
struct Style<'a> {
    color: Option<glyphon::Color>,
    bold: bool,
    italic: bool,
    mono: bool,
    language: Option<&'a str>,
    decoration: Decoration,
    replacement: Option<&'static str>,
}

impl<'a> Style<'a> {
    fn apply(&mut self, mark: &'a Mark, at: usize, task: bool, theme: &Theme) {
        let inside = mark.content.contains(&at);
        match &mark.kind {
            Kind::Strong => self.bold = true,
            Kind::Emphasis => self.italic = true,
            Kind::Strike => self.decoration.strike = inside,
            Kind::InlineCode => {
                self.mono = true;
                self.decoration.code = inside;
            }
            Kind::Link => {
                self.color = Some(theme.text_accent);
                if inside {
                    self.decoration.action = Some(Action::Link(mark.source.start));
                }
            }
            Kind::Image(_) => self.color = Some(theme.text_secondary),
            Kind::Heading(_) => self.bold = true,
            Kind::Quote => self.color = Some(theme.text_secondary),
            Kind::Task(done) => {
                self.color = Some(if *done {
                    theme.text_success
                } else {
                    theme.text_accent
                });
                self.decoration.action = Some(Action::Task(mark.source.start));
                self.bold = true;
                if !mark.shown {
                    // Reserve one em and draw the check ourselves. Some CJK
                    // fonts provide a blank glyph for the checked ballot box.
                    self.decoration.checkbox = Some(*done);
                    self.replacement = Some("\u{3000}");
                }
                return;
            }
            Kind::Code(language) if inside => self.language = Some(language),
            Kind::Table if mark.shown => self.mono = true,
            _ => {}
        }
        if !inside {
            self.color = Some(theme.text_secondary);
            if !mark.shown {
                self.replacement = Some(match mark.kind {
                    Kind::Bullet if !task => "•",
                    Kind::Number => {
                        self.color = Some(theme.text_accent);
                        self.bold = true;
                        return;
                    }
                    _ => "",
                });
                if mark.kind == Kind::Bullet {
                    self.color = Some(theme.text_accent);
                    self.bold = true;
                }
            }
        }
    }
}

pub(super) struct Source<'a> {
    pub text: &'a str,
    pub syntax: &'a Syntax,
    pub analysis: &'a crate::state::memo::analysis::Workspace,
    pub theme: &'a Theme,
    pub composition: Option<(usize, &'a str)>,
}

impl Source<'_> {
    pub fn project(&self, line: &Line, bytes: Range<usize>, width: f32, fs: f32) -> Projection {
        let mut out = Projection {
            item: TextItem {
                text: String::new(),
                spans: Vec::new(),
                left: 0.,
                top: 0.,
                width,
                height: f32::MAX,
                font_size: fs,
                color: self.theme.text_primary,
                bold: line.head,
                align: TextAlign::Left,
                clip_y: None,
            },
            pieces: Vec::new(),
        };
        let mut cuts = vec![bytes.start, bytes.end];
        let mut starts = Vec::new();
        let mut task = false;
        for &index in &line.marks {
            let m = &self.syntax.marks[index];
            if m.source.end <= bytes.start || m.source.start >= bytes.end {
                continue;
            }
            task |= matches!(m.kind, Kind::Task(_));
            starts.push(m);
            cuts.extend(
                [m.source.start, m.content.start, m.content.end, m.source.end]
                    .into_iter()
                    .filter(|p| bytes.contains(p)),
            );
        }
        starts.sort_by_key(|m| m.source.start);
        let composition = self
            .composition
            .filter(|&(at, _)| bytes.start <= at && at <= bytes.end);
        if let Some((at, _)) = composition {
            cuts.push(at);
        }
        cuts.sort_unstable();
        cuts.dedup();
        let mut pending = starts.into_iter().peekable();
        let mut active: Vec<&Mark> = Vec::new();
        for pair in cuts.windows(2) {
            let range = pair[0]..pair[1];
            active.retain(|m| m.source.end > range.start);
            while pending
                .peek()
                .is_some_and(|m| m.source.start <= range.start)
            {
                active.push(pending.next().unwrap());
            }
            let mut style = Style::default();
            for mark in &active {
                style.apply(mark, range.start, task, self.theme);
            }
            if let Some((at, pre)) = composition
                && at == range.start
            {
                // At a closing delimiter the following run is a marker. The
                // composing characters belong to the preceding content.
                let mut composing = Style::default();
                for mark in &active {
                    let pos = if mark.content.end == at && !mark.content.is_empty() {
                        at - 1
                    } else {
                        at
                    };
                    composing.apply(mark, pos, task, self.theme);
                }
                out.preedit(at, pre, &composing);
            }
            let text = style.replacement.unwrap_or(&self.text[range.clone()]);
            if text.is_empty() {
                continue;
            }
            let start = out.item.text.len();
            out.item.text.push_str(text);
            out.pieces.push(Piece {
                display: start..out.item.text.len(),
                source: range.clone(),
                replaced: style.replacement.is_some(),
                decor: style.decoration,
            });
            if let Some(language) = style.language {
                let spans = if let Some(block) = self.analysis.at(range.start)
                    && block.content.contains(&range.start)
                {
                    tokens::spans(
                        self.theme,
                        text,
                        range.start - block.content.start,
                        &block.data.syntax.tokens,
                    )
                } else {
                    basic_code_spans(self.theme, language, text)
                };
                out.item.spans.extend(spans);
            } else {
                out.item.spans.push(TextSpan {
                    text: text.to_owned(),
                    color: style.color,
                    bold: style.bold,
                    mono: style.mono,
                    italic: style.italic,
                });
            }
        }
        if let Some((at, pre)) = composition
            && at == bytes.end
        {
            out.preedit(at, pre, &Style::default());
        }
        out
    }
}

impl Projection {
    fn preedit(&mut self, at: usize, pre: &str, style: &Style<'_>) {
        let start = self.item.text.len();
        self.item.text.push_str(pre);
        self.item.spans.push(TextSpan {
            text: pre.to_owned(),
            color: style.color,
            bold: style.bold,
            mono: style.mono,
            italic: style.italic,
        });
        self.pieces.push(Piece {
            display: start..self.item.text.len(),
            source: at..at,
            replaced: true,
            decor: Decoration {
                preedit: true,
                ..Decoration::default()
            },
        });
    }

    // At **가**[나](u), the trailing edge of 가 maps to byte 5 and the
    // leading edge of 나 to byte 8 even though the two share one screen x.
    pub fn cluster(&self, display: Range<usize>) -> (Range<usize>, Decoration) {
        let first = self
            .pieces
            .partition_point(|p| p.display.end <= display.start);
        let last = self
            .pieces
            .partition_point(|p| p.display.start < display.end);
        let a = &self.pieces[first];
        let b = &self.pieces[last.saturating_sub(1)];
        let start = if a.replaced {
            a.source.start
        } else {
            a.source.start + display.start - a.display.start
        };
        let end = if b.replaced {
            b.source.end
        } else {
            b.source.end - (b.display.end - display.end)
        };
        (start..end, a.decor)
    }
}
