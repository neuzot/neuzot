//! Read-only rows share the editor's shaping, clipping, accessibility and
//! scroll machinery. Only original byte ranges are used as scroll anchors.
use super::{Block, Cell, Layout};
use crate::ui::markdown::tokens::token_color;
use crate::{
    renderer::{TextAlign, TextItem, TextMeasurer, TextSpan},
    state::memo::analysis::{Fold, Section, Workspace},
    theme::Theme,
};
use neuzot_formats::{Preview, Record, Row, RowKind, TokenKind};

pub(super) struct Reader<'a> {
    pub width: f32,
    pub fs: f32,
    pub theme: &'a Theme,
    pub measurer: &'a mut dyn TextMeasurer,
    pub workspace: &'a Workspace,
}

impl Reader<'_> {
    pub fn draw(&mut self, layout: &mut Layout, section: &Section, text: &str) {
        if let Some(image) = &section.diagram {
            let (w, h) = (image.width() as f32, image.height() as f32);
            let ratio = (self.width / w).min(1.);
            let size = [w * ratio, h * ratio];
            let bounds = [
                (self.width - size[0]) * 0.5,
                layout.height,
                size[0],
                size[1],
            ];
            layout.blocks.push(Block::Diagram(
                bounds,
                image.clone(),
                section.content.clone(),
            ));
            layout.height += size[1] + self.fs * 0.4;
            return;
        }
        let start = section.content.start;
        let mut anchor = start;
        match &section.data.preview {
            Preview::Outline(rows) => {
                let mut collapsed = None;
                for (index, row) in rows.iter().enumerate() {
                    if collapsed.is_some_and(|depth| row.depth > depth) {
                        continue;
                    }
                    collapsed = None;
                    // Some parsers emit synthetic labels or reorder map keys.
                    // Keep the source anchors on UTF-8 boundaries and monotonic.
                    anchor = anchor.max(
                        text.floor_char_boundary((start + row.offset).min(section.content.end)),
                    );
                    let id = Fold::Branch {
                        block: section.source.start,
                        row: index,
                    };
                    if row.kind == RowKind::Branch && self.workspace.folded.contains(&id) {
                        collapsed = Some(row.depth);
                    }
                    self.row(layout, row, anchor, id);
                }
            }
            Preview::Grid(records) => self.grid(layout, records, start),
            Preview::Source => {}
        }
    }

    fn row(&mut self, layout: &mut Layout, row: &Row, at: usize, id: Fold) {
        let fs = self.fs;
        let th = self.theme;
        let branch = row.kind == RowKind::Branch;
        let heading = row.kind == RowKind::Heading;
        let code = row.kind == RowKind::Code;
        let indent = (row.depth as f32 * fs * 1.05).min(self.width * 0.42);
        let pad = if code {
            0.1
        } else if heading {
            0.42
        } else {
            0.24
        } * fs;
        let mut left = indent + fs * 0.4;
        let top = layout.height;
        let mut spans = Vec::new();
        if !row.label.is_empty() {
            left += fs * 1.32;
            spans.push(TextSpan {
                text: row.label.clone(),
                color: Some(if branch {
                    th.text_primary
                } else {
                    token_color(th, Some(TokenKind::Property))
                }),
                bold: branch,
                mono: false,
                italic: false,
            });
            if !row.value.is_empty() {
                spans.push(plain("   ", th.text_secondary));
            }
        }
        if !row.value.is_empty() {
            let mut value = plain(
                &row.value,
                if branch || row.kind == RowKind::Quote {
                    th.text_secondary
                } else {
                    th.text_primary
                },
            );
            value.mono = code;
            value.bold = heading;
            spans.push(value);
        }
        let bounds = [
            left,
            top + pad,
            self.width - left - fs * 0.4,
            if heading { fs * 1.34 } else { fs },
        ];
        let h = self.cell(layout, spans, at, bounds) + 2. * pad;
        let rect = [indent, top, self.width - indent, h];
        if branch {
            layout.blocks.push(Block::Branch(rect));
            layout.blocks.push(Block::Toggle(rect, id));
        } else if code {
            layout.blocks.push(Block::Code(rect));
        } else if row.kind == RowKind::Quote {
            layout.blocks.push(Block::Quote(rect));
        }
        layout.height += h;
    }

    fn grid(&mut self, layout: &mut Layout, records: &[Record], base: usize) {
        let Some(header) = records.first() else {
            return;
        };
        let fs = self.fs;
        let column = self.width / header.cells.len().max(1) as f32;
        let pad = fs * 0.46;
        let stacked = column < fs * 4.4;
        // A single huge or multi-line header must not be duplicated into
        // every record when the table reflows. Print a numbered key once.
        let named = stacked
            && records.len() > 1
            && header
                .cells
                .iter()
                .all(|s| !s.is_empty() && !s.contains(['\r', '\n']))
            && header.cells.iter().map(String::len).sum::<usize>()
                <= neuzot_formats::MAX_BYTES / records.len();
        for (i, record) in records.iter().enumerate() {
            let at = base + record.offset;
            if stacked {
                if i == 0 && named {
                    continue;
                }
                for (j, value) in record.cells.iter().enumerate() {
                    let top = layout.height;
                    let label = if named {
                        format!("{}   ", header.cells[j])
                    } else {
                        format!("#{}   ", j + 1)
                    };
                    let key = plain(&label, token_color(self.theme, Some(TokenKind::Property)));
                    let value = plain(value, self.theme.text_primary);
                    let h = self.cell(
                        layout,
                        vec![key, value],
                        at,
                        [pad, top + pad, self.width - 2. * pad, fs],
                    ) + 2. * pad;
                    if i % 2 == 1 {
                        layout.blocks.push(Block::Branch([0., top, self.width, h]));
                    }
                    layout.height += h;
                }
                layout.height += pad;
                continue;
            }
            let top = layout.height;
            let mut height = fs * 1.25;
            for (j, text) in record.cells.iter().enumerate() {
                let mut span = plain(text, self.theme.text_primary);
                span.bold = i == 0;
                let w = (column - 2. * pad).max(1.);
                let bounds = [j as f32 * column + pad, top + pad, w, fs];
                height = height.max(self.cell(layout, vec![span], at, bounds));
            }
            height += 2. * pad;
            for j in 0..record.cells.len() {
                layout.blocks.push(Block::Table(
                    [j as f32 * column, top, column, height],
                    i == 0,
                ));
            }
            layout.height += height;
        }
    }

    fn cell(
        &mut self,
        layout: &mut Layout,
        spans: Vec<TextSpan>,
        at: usize,
        [x, y, width, fs]: [f32; 4],
    ) -> f32 {
        let mut item = TextItem {
            text: spans.iter().map(|s| s.text.as_str()).collect(),
            spans,
            left: x,
            top: y,
            width: width.max(1.),
            height: f32::MAX,
            font_size: fs,
            color: self.theme.text_primary,
            bold: false,
            align: TextAlign::Left,
            clip_y: None,
        };
        let clusters = self.measurer.text_clusters(&item);
        let height = clusters.iter().map(|c| c.top).fold(0., f32::max) + fs * 1.25;
        item.height = height;
        layout.cells.push(Cell {
            item,
            source: at..at,
            glyphs: Vec::new(),
            clusters,
        });
        height
    }
}

fn plain(text: &str, color: glyphon::Color) -> TextSpan {
    TextSpan {
        text: text.to_owned(),
        color: Some(color),
        bold: false,
        mono: false,
        italic: false,
    }
}
