use super::projection::{Decoration, Source};
use super::syntax::{Kind, Line, Syntax};
use crate::renderer::{TextCluster, TextItem, TextMeasurer};
use crate::state::memo::{MemoState, Mode, Preferences, assets};
use crate::theme::Theme;
use std::ops::Range;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq)]
struct Metrics {
    width: f32,
    fs: f32,
    colors: [glyphon::Color; 4],
    light: bool,
    prefs: Preferences,
    images: u64,
}

#[derive(Default)]
pub(crate) struct Layout {
    text: String,
    metrics: Option<Metrics>,
    syntax: Syntax,
    reveal: Option<usize>,
    preedit: Option<(usize, String)>,
    trailing: Option<usize>,
    pub(super) cells: Vec<Cell>,
    pub(super) blocks: Vec<Block>,
    pub(super) pictures: Vec<Picture>,
    pub(super) height: f32,
}

pub(super) struct Cell {
    pub item: TextItem,
    pub source: Range<usize>,
    pub glyphs: Vec<Glyph>,
    clusters: Vec<TextCluster>,
}

pub(super) struct Glyph {
    pub source: Range<usize>,
    pub x: f32,
    pub w: f32,
    pub y: f32,
    pub decor: Decoration,
    rtl: bool,
}

impl Glyph {
    fn edge(&self, end: bool) -> f32 {
        if end == self.rtl {
            self.x
        } else {
            self.x + self.w
        }
    }
}

pub(super) struct Picture {
    pub path: PathBuf,
    pub source: Range<usize>,
    pub rect: [f32; 4],
}

pub(super) enum Block {
    Quote([f32; 4]),
    Code([f32; 4]),
    Rule([f32; 4]),
    Table([f32; 4], bool),
}

fn distance(pos: f32, start: f32, length: f32) -> f32 {
    (start - pos).max(pos - start - length).max(0.)
}

impl Cell {
    pub fn line_height(&self) -> f32 {
        self.item.font_size * 1.25
    }

    fn caret(&self, at: usize, trailing: bool) -> [f32; 3] {
        let line = self.line_height();
        if let Some(g) = self
            .glyphs
            .iter()
            .rev()
            .find(|g| g.decor.preedit && g.source.start == at)
        {
            return [g.edge(true), g.y, line];
        }
        let mut last = [self.item.left, self.item.top, line];
        for g in &self.glyphs {
            if g.source.start >= at {
                return [g.edge(false), g.y, line];
            }
            last = [g.edge(true), g.y, line];
            if g.source.end == at && trailing {
                return last;
            }
        }
        last
    }
}

impl Layout {
    pub(crate) fn current(&self, text: &str) -> bool {
        self.text == text && self.metrics.is_some()
    }

