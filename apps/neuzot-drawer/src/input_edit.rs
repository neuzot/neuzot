use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::{
    ContentHint, ContentPurpose,
};

use crate::AppState;
use crate::state::TabId;

impl AppState {
    pub(crate) fn active_input_buf(&self) -> Option<&rice_input::InputBuffer> {
        self.domain.active_input()
    }

    pub(crate) fn active_input_buf_mut(&mut self) -> Option<&mut rice_input::InputBuffer> {
        self.domain.active_input_mut()
    }

    pub(crate) fn active_input_with_cursor(&self) -> Option<(&str, usize)> {
        self.active_input_buf().map(|b| (b.text.as_str(), b.cursor))
    }

    pub(crate) fn active_input_with_cursor_mut(&mut self) -> Option<(&mut String, &mut usize)> {
        self.active_input_buf_mut()
            .map(|b| (&mut b.text, &mut b.cursor))
    }

    pub(crate) fn clear_selection(&mut self) {
        if let Some(b) = self.active_input_buf_mut() {
            b.sel_anchor = None;
        }
    }

    pub(crate) fn set_selection_anchor(&mut self, anchor: Option<usize>) {
        if let Some(b) = self.active_input_buf_mut() {
            b.sel_anchor = anchor;
        }
    }

    pub(crate) fn selection_range(&self) -> Option<(usize, usize)> {
        self.active_input_buf()?.selection_range()
    }

    pub(crate) fn clamp_cursor(buf: &str, cursor: usize) -> usize {
        rice_input::clamp_cursor(buf, cursor)
    }

    pub(crate) fn push_undo_snapshot(&mut self) {
        if self.domain.drawer.active_tab != TabId::Term
            && let Some(b) = self.active_input_buf_mut()
        {
            b.push_undo();
        }
    }

    pub(crate) fn undo_active_input(&mut self) -> bool {
        let tab = self.domain.drawer.active_tab;
        if tab == TabId::Term {
            return false;
        }
        let Some(buf) = self.domain.active_input_mut() else {
            return false;
        };
        if !buf.undo() {
            return false;
        }
        self.runtime.wl.ime_preedit.clear();
        self.domain.drawer.reset_cursor_blink();
        if self.domain.apps_active() {
            self.domain.apps.reset_selection();
        } else if self.domain.keyboard_search_active() {
            self.domain.kbd.term_scroll = 0.0;
        }
        true
    }

    pub(crate) fn redo_active_input(&mut self) -> bool {
        let tab = self.domain.drawer.active_tab;
        if tab == TabId::Term {
            return false;
        }
        let Some(buf) = self.domain.active_input_mut() else {
            return false;
        };
        if !buf.redo() {
            return false;
        }
        self.runtime.wl.ime_preedit.clear();
        self.domain.drawer.reset_cursor_blink();
        if self.domain.apps_active() {
            self.domain.apps.reset_selection();
        } else if self.domain.keyboard_search_active() {
            self.domain.kbd.term_scroll = 0.0;
        }
        true
    }

    pub(crate) fn deactivate_text_input(&mut self) {
        let wl = &mut self.runtime.wl;
        if let Some(ti) = &wl.text_input {
            ti.disable();
            ti.commit();
        }
        wl.ime_preedit.clear();
        wl.ime_pending_preedit = None;
        wl.ime_pending_commit = None;
    }

    pub(crate) fn reset_ime_input(&mut self) {
        let had_ime = !self.runtime.wl.ime_preedit.is_empty()
            || self.runtime.wl.ime_pending_preedit.is_some()
            || self.runtime.wl.ime_pending_commit.is_some();
        self.runtime.wl.ime_preedit.clear();
        self.runtime.wl.ime_pending_preedit = None;
        self.runtime.wl.ime_pending_commit = None;
        if had_ime && let Some(ref ti) = self.runtime.wl.text_input {
            ti.disable();
            if self.domain.drawer.drawer_focused {
                ti.enable();
                ti.set_content_type(ContentHint::None, ContentPurpose::Normal);
                let [x, y, w, h] = self.runtime.wl.ime_cursor_rect;
                ti.set_cursor_rectangle(x, y, w, h);
                ti.commit();
            }
        }
    }

    pub(crate) fn commit_ime_preedit(&mut self) {
        if !self.runtime.wl.ime_preedit.is_empty() {
            let pre = std::mem::take(&mut self.runtime.wl.ime_preedit);
            self.insert_at_cursor(&pre);
        }
        self.runtime.wl.ime_pending_preedit = None;
        self.runtime.wl.ime_pending_commit = None;
        if let Some(ref ti) = self.runtime.wl.text_input {
            ti.disable();
            if self.domain.drawer.drawer_focused || self.domain.locus.is_open {
                ti.enable();
                ti.set_content_type(ContentHint::None, ContentPurpose::Normal);
                let [x, y, w, h] = self.runtime.wl.ime_cursor_rect;
                ti.set_cursor_rectangle(x, y, w, h);
                ti.commit();
            }
        }
    }

    pub(crate) fn update_ime_cursor_rect(
        &mut self,
        x_px: f32,
        y_px: f32,
        w_px: f32,
        h_px: f32,
        scale: i32,
    ) {
        let s = scale.max(1) as f32;
        let rect = [
            (x_px / s).round() as i32,
            (y_px / s).round() as i32,
            (w_px / s).round().max(1.0) as i32,
            (h_px / s).round().max(1.0) as i32,
        ];
        if rect != self.runtime.wl.ime_cursor_rect {
            self.runtime.wl.ime_cursor_rect = rect;
            if (self.domain.drawer.drawer_focused || self.domain.locus.is_open)
                && let Some(ref ti) = self.runtime.wl.text_input
            {
                ti.set_cursor_rectangle(rect[0], rect[1], rect[2], rect[3]);
                ti.commit();
            }
        }
    }

