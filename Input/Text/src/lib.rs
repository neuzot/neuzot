//! Reusable text input buffer with UTF-8 safe cursor movement, selection,
//! undo/redo history, and Wayland IME preedit display helpers.

pub mod keyboard;
#[cfg(feature = "shortcuts")]
pub mod shortcuts;

#[cfg(feature = "shortcuts")]
/// Open a personal document without interpreting its path as shell input.
pub fn edit_file(path: &std::path::Path) -> Result<(), String> {
    use std::{env, process::Command};
    let editor = ["VISUAL", "EDITOR"]
        .into_iter()
        .filter_map(|name| env::var(name).ok())
        .find(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "xdg-open".into());
    // Support editor options without interpolating paths or actions into a shell.
    let words = shell_words::split(&editor).map_err(|e| e.to_string())?;
    let (program, args) = words.split_first().ok_or("Missing editor")?;
    let status = Command::new(program)
        .args(args)
        .arg(path)
        .status()
        .map_err(|e| format!("{program}: {}: {e}", path.display()))?;
    if !status.success() {
        return Err(format!("{program}: {}: {status}", path.display()));
    }
    Ok(())
}

const MAX_UNDO_HISTORY: usize = 100;

/// Clamps `cursor` to `buf.len()` and backs up to a valid UTF-8 char boundary.
pub fn clamp_cursor(buf: &str, cursor: usize) -> usize {
    let mut c = cursor.min(buf.len());
    while c > 0 && !buf.is_char_boundary(c) {
        c -= 1;
    }
    c
}

/// Inserts `preedit` at `cursor` for rendering and returns `(display_text, visual_cursor)`.
pub fn format_input_text(buf: &str, cursor: usize, preedit: &str) -> (String, usize) {
    let c = clamp_cursor(buf, cursor);
    let text = format!("{}{preedit}{}", &buf[..c], &buf[c..]);
    (text, c + preedit.len())
}

pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

pub fn prev_word_boundary(buf: &str, cursor: usize) -> usize {
    let c = clamp_cursor(buf, cursor);
    if c == 0 {
        return 0;
    }
    let mut iter = buf[..c].char_indices().rev().peekable();
    while let Some(&(_, ch)) = iter.peek() {
        if ch.is_whitespace() {
            iter.next();
        } else {
            break;
        }
    }
    let Some((idx, first_ch)) = iter.next() else {
        return 0;
    };
    let mut last = idx;
    let word = is_word_char(first_ch);
    for (i, ch) in iter {
        if is_word_char(ch) != word || ch.is_whitespace() {
            break;
        }
        last = i;
    }
    last
}

pub fn next_word_boundary(buf: &str, cursor: usize) -> usize {
    let c = clamp_cursor(buf, cursor);
    if c >= buf.len() {
        return buf.len();
    }
    let mut iter = buf[c..].char_indices().peekable();
    let Some(&(_, first_ch)) = iter.peek() else {
        return buf.len();
    };
    if first_ch.is_whitespace() {
        while let Some(&(_, ch)) = iter.peek() {
            if ch.is_whitespace() {
                iter.next();
            } else {
                break;
            }
        }
    } else {
        let word = is_word_char(first_ch);
        while let Some(&(_, ch)) = iter.peek() {
            if ch.is_whitespace() || is_word_char(ch) != word {
                break;
            }
            iter.next();
        }
        while let Some(&(_, ch)) = iter.peek() {
            if ch.is_whitespace() {
                iter.next();
            } else {
                break;
            }
        }
    }
    iter.peek().map(|&(i, _)| c + i).unwrap_or(buf.len())
}

#[derive(Debug, Default, Clone)]
pub struct InputBuffer {
    pub text: String,
    pub cursor: usize,
    pub sel_anchor: Option<usize>,
    pub preedit: String,
    undo_stack: Vec<(String, usize)>,
    redo_stack: Vec<(String, usize)>,
}

