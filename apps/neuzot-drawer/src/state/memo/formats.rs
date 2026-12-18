//! File identity, the format picker and its keyboard navigation.
use super::{Action, MemoState, Mode, edit, markdown};
use neuzot_formats::Format;
use std::{ffi::OsStr, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Picker {
    Document,
    Fence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Menu {
    Settings,
    Formats(Picker, Format),
}

pub(super) fn summary(name: &OsStr, format: Format, text: &str) -> (String, String) {
    if format == Format::Markdown {
        return markdown::summary(text);
    }
    let mut lines = text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let stem = Path::new(name)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy();
    let generated = stem.len() == 32 && stem.bytes().all(|b| b.is_ascii_hexdigit());
    let title = if generated {
        lines.next().unwrap_or("")
    } else {
        &stem
    };
    (
        title.chars().take(192).collect(),
        lines.next().unwrap_or("").chars().take(256).collect(),
    )
}

impl MemoState {
    pub fn file_format(&self) -> Format {
        self.active_id()
            .and_then(|name| Format::from_path(Path::new(name)))
            .unwrap_or_default()
    }

    pub fn format(&self) -> Format {
        self.document
            .as_ref()
            .and_then(|d| d.choice)
            .unwrap_or_else(|| self.file_format())
    }

    pub fn is_markdown(&self) -> bool {
        self.format() == Format::Markdown
    }

    pub fn in_code(&self) -> bool {
        if !self.is_markdown() {
            return self.format().is_code();
        }
        if self.layout.current(&self.editor.text) {
            return self.layout.code_at(self.editor.cursor);
        }
        markdown::fences(&self.editor.text).any(|block| block.covers(self.editor.cursor))
    }

    pub fn detect_paste(&mut self, text: &str) {
        if self.editing()
            && self.editor.text.is_empty()
            && self
                .document
                .as_ref()
                .is_some_and(|d| d.original.is_none() && d.choice.is_none())
            && let Some(format) = neuzot_formats::detect_paste(text)
        {
            self.set_format(format, false);
        }
    }

    fn set_format(&mut self, format: Format, manual: bool) {
        let Some(doc) = &mut self.document else {
            return;
        };
        if doc.original.is_none() {
            doc.name = Path::new(&doc.name)
                .with_extension(format.extension())
                .into_os_string();
        }
        doc.choice = manual.then_some(format);
        self.session = self.session.wrapping_add(1);
        self.analysis.reset();
        self.images.clear();
    }

    pub(super) fn open_picker(&mut self, picker: Picker) {
        if matches!(self.menu, Some(Menu::Formats(which, _)) if which == picker) {
            self.menu = None;
            return;
        }
        let initial = match picker {
            Picker::Document => self.format(),
            Picker::Fence
                if self.is_markdown() && self.prefs.mode == Mode::Edit && !self.in_code() =>
            {
                Format::Json
            }
            Picker::Fence => return,
        };
        self.menu = Some(Menu::Formats(picker, initial));
    }

    pub(super) fn choose_format(&mut self, format: Format) {
        match self.menu {
            Some(Menu::Formats(Picker::Document, _)) => self.set_format(format, true),
            Some(Menu::Formats(Picker::Fence, _))
                if self.is_markdown() && self.prefs.mode == Mode::Edit =>
            {
                edit::fence(&mut self.editor, format)
            }
            _ => {}
        }
    }

    pub fn picker_key(&mut self, key: u32) -> Option<Action> {
        let Some(Menu::Formats(picker, active)) = self.menu else {
            return None;
        };
        let list = Format::ALL;
        let i = list.iter().position(|&f| f == active).unwrap_or_default();
        let selected = match key {
            28 | 96 => return Some(Action::Choose(active)),
            1 => return Some(Action::Menu),
            103 => i.saturating_sub(2),
            108 => (i + 2).min(list.len() - 1),
            105 => (i + list.len() - 1) % list.len(),
            106 | 15 => (i + 1) % list.len(),
            102 => 0,
            107 => list.len() - 1,
            _ => return None,
        };
        self.menu = Some(Menu::Formats(picker, list[selected]));
        None
    }

    pub fn scroll_preview(&mut self, key: u32, page: f32, line: f32) -> bool {
        if self.view != super::MemoView::Editor || self.prefs.mode != Mode::Preview {
            return false;
        }
        self.input_scroll = match key {
            102 => 0.,
            107 => self.input_scroll_max,
            103 => self.input_scroll - line,
            108 => self.input_scroll + line,
            104 => self.input_scroll - (page - line).max(line),
            109 => self.input_scroll + (page - line).max(line),
            _ => return false,
        }
        .clamp(0., self.input_scroll_max);
        true
    }

    pub fn insert_newline(&mut self, shift: bool) {
        if self.in_code() {
            edit::code_enter(&mut self.editor);
        } else {
            let plain = !self.is_markdown();
            edit::enter(&mut self.editor, shift || plain);
        }
    }

    pub fn indent_selection(&mut self, outdent: bool) -> bool {
        if self.in_code() || !self.is_markdown() {
            edit::code_indent(&mut self.editor, outdent)
        } else {
            edit::indent(&mut self.editor, outdent)
        }
    }
}