    pub(crate) fn displayed_text(&self) -> String {
        self.cells
            .iter()
            .map(|cell| cell.item.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(super) fn caret(&self, at: usize) -> [f32; 3] {
        let i = self.cells.partition_point(|c| c.source.end < at);
        let cell = self.cells.get(i).or_else(|| self.cells.last());
        cell.map_or([0.; 3], |cell| cell.caret(at, self.trailing == Some(at)))
    }

    fn nearest(&self, x: f32, y: f32) -> (usize, bool) {
        for picture in &self.pictures {
            let [left, top, width, height] = picture.rect;
            if y >= top && y < top + height {
                return if x < left + width / 2. {
                    (picture.source.start, false)
                } else {
                    (picture.source.end, true)
                };
            }
        }
        let mut best = (f32::INFINITY, f32::INFINITY);
        let mut position = (0, false);
        for cell in &self.cells {
            let item = &cell.item;
            if item.top > y + best.0 {
                break;
            }
            let dy = distance(y, item.top, item.height);
            if dy > best.0 {
                continue;
            }
            if cell.glyphs.is_empty() {
                let score = (dy, distance(x, item.left, item.width));
                if score < best {
                    best = score;
                    position = (cell.source.start, false);
                }
            }
            for g in &cell.glyphs {
                let score = (distance(y, g.y, cell.line_height()), distance(x, g.x, g.w));
                if score < best {
                    best = score;
                    let end = (x > g.x + g.w * 0.5) != g.rtl;
                    position = (if end { g.source.end } else { g.source.start }, end);
                }
            }
        }
        position
    }

    pub(crate) fn hit(&mut self, x: f32, y: f32) -> usize {
        let (pos, trailing) = self.nearest(x, y);
        self.trailing = trailing.then_some(pos);
        pos
    }

    pub(crate) fn vertical(&mut self, mut at: usize, count: i32) -> usize {
        let [x, _, _] = self.caret(at);
        for _ in 0..count.unsigned_abs() {
            let [_, y, h] = self.caret(at);
            let next_y = if count < 0 { y - 1. } else { y + h + 1. };
            if next_y < 0. {
                return 0;
            }
            if next_y >= self.height {
                return self.text.len();
            }
            let mut next = self.hit(x, next_y);
            // Skip block padding and pictures when the closest row is still our own.
            if self.caret(next)[1] == y {
                let rows = self.cells.iter().flat_map(|cell| {
                    std::iter::once(cell.item.top).chain(cell.glyphs.iter().map(|g| g.y))
                });
                let row = if count < 0 {
                    rows.filter(|v| *v < y).max_by(f32::total_cmp)
                } else {
                    rows.filter(|v| *v > y).min_by(f32::total_cmp)
                };
                next = match row {
                    Some(top) => self.hit(x, top + 1.),
                    None if count < 0 => 0,
                    None => self.text.len(),
                };
            }
            at = next;
        }
        at
    }

    pub(super) fn update(
        memo: &mut MemoState,
        theme: &Theme,
        measurer: &mut dyn TextMeasurer,
        width: f32,
        fs: f32,
        preedit: &str,
        dragging: bool,
    ) {
        let cursor = memo.editor.cursor;
        let text = &memo.editor.text;
        let old = &mut memo.layout;
        let current = old.current(text);
        if !current {
            old.syntax = Syntax::parse(text);
        }
        let metrics = Metrics {
            width,
            fs,
            colors: [
                theme.text_primary,
                theme.text_secondary,
                theme.text_accent,
                theme.text_success,
            ],
            light: theme.is_light > 0.5,
            prefs: memo.prefs,
            images: memo.images.revision,
        };
        let all = memo.prefs.mode == Mode::Edit && memo.prefs.always_show_markers;
        let reveal = if dragging && current && old.metrics == Some(metrics) {
            old.reveal
        } else if memo.prefs.mode == Mode::Preview || all {
            None
        } else {
            old.syntax.at(cursor)
        };
        let composition = (!preedit.is_empty()).then_some((cursor, preedit));
        old.trailing = old.trailing.filter(|&p| current && p == cursor);
        if current
            && old.metrics == Some(metrics)
            && old.reveal == reveal
            && old.preedit.as_ref().map(|(pos, s)| (*pos, s.as_str())) == composition
        {
            return;
        }
        let restore = current && old.metrics != Some(metrics);
        let scroll_anchor = restore.then(|| {
            let at = old.nearest(0., memo.input_scroll + 0.5).0;
            (at, memo.input_scroll - old.caret(at)[1])
        });
        let mut syntax = std::mem::take(&mut old.syntax);
        syntax.expose(all, reveal);
        let source = Source {
            text,
            syntax: &syntax,
            theme,
            composition,
        };
        let mut next = Self {
            text: if current {
                std::mem::take(&mut old.text)
            } else {
                text.clone()
            },
            metrics: Some(metrics),
            reveal,
            preedit: composition.map(|(pos, s)| (pos, s.to_owned())),
            trailing: old.trailing,
            ..Self::default()
        };
        let mut previous = std::mem::take(&mut memo.layout.cells).into_iter();
        for line in &syntax.lines {
            let marks = || line.marks.iter().map(|&i| &syntax.marks[i]);
            let mut size = fs;
            let mut quote = false;
            let mut code = false;
            let mut grid = false;
            let mut hidden = false;
            let mut rule = false;
            for m in marks() {
                match &m.kind {
                    Kind::Heading(level) => {
                        size *= [1.55, 1.36, 1.23, 1.15, 1.08, 1.02][*level as usize - 1];
                        hidden |= !m.shown && line.source.start > m.content.end;
                    }
                    Kind::Quote => quote = true,
                    Kind::Code(_) => {
                        code = true;
                        hidden |= !m.shown
                            && (line.source.end < m.content.start
                                || (line.source.start >= m.content.end
                                    && m.content.end < m.source.end)
                                || m.content.is_empty());
                    }
                    Kind::Table => {
                        grid = !m.shown;
                        hidden |= grid && line.cells.is_empty();
                    }
                    Kind::Rule => rule = !m.shown,
                    Kind::Definition => hidden |= !m.shown,
                    _ => {}
                }
            }
            if hidden {
                continue;
            }
            let top = next.height;
            if grid {
                let column = width / line.cells.len() as f32;
                let pad = (fs * 0.35).min(column * 0.2);
                let mut row_h = fs * 1.25;
                for (index, bytes) in line.cells.iter().enumerate() {
                    let bounds = [
                        index as f32 * column + pad,
                        top + pad,
                        column - 2. * pad,
                        fs,
                    ];
                    let cell = Self::cell(
                        &source,
                        line,
                        bytes.clone(),
                        bounds,
                        measurer,
                        previous.next(),
                    );
                    row_h = row_h.max(cell.item.height);
                    next.cells.push(cell);
                }
                next.height += row_h + pad * 2.;
                for index in 0..line.cells.len() {
                    next.blocks.push(Block::Table(
                        [index as f32 * column, top, column, next.height - top],
                        line.head,
                    ));
                }
            } else {
                let margin = if quote || code { fs * 0.65 } else { 0. };
                let bounds = [margin, top, width - margin * 2., size];
                let cell = Self::cell(
                    &source,
                    line,
                    line.source.clone(),
                    bounds,
                    measurer,
                    previous.next(),
                );
                next.height += cell.item.height;
                let rect = [0., top, width, cell.item.height];
                if code {
                    next.blocks.push(Block::Code(rect));
                }
                if quote {
                    next.blocks.push(Block::Quote(rect));
                }
                if rule {
                    next.blocks.push(Block::Rule(rect));
                }
                next.cells.push(cell);
            }
            for mark in marks() {
                if let Kind::Image(url) = &mark.kind
                    && line.source.contains(&mark.source.start)
                    && let Some(path) = assets::local_path(memo.directory(), url)
                {
                    let [w, h] = memo.images.size(&path).unwrap_or([fs * 3., fs * 2.]);
                    if w <= 0. || h <= 0. {
                        continue;
                    }
                    let scale = (width / w).min(fs * 15. / h).min(1.);
                    let rect = [0., next.height + fs * 0.25, w * scale, h * scale];
                    next.pictures.push(Picture {
                        path,
                        source: mark.source.clone(),
                        rect,
                    });
                    next.height += h * scale + fs * 0.5;
                }
            }
        }
        if let Some((anchor, offset)) = scroll_anchor {
            memo.input_scroll = next.caret(anchor)[1] + offset;
            memo.manual_scroll_at = Some((cursor, text.len(), preedit.len()));
        }
        next.syntax = syntax;
        memo.layout = next;
    }

    fn cell(
        src: &Source<'_>,
        line: &Line,
        bytes: Range<usize>,
        [x, y, width, fs]: [f32; 4],
        measurer: &mut dyn TextMeasurer,
        previous: Option<Cell>,
    ) -> Cell {
        let mut p = src.project(line, bytes.clone(), width.max(1.), fs);
        p.item.left = x;
        p.item.top = y;
        let clusters = if let Some(prev) = previous
            && prev.item.width == p.item.width
            && prev.item.font_size == fs
            && prev.item.bold == p.item.bold
            && prev.item.spans == p.item.spans
        {
            prev.clusters
        } else if p.item.text.is_empty() {
            Vec::new()
        } else {
            measurer.text_clusters(&p.item)
        };
        let mut height = fs * 1.25;
        let mut glyphs = Vec::with_capacity(clusters.len());
        for g in &clusters {
            if g.bytes.is_empty() {
                continue;
            }
            let (source, decor) = p.cluster(g.bytes.clone());
            glyphs.push(Glyph {
                source,
                decor,
                x: x + g.x,
                w: g.width,
                y: y + g.top,
                rtl: g.rtl,
            });
            height = height.max(g.top + fs * 1.25);
        }
        p.item.height = height;
        Cell {
            item: p.item,
            source: bytes,
            clusters,
            glyphs,
        }
    }
}
