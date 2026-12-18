use crate::{
    AppState,
    app::{AppCommand, ClipboardRequestKind},
    renderer::TextSpan,
    services::sidebar_status::git::Diff,
    state::git_files::{Action, Filter},
    ui::ClickAction,
};
use neuzot_shell_common::keyboard::evdev_to_ascii;

impl AppState {
    pub(crate) fn point_git_text(&mut self, x: f32, y: f32, press: bool) -> bool {
        let Some(preview) = self.domain.git_preview() else {
            return false;
        };
        let Some(renderer) = &mut self.runtime.renderer else {
            return false;
        };
        let scale = self.domain.drawer.scale.max(1) as f32;
        let handled = preview.text.borrow_mut().point(
            x * scale,
            y * scale,
            press,
            self.runtime.wl.shift_down,
            |text, width, size, dx| {
                let span = TextSpan {
                    text,
                    mono: true,
                    bold: false,
                    italic: false,
                    color: None,
                };
                renderer.hit_test_cursor_rich(
                    std::slice::from_ref(&span),
                    &span.text,
                    width,
                    size * 1.25,
                    size,
                    false,
                    dx,
                    0.,
                )
            },
        );
        if handled {
            renderer.pointer_pos = [x * scale, y * scale];
        }
        self.domain.drawer.dirty |= handled || press;
        handled
    }

    pub(crate) fn end_git_selection(&self) -> bool {
        self.domain
            .git_preview()
            .is_some_and(|p| p.text.borrow_mut().end_drag())
    }

    pub(crate) fn handle_git_key(&mut self, key: u32) {
        let wl = &self.runtime.wl;
        if wl.super_down || wl.alt_down {
            return;
        }
        let (ctrl, shift) = (wl.ctrl_down, wl.shift_down);
        if !wl.ime_preedit.is_empty() && matches!(key, 28 | 96 | 103 | 108) {
            self.commit_ime_preedit();
            self.domain.drawer.dirty = true;
            return;
        }
        let Some(view) = self.domain.control.git.as_ref() else {
            return;
        };
        let preview = view.preview.as_ref();
        let list = preview.is_none() && view.repo_menu.is_none();
        let action = match key {
            30 if ctrl
                && !shift
                && let Some(p) = preview
                && matches!(&p.diff, Some(Diff::Text(s)) if !s.is_empty()) =>
            {
                p.text.borrow_mut().select_patch();
                self.domain.drawer.dirty = true;
                return;
            }
            46 if ctrl
                && !shift
                && preview.is_some_and(|p| p.text.borrow().selected().is_some()) =>
            {
                Action::CopySelection
            }
            46 if ctrl && preview.is_some() => Action::CopyPreview,
            46 if ctrl && list && shift => Action::CopyAll,
            46 if ctrl && list => Action::Copy(view.revision, view.selected),
            33 if ctrl && list => Action::Search,
            38 if ctrl && list => Action::Reset,
            22 if ctrl && list => Action::Untracked,
            19 if ctrl && preview.is_none() => Action::Repositories,
            23 if ctrl && list => Action::Filter(Filter::Incoming),
            28 | 96 if let Some(i) = view.repo_menu => Action::Repository(i.checked_sub(1)),
            28 | 96 if list => Action::File(view.revision, view.selected),
            103 | 108 => view.step(if key == 103 { -1 } else { 1 }),
            104 | 109 => {
                let n = view.position();
                let jump = self
                    .domain
                    .drawer
                    .hitboxes
                    .iter()
                    .find_map(|h| match h.action {
                        ClickAction::Git(Action::Jump(i))
                            if (i > n && key == 109) || (i < n && key == 104) =>
                        {
                            Some(i)
                        }
                        _ => None,
                    });
                let Some(i) = jump else {
                    return;
                };
                Action::Jump(i)
            }
            102 if !view.searching => Action::Jump(0),
            107 if !view.searching && preview.is_none() => Action::Jump(usize::MAX),
            14 if !view.searching => Action::Back,
            53 if !ctrl && list && !view.searching => Action::Search,
            15 | 105 | 106 if view.repo_menu.is_none() && (key == 15 || !view.searching) => {
                let next = |i: usize, n: usize| {
                    (i + if key == 105 || (key == 15 && shift) {
                        n - 1
                    } else {
                        1
                    }) % n
                };
                if let Some(p) = preview {
                    let index = p
                        .scopes
                        .iter()
                        .position(|s| *s == p.scope)
                        .unwrap_or_default();
                    Action::Scope(p.scopes[next(index, p.scopes.len())])
                } else {
                    let filters = Filter::ALL;
                    Action::Filter(
                        filters[next(view.filter.index().min(filters.len() - 1), filters.len())],
                    )
                }
            }
            _ if view.searching => {
                match key {
                    47 if ctrl => {
                        self.request_clipboard(false, ClipboardRequestKind::PasteIntoActiveInput)
                    }
                    30 if ctrl => {
                        self.move_cursor_home(false);
                        self.move_cursor_end(true);
                    }
                    14 if ctrl => self.delete_word_backward(),
                    14 => self.backspace_at_cursor(),
                    111 if ctrl => self.delete_word_forward(),
                    111 => self.delete_at_cursor(),
                    105 if ctrl => self.move_cursor_word_left(shift),
                    105 => self.move_cursor_left(shift),
                    106 if ctrl => self.move_cursor_word_right(shift),
                    106 => self.move_cursor_right(shift),
                    102 => self.move_cursor_home(shift),
                    107 => self.move_cursor_end(shift),
                    _ if !ctrl && let Some(ch) = evdev_to_ascii(key, shift) => {
                        self.insert_at_cursor(ch.encode_utf8(&mut [0; 4]));
                    }
                    _ => return,
                }
                self.domain.drawer.dirty = true;
                return;
            }
            _ => return,
        };
        self.dispatch(AppCommand::Click(ClickAction::Git(action)));
    }
}
