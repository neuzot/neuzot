//! Selection uses the same visible rows as the renderer, including wide cells.
use super::{TermRowSnapshot, TermSnapshot};

type Cell = (u16, u16);
type Selection = (Cell, Cell);

impl TermRowSnapshot {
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

#[cfg(test)]
impl TermSnapshot {
    pub(crate) fn from_test_output(text: &str) -> Self {
        let (tx, _rx) = super::channel::channel();
        let service = super::TermPtyService::new(tx);
        service
            .current()
            .parser
            .lock()
            .unwrap()
            .process(text.as_bytes());
        service.snapshot([255; 3], [0; 3])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_has_no_anchor_and_drag_stops_at_last_glyph() {
        let snap = TermSnapshot::from_test_output("PS ~ > \r\n\x1b[41m     ");
        assert!(!snap.selectable((0, 6)));
        assert!(!snap.selectable((1, 2)));
        assert!(snap.selection((5, 0), (0, 1)).is_none());
        let range = snap.selection((0, 3), (6, 18)).unwrap();
        assert_eq!(range, ((0, 3), (0, 5)));
        assert_eq!(snap.lines[0].selected_columns(0, range), Some((3, 5)));
        assert_eq!(snap.lines[1].selected_columns(1, range), None);
        assert_eq!(snap.extract_selection((0, 3), (6, 18)), "~ >");
        assert!(snap.extract_selection((1, 0), (6, 18)).is_empty());
    }

    #[test]
    fn right_prompt_gap_is_not_a_selection_anchor() {
        let snap = TermSnapshot::from_test_output("PS >\x1b[30G23:04");
        assert!(snap.selection((0, 12), (0, 18)).is_none());
        assert_eq!(snap.extract_selection((0, 0), (0, 18)), "PS >");
        assert_eq!(snap.extract_selection((0, 33), (0, 12)), "23:04");
        assert_eq!(
            snap.extract_selection((0, 3), (0, 29)),
            format!(">{}2", " ".repeat(25))
        );
    }

    #[test]
    fn blank_lines_inside_selection_survive_both_drag_directions() {
        let snap = TermSnapshot::from_test_output("abc\r\n\r\n  def");
        assert_eq!(snap.extract_selection((0, 1), (2, 4)), "bc\n\n  def");
        assert_eq!(snap.extract_selection((2, 4), (0, 1)), "bc\n\n  def");
        assert_eq!(snap.extract_selection((2, 4), (1, 0)), "def");
        assert_eq!(snap.extract_selection((0, 1), (1, 0)), "bc");
    }

    #[test]
    fn wide_and_combining_glyphs_are_selected_as_whole_cells() {
        let snap = TermSnapshot::from_test_output("x한e\u{301}글z");
        let range = snap.selection((0, 2), (0, 4)).unwrap();
        assert_eq!(range, ((0, 1), (0, 5)));
        assert_eq!(snap.extract_selection((0, 4), (0, 2)), "한e\u{301}글");
        assert_eq!(snap.extract_selection((0, 3), (0, 3)), "e\u{301}");
        assert_eq!(snap.extract_selection((0, 6), (0, 6)), "z");
    }

    #[test]
    fn automatic_wrap_adds_no_newline_to_copied_text() {
        let cols = TermSnapshot::from_test_output("").cols;
        let text = format!("{}end", "x".repeat(cols as usize));
        let snap = TermSnapshot::from_test_output(&text);
        assert_eq!(snap.extract_selection((0, 0), (1, 2)), text);
    }
}