impl InputBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_undo(&mut self) {
        let c = clamp_cursor(&self.text, self.cursor);
        if self.undo_stack.last().is_some_and(|(t, p)| t == &self.text && *p == c) {
            return;
        }
        self.undo_stack.push((self.text.clone(), c));
        if self.undo_stack.len() > MAX_UNDO_HISTORY {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    pub fn selection_range(&self) -> Option<(usize, usize)> {
        let anchor = self.sel_anchor?;
        let a = clamp_cursor(&self.text, anchor);
        let b = clamp_cursor(&self.text, self.cursor);
        if a != b {
            Some((a.min(b), a.max(b)))
        } else {
            None
        }
    }

    pub fn selection_range_for_display(&self) -> Option<(usize, usize)> {
        let (s, e) = self.selection_range()?;
        let pre_len = self.preedit.len();
        if pre_len == 0 {
            return Some((s, e));
        }
        let c = clamp_cursor(&self.text, self.cursor);
        let adj = |idx: usize| if idx >= c { idx + pre_len } else { idx };
        Some((adj(s), adj(e)))
    }

    pub fn selected_text(&self) -> Option<&str> {
        let (s, e) = self.selection_range()?;
        Some(&self.text[s..e])
    }

    pub fn display_text(&self) -> (String, usize) {
        format_input_text(&self.text, self.cursor, &self.preedit)
    }

    pub fn select_all(&mut self) -> bool {
        if self.text.is_empty() {
            return false;
        }
        self.sel_anchor = Some(0);
        self.cursor = self.text.len();
        true
    }

    pub fn insert_text(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        self.push_undo();
        let sel = self.selection_range();
        self.sel_anchor = None;
        if let Some((start, end)) = sel {
            self.text.drain(start..end);
            self.cursor = start;
        }
        let pos = clamp_cursor(&self.text, self.cursor);
        self.text.insert_str(pos, s);
        self.cursor = pos + s.len();
    }

    fn delete_to(&mut self, boundary: impl FnOnce(&str, usize) -> usize) -> bool {
        let (start, end) = self.selection_range().unwrap_or_else(|| {
            let cursor = clamp_cursor(&self.text, self.cursor);
            let other = boundary(&self.text, cursor);
            (cursor.min(other), cursor.max(other))
        });
        if start == end {
            return false;
        }
        self.push_undo();
        self.sel_anchor = None;
        self.text.drain(start..end);
        self.cursor = start;
        true
    }

    pub fn backspace(&mut self) -> bool {
        self.delete_to(|text, c| text[..c].char_indices().next_back().map_or(0, |(i, _)| i))
    }

    pub fn delete_forward(&mut self) -> bool {
        self.delete_to(|text, c| c + text[c..].chars().next().map_or(0, char::len_utf8))
    }

    pub fn delete_word_backward(&mut self) -> bool {
        self.delete_to(prev_word_boundary)
    }

    pub fn delete_word_forward(&mut self) -> bool {
        self.delete_to(next_word_boundary)
    }

    pub fn move_left(&mut self, extend: bool) {
        let sel = self.selection_range();
        if extend && self.sel_anchor.is_none() {
            self.sel_anchor = Some(clamp_cursor(&self.text, self.cursor));
        } else if !extend {
            self.sel_anchor = None;
            if let Some((start, _)) = sel {
                self.cursor = start;
                return;
            }
        }
        let c = clamp_cursor(&self.text, self.cursor);
        if c > 0 {
            self.cursor = self.text[..c]
                .char_indices()
                .next_back()
                .map(|(i, _)| i)
                .unwrap_or(0);
        }
    }

    pub fn move_right(&mut self, extend: bool) {
        let sel = self.selection_range();
        if extend && self.sel_anchor.is_none() {
            self.sel_anchor = Some(clamp_cursor(&self.text, self.cursor));
        } else if !extend {
            self.sel_anchor = None;
            if let Some((_, end)) = sel {
                self.cursor = end;
                return;
            }
        }
        let c = clamp_cursor(&self.text, self.cursor);
        if c < self.text.len() {
            let step = self.text[c..].chars().next().map(|ch| ch.len_utf8()).unwrap_or(0);
            self.cursor = c + step;
        }
    }

    pub fn undo(&mut self) -> bool {
        let Some((prev_buf, prev_cur)) = self.undo_stack.pop() else {
            return false;
        };
        let c = clamp_cursor(&self.text, self.cursor);
        self.redo_stack.push((self.text.clone(), c));
        self.text = prev_buf;
        self.cursor = clamp_cursor(&self.text, prev_cur);
        self.sel_anchor = None;
        self.preedit.clear();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some((next_buf, next_cur)) = self.redo_stack.pop() else {
            return false;
        };
        let c = clamp_cursor(&self.text, self.cursor);
        self.undo_stack.push((self.text.clone(), c));
        self.text = next_buf;
        self.cursor = clamp_cursor(&self.text, next_cur);
        self.sel_anchor = None;
        self.preedit.clear();
        true
    }

    pub fn move_word_left(&mut self, extend: bool) {
        if extend && self.sel_anchor.is_none() {
            self.sel_anchor = Some(clamp_cursor(&self.text, self.cursor));
        } else if !extend {
            self.sel_anchor = None;
        }
        self.cursor = prev_word_boundary(&self.text, self.cursor);
    }

    pub fn move_word_right(&mut self, extend: bool) {
        if extend && self.sel_anchor.is_none() {
            self.sel_anchor = Some(clamp_cursor(&self.text, self.cursor));
        } else if !extend {
            self.sel_anchor = None;
        }
        self.cursor = next_word_boundary(&self.text, self.cursor);
    }

    pub fn move_home(&mut self, extend: bool) {
        if extend && self.sel_anchor.is_none() {
            self.sel_anchor = Some(clamp_cursor(&self.text, self.cursor));
        } else if !extend {
            self.sel_anchor = None;
        }
        let c = clamp_cursor(&self.text, self.cursor);
        self.cursor = self.text[..c].rfind('\n').map(|i| i + 1).unwrap_or(0);
    }

    pub fn move_end(&mut self, extend: bool) {
        if extend && self.sel_anchor.is_none() {
            self.sel_anchor = Some(clamp_cursor(&self.text, self.cursor));
        } else if !extend {
            self.sel_anchor = None;
        }
        let c = clamp_cursor(&self.text, self.cursor);
        self.cursor = self.text[c..].find('\n').map(|i| c + i).unwrap_or(self.text.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapsed_selection_does_not_replace_the_following_text() {
        for by_word in [false, true] {
            let mut buf = InputBuffer::new();
            buf.insert_text("한글abc");
            buf.cursor = "한글".len();
            buf.move_right(true);
            buf.move_left(true);
            assert_eq!(buf.selected_text(), None);
            if by_word {
                assert!(buf.delete_word_backward());
            } else {
                assert!(buf.backspace());
            }
            assert_eq!(buf.selected_text(), None);
            buf.insert_text("새");
            assert_eq!(buf.text, if by_word { "새abc" } else { "한새abc" });
            assert!(buf.undo());
            assert!(buf.undo());
            assert_eq!(buf.text, "한글abc");
        }
    }

    #[test]
    fn forward_delete_normalizes_a_stale_utf8_cursor() {
        for by_word in [false, true] {
            let mut buf = InputBuffer::new();
            buf.insert_text("가 나");
            buf.cursor = 2;
            if by_word {
                assert!(buf.delete_word_forward());
            } else {
                assert!(buf.delete_forward());
            }
            assert_eq!(buf.cursor, 0);
            buf.insert_text("다");
            assert_eq!(buf.text, if by_word { "다나" } else { "다 나" });
        }
    }

    #[test]
    fn select_all_and_replace_utf8() {
        let mut buf = InputBuffer::new();
        buf.insert_text("안녕 rice");
        assert!(buf.select_all());
        assert_eq!(buf.selected_text(), Some("안녕 rice"));
        buf.insert_text("hello");
        assert_eq!(buf.text, "hello");
        assert!(buf.undo());
        assert_eq!(buf.text, "안녕 rice");
        assert!(buf.redo());
        assert_eq!(buf.text, "hello");
    }

    #[test]
    fn selection_with_preedit_offset() {
        let mut buf = InputBuffer::new();
        buf.insert_text("ab");
        buf.move_left(false);
        buf.sel_anchor = Some(0);
        buf.preedit = "가".to_string();
        assert_eq!(buf.selection_range(), Some((0, 1)));
        assert_eq!(buf.selection_range_for_display(), Some((0, 1 + "가".len())));
    }
}