    pub(crate) fn insert_at_cursor(&mut self, text: &str) {
        self.domain.drawer.reset_cursor_blink();
        if self.domain.keyboard_search_active() {
            self.domain.kbd.term_scroll = 0.0;
        }
        if let Some(b) = self.active_input_buf_mut() {
            b.insert_text(text);
        }
    }

    pub(crate) fn backspace_at_cursor(&mut self) {
        self.domain.drawer.reset_cursor_blink();
        let memo = self.domain.editing_memo();
        if let Some(b) = self.active_input_buf_mut() {
            if memo {
                crate::state::memo::edit::select_crlf(b, false);
            }
            b.backspace();
        }
    }

    pub(crate) fn delete_at_cursor(&mut self) {
        let memo = self.domain.editing_memo();
        if let Some(b) = self.active_input_buf_mut() {
            if memo {
                crate::state::memo::edit::select_crlf(b, true);
            }
            b.delete_forward();
        }
    }

    pub(crate) fn delete_word_backward(&mut self) {
        self.domain.drawer.reset_cursor_blink();
        if let Some(b) = self.active_input_buf_mut() {
            b.delete_word_backward();
        }
    }

    pub(crate) fn delete_word_forward(&mut self) {
        self.domain.drawer.reset_cursor_blink();
        if let Some(b) = self.active_input_buf_mut() {
            b.delete_word_forward();
        }
    }

    pub(crate) fn move_cursor_word_left(&mut self, extend: bool) {
        self.domain.drawer.reset_cursor_blink();
        if let Some(b) = self.active_input_buf_mut() {
            b.move_word_left(extend);
        }
    }

    pub(crate) fn move_cursor_word_right(&mut self, extend: bool) {
        self.domain.drawer.reset_cursor_blink();
        if let Some(b) = self.active_input_buf_mut() {
            b.move_word_right(extend);
        }
    }

    pub(crate) fn move_cursor_left(&mut self, extend: bool) {
        self.domain.drawer.reset_cursor_blink();
        let memo = self.domain.editing_memo();
        if let Some(b) = self.active_input_buf_mut() {
            b.move_left(extend);
            if memo {
                crate::state::memo::edit::skip_crlf(b, false);
            }
        }
    }

    pub(crate) fn move_cursor_right(&mut self, extend: bool) {
        self.domain.drawer.reset_cursor_blink();
        let memo = self.domain.editing_memo();
        if let Some(b) = self.active_input_buf_mut() {
            b.move_right(extend);
            if memo {
                crate::state::memo::edit::skip_crlf(b, true);
            }
        }
    }

    pub(crate) fn move_cursor_home(&mut self, extend: bool) {
        self.domain.drawer.reset_cursor_blink();
        let to_doc = self.runtime.wl.ctrl_down;
        if let Some(b) = self.active_input_buf_mut() {
            if to_doc {
                if extend && b.sel_anchor.is_none() {
                    b.sel_anchor = Some(rice_input::clamp_cursor(&b.text, b.cursor));
                } else if !extend {
                    b.sel_anchor = None;
                }
                b.cursor = 0;
            } else {
                b.move_home(extend);
            }
        }
    }

    pub(crate) fn move_cursor_end(&mut self, extend: bool) {
        self.domain.drawer.reset_cursor_blink();
        let memo = self.domain.editing_memo();
        let to_doc = self.runtime.wl.ctrl_down;
        if let Some(b) = self.active_input_buf_mut() {
            if to_doc {
                if extend && b.sel_anchor.is_none() {
                    b.sel_anchor = Some(rice_input::clamp_cursor(&b.text, b.cursor));
                } else if !extend {
                    b.sel_anchor = None;
                }
                b.cursor = b.text.len();
            } else {
                b.move_end(extend);
                if memo {
                    crate::state::memo::edit::skip_crlf(b, false);
                }
            }
        }
    }

    pub(crate) fn move_cursor_vertical(&mut self, delta_lines: i32, extend: bool) {
        self.commit_ime_preedit();
        self.domain.drawer.reset_cursor_blink();
        if let Some(b) = self.active_input_buf_mut() {
            if extend && b.sel_anchor.is_none() {
                b.sel_anchor = Some(rice_input::clamp_cursor(&b.text, b.cursor));
            } else if !extend {
                b.sel_anchor = None;
            }
        }
        if self.domain.editing_memo() {
            let memo = &mut self.domain.memo;
            if memo.layout.current(&memo.editor.text) {
                memo.editor.cursor = memo.layout.vertical(memo.editor.cursor, delta_lines);
            }
            return;
        }
        let Some((_, _, bw, _, bfs)) = self.domain.drawer.active_input_box else {
            return;
        };
        let Some((buf_copy, cur)) = self
            .active_input_with_cursor()
            .map(|(b, c)| (b.to_string(), Self::clamp_cursor(b, c)))
        else {
            return;
        };
        let next_pos = self.runtime.renderer.as_mut().map(|r| {
            let line_h = bfs * 1.25;
            let (cx, cy) = r.measure_cursor_offset(&buf_copy, cur, bw, 100_000.0, bfs);
            let target_y = cy + (delta_lines as f32) * line_h + line_h * 0.4;
            if target_y < 0.0 {
                0
            } else {
                r.hit_test_cursor(&buf_copy, bw, 100_000.0, bfs, cx, target_y)
            }
        });
        if let Some(pos) = next_pos
            && let Some(b) = self.active_input_buf_mut()
        {
            b.cursor = pos;
        }
    }
}
