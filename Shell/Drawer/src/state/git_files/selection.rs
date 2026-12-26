use std::ops::Range;

#[derive(Default)]
pub struct PreviewText {
    source: String,
    patch: usize,
    rows: Vec<Range<usize>>,
    first_row: [f32; 4],
    font_size: f32,
    anchor: Option<usize>,
    focus: usize,
    dragging: bool,
}

impl PreviewText {
    pub fn layout(&mut self, header: &str, diff: &str, first_row: [f32; 4], font_size: f32) {
        if self.patch != header.len() || self.source.strip_prefix(header) != Some(diff) {
            self.clear();
            self.source.clear();
            self.source.push_str(header);
            self.source.push_str(diff);
            self.patch = header.len();
        }
        self.first_row = first_row;
        self.font_size = font_size;
        self.rows.clear();
    }

    pub fn push_row(&mut self, bytes: Range<usize>) {
        self.rows.push(bytes);
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        let [left, top, width, line] = self.first_row;
        x >= left && x <= left + width && y >= top && y < top + self.rows.len() as f32 * line
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    pub fn end_drag(&mut self) -> bool {
        std::mem::take(&mut self.dragging)
    }

    fn clear(&mut self) {
        self.anchor = None;
        self.focus = 0;
        self.dragging = false;
    }

    pub fn select_patch(&mut self) {
        self.anchor = Some(self.patch);
        self.focus = self.source.len();
        self.dragging = false;
    }

    fn range(&self) -> Range<usize> {
        let anchor = self.anchor.unwrap_or(self.focus);
        anchor.min(self.focus)..anchor.max(self.focus)
    }

    pub fn selected(&self) -> Option<&str> {
        self.source.get(self.range()).filter(|s| !s.is_empty())
    }

    pub fn highlight(&self, row: &Range<usize>) -> Option<Range<usize>> {
        let selection = self.range();
        let start = selection.start.max(row.start);
        let end = selection.end.min(row.end);
        if start >= end {
            return None;
        }
        let displayed = |offset| {
            let text = &self.source[row.start..offset];
            text.len() + text.matches('\t').count() * 3
        };
        Some(displayed(start)..displayed(end))
    }

    pub fn point(
        &mut self,
        x: f32,
        y: f32,
        press: bool,
        extend: bool,
        hit: impl FnOnce(String, f32, f32, f32) -> usize,
    ) -> bool {
        if self.rows.is_empty() || (!press && !self.dragging) {
            return false;
        }
        if press && !self.contains(x, y) {
            self.clear();
            return false;
        }
        let [left, top, width, line] = self.first_row;
        let index = ((y - top) / line) as usize;
        let row = &self.rows[index.min(self.rows.len() - 1)];
        let raw = &self.source[row.clone()];
        let next = if y < top {
            row.start
        } else if index >= self.rows.len() {
            row.end
        } else {
            let cursor = hit(raw.replace('\t', "    "), width, self.font_size, x - left);
            row.start + source_offset(raw, cursor)
        };
        if press {
            if !extend || self.anchor.is_none() {
                self.anchor = Some(next);
            }
            self.dragging = true;
        }
        self.focus = next;
        true
    }
}

// The renderer expands tabs to four spaces. Keep selection offsets in the original UTF-8.
fn source_offset(raw: &str, cursor: usize) -> usize {
    let mut rendered = 0;
    for (byte, ch) in raw.char_indices() {
        let width = if ch == '\t' { 4 } else { ch.len_utf8() };
        if cursor < rendered + width {
            return byte + usize::from(ch == '\t' && cursor >= rendered + 2);
        }
        rendered += width;
    }
    raw.len()
}
