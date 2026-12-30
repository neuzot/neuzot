//! Logical terminal page. The wire rows are also the rows used for search,
//! selection, copying and painting. No second per-frame row allocation.
use crate::{Frame, Row, Tab};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermSnapshot {
    pub cols: u16,
    pub rows: u16,
    pub cursor_row: u16,
    pub cursor_col: u16,
    pub cursor_visible: bool,
    pub alt_screen: bool,
    pub app_cursor: bool,
    pub mouse_reporting: bool,
    pub mouse_drag: bool,
    pub scrollback: usize,
    pub alive: bool,
    pub sensitive: bool,
    pub sessions: Vec<Tab>,
    pub active_session: u64,
    pub lines: Vec<Row>,
}

impl Default for TermSnapshot {
    fn default() -> Self {
        Self {
            cols: 80,
            rows: 24,
            cursor_row: 0,
            cursor_col: 0,
            cursor_visible: true,
            alt_screen: false,
            app_cursor: false,
            mouse_reporting: false,
            mouse_drag: false,
            scrollback: 0,
            alive: false,
            sensitive: false,
            sessions: Vec::new(),
            active_session: 0,
            lines: Vec::new(),
        }
    }
}


impl From<Frame> for TermSnapshot {
    fn from(frame: Frame) -> Self {
        Self {
            cols: frame.cols,
            rows: frame.rows,
            cursor_row: frame.cursor_row,
            cursor_col: frame.cursor_col,
            cursor_visible: frame.cursor_visible,
            alt_screen: frame.alt_screen,
            app_cursor: frame.app_cursor,
            mouse_reporting: frame.mouse_reporting,
            mouse_drag: frame.mouse_drag,
            scrollback: frame.scrollback as usize,
            alive: frame.tabs.iter().any(|s| s.id == frame.selected && s.alive),
            sensitive: frame.sensitive,
            sessions: frame.tabs,
            active_session: frame.selected,
            lines: frame.lines,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SessionStatus { Exited, Ready, Finding, Typing }

impl TermSnapshot {
    pub fn session(&self, id: u64) -> Option<(usize, &Tab)> {
        self.sessions.iter().enumerate().find(|(_, tab)| tab.id == id)
    }

    pub fn status(&self, focused: bool, searching: bool) -> SessionStatus {
        if !self.alive { SessionStatus::Exited }
        else if !focused { SessionStatus::Ready }
        else if searching { SessionStatus::Finding }
        else { SessionStatus::Typing }
    }
}

impl TermSnapshot {
    /// Find all case-insensitive occurrences of `query` in the currently visible terminal rows.
    /// Returns `(row, start_col, width_cols)` tuples.
    pub fn search_visible(&self, query: &str) -> Vec<(u16, u16, u16)> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let mut matches = Vec::new();
        let q_chars: Vec<char> = q.chars().collect();
        for (row, line) in self.lines.iter().enumerate() {
            let r = row as u16;
            let mut row_chars = Vec::with_capacity(self.cols as usize);
            for run in &line.runs {
                for (offset, ch) in run.text.chars().enumerate() {
                    // Combining scalars in a single glyph share its columns.
                    let (c, w) = if run.is_wide || run.width_cols == 1 {
                        (run.start_col, run.width_cols)
                    } else {
                        (run.start_col + offset as u16, 1)
                    };
                    row_chars.extend(ch.to_lowercase().map(|lc| (lc, c, w)));
                }
            }
            if row_chars.len() < q_chars.len() {
                continue;
            }
            let mut i = 0;
            while i + q_chars.len() <= row_chars.len() {
                if (0..q_chars.len()).all(|j| row_chars[i + j].0 == q_chars[j]) {
                    let start_col = row_chars[i].1;
                    let last = row_chars[i + q_chars.len() - 1];
                    let width_cols = (last.1 + last.2).saturating_sub(start_col);
                    matches.push((r, start_col, width_cols.max(1)));
                    i += q_chars.len();
                } else {
                    i += 1;
                }
            }
        }
        matches
    }
}

type Cell = (u16, u16);
type Selection = (Cell, Cell);

impl Row {
    fn glyph(&self, col: u16) -> Option<(u16, u16, char)> {
        let run = self
            .runs
            .iter()
            .find(|r| (r.start_col..r.start_col + r.width_cols).contains(&col))?;
        if run.is_wide {
            return Some((run.start_col, run.start_col + 1, run.text.chars().next()?));
        }
        Some((
            col,
            col,
            run.text.chars().nth((col - run.start_col) as usize)?,
        ))
    }

    // Inclusive columns for both painting and copying. Interior indentation
    // belongs to the selection, unused space after the last glyph does not.
    pub fn selected_columns(
        &self,
        row: u16,
        ((sr, sc), (er, ec)): Selection,
    ) -> Option<(u16, u16)> {
        let (_, last) = self.text_span?;
        if !(sr..=er).contains(&row) {
            return None;
        }
        let start = if row == sr { sc } else { 0 };
        let end = if row == er { ec.min(last) } else { last };
        (start <= end).then_some((start, end))
    }

    fn append_columns(&self, start: u16, end: u16, out: &mut String) {
        for run in &self.runs {
            let left = start.max(run.start_col);
            let right = (end + 1).min(run.start_col + run.width_cols);
            if left >= right {
                continue;
            }
            if run.is_wide || run.width_cols == 1 {
                out.push_str(&run.text);
            } else {
                out.extend(
                    run.text
                        .chars()
                        .skip((left - run.start_col) as usize)
                        .take((right - left) as usize),
                );
            }
        }
    }
}

impl TermSnapshot {
    pub fn selectable(&self, (r, c): Cell) -> bool {
        self.lines
            .get(r as usize)
            .and_then(|row| row.glyph(c))
            .is_some_and(|(_, _, ch)| !ch.is_whitespace())
    }

    pub fn selection(&self, anchor: Cell, focus: Cell) -> Option<Selection> {
        if !self.selectable(anchor) {
            return None;
        }
        let ((mut sr, mut sc), (mut er, mut ec)) = if anchor <= focus {
            (anchor, focus)
        } else {
            (focus, anchor)
        };
        // Clip a drag through blank rows to the nearest text inside the drag.
        er = er.min(u16::try_from(self.lines.len().checked_sub(1)?).ok()?);
        while self.lines[sr as usize]
            .text_span
            .is_none_or(|(_, last)| sc > last)
        {
            sr += 1;
            sc = 0;
        }
        while self.lines[er as usize]
            .text_span
            .is_none_or(|(first, _)| ec < first)
        {
            er -= 1;
            ec = u16::MAX;
        }
        let first = &self.lines[sr as usize];
        let last = &self.lines[er as usize];
        sc = sc.max(first.text_span?.0);
        ec = ec.min(last.text_span?.1);
        // Whitespace between glyphs is preserved only inside the range.
        while first.glyph(sc)?.2.is_whitespace() {
            sc += 1;
        }
        while last.glyph(ec)?.2.is_whitespace() {
            ec = ec.checked_sub(1)?;
        }
        sc = first.glyph(sc)?.0;
        ec = last.glyph(ec)?.1;
        Some(((sr, sc), (er, ec)))
    }

    pub fn word_bounds(&self, (row, col): Cell) -> Option<Selection> {
        let line = self.lines.get(row as usize)?;
        let class = |c| {
            let ch = line.glyph(c)?.2;
            (!ch.is_whitespace()).then_some(ch.is_alphanumeric() || ch == '_')
        };
        let kind = class(col)?;
        let (mut left, mut right) = (col, col);
        while left > 0 && class(left - 1) == Some(kind) {
            left -= 1;
        }
        while right + 1 < self.cols && class(right + 1) == Some(kind) {
            right += 1;
        }
        Some(((row, left), (row, right)))
    }

    pub fn extract_selection(&self, a: Cell, b: Cell) -> String {
        let Some(range @ ((start, _), (end, _))) = self.selection(a, b) else {
            return String::new();
        };
        let mut out = String::new();
        for r in start..=end {
            let row = &self.lines[r as usize];
            if let Some((left, right)) = row.selected_columns(r, range) {
                row.append_columns(left, right, &mut out);
            }
            if r != end && !row.wrapped {
                out.push('\n');
            }
        }
        out
    }
}
