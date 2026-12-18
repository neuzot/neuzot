//! One in-flight analysis, and at most one pending explicit format edit.
//! The source stays owned by InputBuffer. A cached result describes exactly
//! one snapshot and never writes back during a view or theme change.
use super::{MemoState, MemoView, Mode, edit, markdown};
use crate::{config::UiLanguage, renderer::RasterImage, services::diagram};
use neuzot_formats::{self as formats, Analysis, Diagnostic, Format, Preview, RowKind};
use smithay_client_toolkit::reexports::calloop::channel;
use std::{
    collections::HashSet,
    ops::Range,
    sync::{Arc, mpsc},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Fold {
    Lines(usize),
    Branch { block: usize, row: usize },
}

pub(crate) struct Section {
    pub source: Range<usize>,
    pub content: Range<usize>,
    pub format: Format,
    pub data: Analysis,
    pub diagram: Option<RasterImage>,
}

impl Section {
    fn analyze(
        text: &str,
        mut fence: markdown::Fence,
        format: Format,
        style: Style,
        diagrams: &mut usize,
    ) -> Self {
        if text[fence.content.clone()].starts_with('\u{feff}') {
            fence.content.start += 3;
        }
        let body = &text[fence.content.clone()];
        let mut data = formats::analyze_with_labels(format, body, style.labels());
        let mut diagram = None;
        if format == Format::Mermaid && data.syntax.diagnostic.is_none() {
            *diagrams += 1;
            let rendered = if *diagrams > 4 {
                Err(Diagnostic::new(0, "Diagram limit exceeded"))
            } else {
                diagram::render(body, style.light)
            };
            match rendered {
                Ok(image) => diagram = Some(image),
                Err(error) => data.syntax.diagnostic = Some(error),
            }
        }
        let base = fence.content.start;
        for range in &mut data.syntax.folds {
            range.start += base;
            range.end += base;
        }
        if let Some(error) = &mut data.syntax.diagnostic {
            error.offset += base;
        }
        Self {
            source: fence.source,
            content: fence.content,
            format,
            data,
            diagram,
        }
    }

    pub fn rich(&self) -> bool {
        self.diagram.is_some() || !matches!(self.data.preview, Preview::Source)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Style {
    pub light: bool,
    pub language: UiLanguage,
}

impl Style {
    fn labels(self) -> formats::Labels {
        match self.language {
            UiLanguage::En => formats::Labels::ENGLISH,
            UiLanguage::Ko => formats::Labels {
                line: "레코드",
                document: "문서",
                request: "요청",
                status: "응답 상태",
                headers: "헤더",
                body: "본문",
                notification: "알림",
                response: "응답",
                error_response: "오류 응답",
                batch: "일괄 처리",
            },
        }
    }
}

#[derive(Clone)]
struct Snapshot {
    text: Arc<str>,
    format: Format,
    style: Style,
}

impl Snapshot {
    fn sections(&self) -> Vec<Section> {
        let mut diagrams = 0;
        if self.format.is_code() {
            let fence = markdown::Fence {
                source: 0..self.text.len(),
                content: 0..self.text.len(),
                language: String::new(),
            };
            return vec![Section::analyze(
                &self.text,
                fence,
                self.format,
                self.style,
                &mut diagrams,
            )];
        }
        if self.format != Format::Markdown {
            return vec![];
        }
        let mut budget = formats::MAX_BYTES;
        markdown::fences(&self.text)
            .filter_map(|fence| {
                let format = Format::from_alias(&fence.language)?;
                if !format.is_code() {
                    return None;
                }
                let size = fence.content.len();
                if size > budget {
                    return Some(Section {
                        data: Analysis::failed(Diagnostic::new(
                            fence.content.start,
                            "Analysis limit exceeded",
                        )),
                        format,
                        source: fence.source,
                        content: fence.content,
                        diagram: None,
                    });
                }
                budget -= size;
                Some(Section::analyze(
                    &self.text,
                    fence,
                    format,
                    self.style,
                    &mut diagrams,
                ))
            })
            .take(64)
            .collect()
    }
}

struct FormatEdit {
    range: Range<usize>,
    format: Format,
    session: u64,
    cursor: usize,
    anchor: Option<usize>,
    original: Arc<str>,
}

pub(crate) struct Job {
    generation: u64,
    snapshot: Snapshot,
    edit: Option<FormatEdit>,
}

enum ResultKind {
    Analyzed(Vec<Section>),
    Formatted(FormatEdit, Result<String, Diagnostic>),
    Problem(Diagnostic),
}

pub(crate) struct Reply {
    generation: u64,
    result: ResultKind,
}

impl Job {
    fn run(self) -> Reply {
        let result = std::panic::catch_unwind(|| {
            if let Some(edit) = self.edit {
                let result =
                    formats::format_text(edit.format, &self.snapshot.text[edit.range.clone()]);
                ResultKind::Formatted(edit, result)
            } else {
                ResultKind::Analyzed(self.snapshot.sections())
            }
        })
        .unwrap_or_else(|_| {
            ResultKind::Problem(Diagnostic::new(0, "Could not process this document"))
        });
        Reply {
            generation: self.generation,
            result,
        }
    }
}

pub(crate) fn spawn(tx: channel::Sender<Reply>) -> mpsc::Sender<Job> {
    let (sender, receiver) = mpsc::channel::<Job>();
    std::thread::Builder::new()
        .name("memo-formats".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || {
            for job in receiver {
                if tx.send(job.run()).is_err() {
                    break;
                }
            }
        })
        .expect("memo format worker");
    sender
}

#[derive(Default)]
pub(crate) struct Workspace {
    current: Option<Snapshot>,
    generation: u64,
    running: bool,
    analyze: bool,
    edit: Option<FormatEdit>,
    problem: Option<Diagnostic>,
    pub sections: Vec<Section>,
    pub folded: HashSet<Fold>,
    pub revision: u64,
}

impl Workspace {
    pub fn reset(&mut self) {
        *self = Self {
            generation: self.generation.wrapping_add(1),
            revision: self.revision.wrapping_add(1),
            running: self.running,
            ..Default::default()
        };
    }

    pub fn busy(&self) -> bool {
        self.running || self.analyze || self.edit.is_some()
    }

    pub fn at(&self, at: usize) -> Option<&Section> {
        let index = self.sections.partition_point(|s| s.source.end < at);
        self.sections.get(index).filter(|s| s.source.start <= at)
    }

    pub fn issue(&self) -> Option<&Diagnostic> {
        self.problem.as_ref().or_else(|| {
            self.sections
                .iter()
                .find_map(|s| s.data.syntax.diagnostic.as_ref())
        })
    }

    pub fn lines(&self) -> impl Iterator<Item = &Range<usize>> {
        self.sections
            .iter()
            .flat_map(|s| s.data.syntax.folds.iter())
    }
}

impl MemoState {
    fn next_job(&mut self, style: Style) -> Option<Job> {
        if self.view != MemoView::Editor {
            return None;
        }
        let format = self.format();
        let text = &self.editor.text;
        let w = &mut self.analysis;
        if w.current
            .as_ref()
            .is_none_or(|s| s.format != format || s.text.as_ref() != text || s.style != style)
        {
            let edit = w
                .edit
                .take()
                .filter(|e| e.original.as_ref() == text && e.session == self.session);
            let folded = w
                .current
                .as_ref()
                .is_some_and(|s| s.format == format && s.text.as_ref() == text)
                .then(|| std::mem::take(&mut w.folded));
            w.reset();
            w.folded = folded.unwrap_or_default();
            w.edit = edit;
            w.analyze = !text.is_empty()
                && (format.is_code()
                    || (format == Format::Markdown
                        && (text.contains("~~~") || text.contains("\x60\x60\x60"))));
            w.current = Some(Snapshot {
                text: Arc::from(text.as_str()),
                format,
                style,
            });
        }
        if w.running || (!w.analyze && w.edit.is_none()) {
            return None;
        }
        let edit = w.edit.take();
        if edit.is_none() {
            w.analyze = false;
        }
        w.running = true;
        Some(Job {
            generation: w.generation,
            snapshot: w.current.clone()?,
            edit,
        })
    }

    pub fn schedule_analysis(&mut self, style: Style, tx: &mpsc::Sender<Job>) {
        if let Some(job) = self.next_job(style)
            && tx.send(job).is_err()
        {
            self.analysis.running = false;
            self.analysis.problem = Some(Diagnostic::new(0, "Format worker unavailable"));
        }
    }

    pub fn receive_analysis(&mut self, reply: Reply, allow_edit: bool) {
        let editing = self.editing() && allow_edit;
        let w = &mut self.analysis;
        w.running = false;
        if w.generation != reply.generation
            || w.current
                .as_ref()
                .is_none_or(|s| s.text.as_ref() != self.editor.text)
        {
            return;
        }
        match reply.result {
            ResultKind::Analyzed(sections) => w.sections = sections,
            ResultKind::Formatted(edit, result) => {
                let b = &mut self.editor;
                if !editing
                    || self.session != edit.session
                    || b.cursor != edit.cursor
                    || b.sel_anchor != edit.anchor
                    || b.text != edit.original.as_ref()
                {
                    return;
                }
                let start = edit.range.start;
                let new = match result {
                    Ok(new) if b.text[edit.range.clone()] == new => return,
                    Ok(new) => new,
                    Err(mut error) => {
                        error.offset += start;
                        w.problem = Some(error);
                        w.revision = w.revision.wrapping_add(1);
                        return;
                    }
                };
                let end = start + new.len();
                // Preserve a selected edit in either direction. For a whole
                // document follow the same non-whitespace character.
                let selected = if b.selection_range().is_some() {
                    start..end
                } else {
                    let at = if b.cursor < start {
                        b.cursor
                    } else if b.cursor >= edit.range.end {
                        end + (b.cursor - edit.range.end)
                    } else {
                        let n = b.text[start..b.cursor]
                            .chars()
                            .filter(|c| !c.is_whitespace())
                            .count();
                        start
                            + new
                                .char_indices()
                                .filter(|(_, c)| !c.is_whitespace())
                                .nth(n)
                                .map_or(new.len(), |(p, _)| p)
                    };
                    at..at
                };
                edit::replace(b, edit.range, &new, selected);
            }
            ResultKind::Problem(problem) => w.problem = Some(problem),
        }
        w.revision = w.revision.wrapping_add(1);
    }

    pub(super) fn request_format(&mut self) {
        let b = &self.editor;
        let mut format = self.format();
        let mut range = 0..b.text.len();
        if format == Format::Markdown {
            if let Some(section) = markdown::fences(&b.text).find(|s| s.covers(b.cursor)) {
                format = Format::from_alias(&section.language).unwrap_or_default();
                range = section.content;
            } else {
                return;
            }
        }
        let sel = edit::selection(b);
        if !sel.is_empty() {
            if sel.start < range.start || sel.end > range.end {
                return;
            }
            range = sel;
        }
        if !formats::can_format(format) || range.is_empty() {
            return;
        }
        if b.text[range.clone()].starts_with('\u{feff}') {
            range.start += 3;
        }
        self.analysis.problem = None;
        self.analysis.edit = Some(FormatEdit {
            format,
            range,
            session: self.session,
            cursor: b.cursor,
            anchor: b.sel_anchor,
            original: Arc::from(b.text.as_str()),
        });
    }

    // Collapse the innermost enclosing block, or expand its visible header.
    pub(super) fn fold_at_cursor(&self, expand: bool) -> Option<Fold> {
        let b = &self.editor;
        let start = b.text[..b.cursor].rfind('\n').map_or(0, |n| n + 1);
        let after = b.text[b.cursor..]
            .find('\n')
            .map_or(b.text.len(), |n| b.cursor + n + 1);
        self.analysis
            .lines()
            .filter(|r| r.start == after || r.contains(&start))
            .map(|r| Fold::Lines(r.start))
            .filter(|id| self.analysis.folded.contains(id) == expand)
            .last()
    }

    pub(super) fn toggle_fold(&mut self, id: Fold) {
        if self
            .analysis
            .current
            .as_ref()
            .is_none_or(|s| s.text.as_ref() != self.editor.text)
        {
            return;
        }
        let w = &mut self.analysis;
        if !w.folded.remove(&id) {
            match id {
                Fold::Lines(start) => {
                    let Some(range) = w.lines().find(|r| r.start == start).cloned() else {
                        return;
                    };
                    if self.prefs.mode == Mode::Edit && range.contains(&self.editor.cursor) {
                        let at = self.editor.text[..start]
                            .trim_end_matches(['\r', '\n'])
                            .len();
                        self.editor.cursor = at;
                        self.editor.sel_anchor = None;
                    }
                }
                Fold::Branch { block, row } => {
                    if self.prefs.mode != Mode::Preview
                        || !w.at(block).is_some_and(|s| {
                            matches!(&s.data.preview, Preview::Outline(rows)
                        if rows.get(row).is_some_and(|r|r.kind==RowKind::Branch))
                        })
                    {
                        return;
                    }
                }
            }
            w.folded.insert(id);
        }
        w.revision = w.revision.wrapping_add(1);
    }

    pub(super) fn go_to_problem(&mut self) {
        if let Some(error) = self.analysis.issue() {
            let pos = self
                .editor
                .text
                .floor_char_boundary(error.offset.min(self.editor.text.len()));
            self.editor.cursor = pos;
            self.editor.sel_anchor = None;
            // This is explicit navigation. A preview-to-edit relayout
            // would otherwise restore the old viewport over the error.
            self.layout = Default::default();
            self.manual_scroll_at = None;
            self.prefs.mode = Mode::Edit;
            self.session = self.session.wrapping_add(1);
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
impl MemoState {
    pub(crate) fn analyzed(name: &str, text: &str) -> Self {
        let mut memo = Self::at(std::env::temp_dir());
        memo.enter_editor(name.into(), Some(text.into()));
        memo.editor.cursor = 0;
        while let Some(job) = memo.next_job(Style::default()) {
            memo.receive_analysis(job.run(), true);
        }
        memo
    }
}
