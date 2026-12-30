//! Translate visible input into requests. Each reply is associated with the
//! selection generation that originated it. The host owns rendering and IME.
use super::{
    files::{Action, Busy, FilesState, Notice, Page, Preference},
    jobs::{Reply, Request, ResultData, Work},
};
use crate::attachment::Attachment;
use neuzot_file_system::{Entry, Error, Kind};
use crate::files::operations::Submission;
use rice_input::InputBuffer;
use std::path::PathBuf;

pub enum Effect {
    Redraw,
    Invalidate,
    EditorChanged,
    FileRequest(Box<Request>),
    Save(Preference),
    TerminalAt(PathBuf),
    Copied,
    Attach(Attachment, u64, Option<String>),
}

pub enum Key {
    Ignore,
    Redraw,
    SelectAll,
    Action(Action),
}

impl<L: Default> FilesState<L> {
    fn start(&mut self, work: Work, effects: &mut Vec<Effect>) {
        self.last_click = None;
        self.serial = self.serial.wrapping_add(1);
        self.busy = match work {
            Work::Read(..) => Some(Busy::Reading),
            Work::Submit(..) => Some(Busy::Changing),
            Work::Attach { .. } => Some(Busy::Attaching),
            Work::Open(_) | Work::Copy(_) | Work::Watch(_) | Work::PickAttachment { .. } => None,
        };
        effects.push(Effect::FileRequest(Box::new(Request {
            serial: self.serial,
            work,
        })));
    }

    fn read(&mut self, effects: &mut Vec<Effect>) {
        self.select_parent();
        self.last_click = None;
        self.preview.invalidate();
        self.watches.clear();
        self.watching.clear();
        self.start(Work::Read(self.page.location.clone()), effects);
    }

    fn refresh(&mut self, effects: &mut Vec<Effect>) {
        let child = self.child_focus.take().or_else(|| self.child_path());
        self.read(effects);
        self.child_focus = child;
    }

    fn navigate(&mut self, to: PathBuf, effects: &mut Vec<Effect>) {
        let old = std::mem::replace(&mut self.page, Page::new(to));
        // The reply can arrive before the first frame of the new directory.
        // Keep the real viewport when revealing the child in its parent.
        self.page.capacity = old.capacity;
        self.focus =
            (old.location.parent() == Some(self.page.location.as_path())).then_some(old.location);
        self.switch_input();
        self.read(effects);
    }

    fn begin_edit(&mut self, action: Action) {
        self.switch_input();
        self.name = InputBuffer::new();
        if matches!(action, Action::Rename | Action::Trash) {
            let (Some(dir), Some(item)) = (self.target_directory(), self.target()) else {
                return;
            };
            let selected = (dir.clone(), item.clone());
            if action == Action::Rename {
                self.name.text = selected.1.name().into_owned();
                self.name.select_all();
            }
            self.edit_item = Some(selected);
        }
        self.editing = Some(action);
    }

    fn submission(&self) -> Option<Submission> {
        let action = self.controls.form(self.editing?)?.action;
        let (directory, target) = match &self.edit_item {
            Some((dir, entry)) => (dir.clone(), Some(entry.clone())),
            None => (self.page.directory.clone()?, None),
        };
        Some(Submission { action, directory, target, name: self.name.text.clone() })
    }

    fn finish_edit(&mut self) {
        self.switch_input();
        self.name = InputBuffer::new();
        self.editing = None;
        self.edit_item = None;
    }
}


impl<L: Default> FilesState<L> {
    pub fn action(
        &mut self, action: Action, rendered: &dyn Fn(Action) -> bool,
        target: &dyn Fn() -> Result<(u64, Option<String>), Notice>,
        effects: &mut Vec<Effect>,
    ) {
        use Action::*;
        if !self.allowed(action) { return; }
        let f = self;
        let epoch = f.input_epoch;
        if !matches!(action, Select(_) | SelectPreview(..)) {
            f.last_click = None;
        }
        effects.push(Effect::Redraw);
        if action == Confirm
            && f.editing == Some(Trash)
            && !rendered(Confirm)
        {
            return;
        }
        if matches!(
            action,
            Select(_)
                | SelectPreview(..)
                | Activate(_)
                | Open
                | Rename
                | Trash
                | Terminal
                | Attach
                | CopyPath
        ) && !f.page.filter_current(f.show_search)
        {
            return;
        }
        if !matches!(action, Clear | ToggleHidden) {
            f.notice = None;
        }
        // Only act on visible rows of the last rendered filter. In particular a
        // wheel scroll cannot turn Delete into a command on an invisible file.
        if matches!(action, Open | Rename | Trash | Terminal | Attach | CopyPath) {
            if let Some(child @ SelectPreview(id, index)) = f.preview.columns.action() {
                if !f.allowed(child) || !rendered(child) {
                    if let Some(col) = f.preview.columns.get_mut(id) {
                        col.reveal(index);
                    }
                    return;
                }
            } else if let Some(index) = f.page.selected_index()
                && (!f.page.visible(index) || !rendered(Select(index)))
            {
                f.page.reveal();
                return;
            }
        }
        match action {
            Home => f.navigate(f.home.clone(), effects),
            Up => {
                if let Some(parent) = f.page.location.parent() {
                    f.navigate(parent.to_owned(), effects);
                }
            }
            Refresh | Retry => f.refresh(effects),
            ToggleHidden | TogglePreview => {
                let pref = if action == ToggleHidden {
                    Preference::Hidden
                } else {
                    Preference::Preview
                };
                f.toggle_preference(pref);
                effects.push(Effect::Invalidate);
                effects.push(Effect::Save(pref));
            }
            ZoomIn | ZoomOut | ZoomFit | PreviousPage | NextPage | TogglePlayback => {
                f.preview.apply(action);
            }
            Clear => {
                f.page.input.select_all();
                f.page.input.backspace();
                f.sync_filter("");
                f.switch_input();
            }
            Select(i) | Activate(i) => {
                if let Some(index) = f.page.filtered.iter().position(|&row| row == i) {
                    f.select_parent();
                    f.page.selected = index;
                    if matches!(action, Activate(_)) {
                        f.action(Open, rendered, target, effects);
                    }
                }
                return;
            }
            ColumnParent(id) => {
                if rendered(action) {
                    f.child_focus = None;
                    f.preview.columns.return_to(id);
                }
            }
            SelectPreview(id, i) => {
                if rendered(action) {
                    f.child_focus = None;
                    f.preview.columns.select(id, i);
                }
            }
            Open => {
                if let Some(row) = f.target() {
                    if row.kind() == Kind::Folder {
                        f.navigate(row.path().to_owned(), effects);
                    } else {
                        f.start(Work::Open(row.clone()), effects);
                    }
                }
            }
            CopyPath => {
                if let Some(entry) = f.target() {
                    f.start(Work::Copy(entry.clone()), effects);
                }
            }
            Terminal => {
                if let Some(path) = f.terminal_path() {
                    effects.push(Effect::TerminalAt(path.to_owned()));
                }
            }
            Attach => match target() {
                Err(notice) => f.notice = Some(notice),
                Ok((generation, session)) => {
                    if let Some(entry) = f.target().cloned() {
                        f.start(Work::Attach { entry, generation, session }, effects);
                    }
                }
            },
            NewFile | NewFolder | Rename | Trash => f.begin_edit(action),
            Cancel => f.finish_edit(),
            // An unchanged display name may contain replacement characters for
            // a non-UTF-8 filename. Do not write that lossy string back to disk.
            Confirm
                if f.editing == Some(Rename)
                    && f.edit_item
                        .as_ref()
                        .is_some_and(|(_, item)| item.name() == f.name.text) =>
            {
                f.finish_edit();
            }
            Confirm => {
                if let Some(form) = f.submission() {
                    f.start(Work::Submit(form), effects);
                }
            }
        }
        if f.input_epoch != epoch {
            effects.push(Effect::EditorChanged);
        }
    }

    pub fn finish(&mut self, reply: Reply, visible: bool) -> Vec<Effect> {
        let f = self;
        if let Ok(ResultData::Watching(watch)) = reply.result {
            if visible && f.watching.contains(&watch.path) {
                f.watching.retain(|path| path != &watch.path);
                f.watches.push(watch);
            }
            return vec![];
        }
        if reply.serial != f.serial { return vec![]; }
        let busy = f.busy.take();
        let mut effects = vec![Effect::Redraw];
        if busy.is_some() && visible {
            effects.push(Effect::Invalidate);
        }
        match reply.result {
            Ok(ResultData::Feedback(path, notice)) => {
                if !visible
                    || f.editing.is_some()
                    || f.target().map(Entry::path) != Some(path.as_path())
                {
                    return vec![];
                }
                f.notice = Some(notice);
                if notice == Notice::Copied {
                    effects.push(Effect::Copied);
                }
            }
            Ok(_) if busy.is_none() => return vec![],
            Ok(ResultData::Listing(dir, rows, watch, controls)) => {
                f.controls = controls;
                if visible { f.watches.push(watch); }
                f.sync_filter("");
                f.page.install(Some(dir), rows, f.focus.take().as_deref());
            }
            Ok(ResultData::Changed(path)) => {
                let child_parent = f
                    .edit_item
                    .as_ref()
                    .filter(|(dir, _)| f.page.directory.as_ref() != Some(dir))
                    .map(|(dir, _)| dir.path().to_owned());
                f.finish_edit();
                effects.push(Effect::EditorChanged);
                if let Some(parent) = child_parent {
                    if let Some(path) = &path {
                        f.show_hidden |= path
                            .file_name()
                            .is_some_and(|s| s.as_encoded_bytes().starts_with(b"."));
                    } else {
                        f.notice = Some(Notice::Trashed);
                    }
                    f.focus = f.page.current().map(|row| row.path().to_owned());
                    f.sync_filter("");
                    f.read(&mut effects);
                    f.child_focus = path.or(Some(parent));
                    return effects;
                }
                if let Some(path) = path {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    if f.show_search
                        && !name
                            .to_lowercase()
                            .contains(&f.page.input.text.to_lowercase())
                    {
                        f.page.input = InputBuffer::new();
                    }
                    f.show_hidden |= name.starts_with('.');
                    f.focus = Some(path);
                } else {
                    f.notice = Some(Notice::Trashed);
                }
                f.read(&mut effects);
            }
            Ok(ResultData::Attachment(att, generation, session)) => {
                if visible && busy == Some(Busy::Attaching) {
                    effects.push(Effect::Attach(att, generation, session));
                }
            }
            Ok(ResultData::Picked(..) | ResultData::Watching(_)) => return vec![],
            Err(error) => {
                if busy == Some(Busy::Reading) {
                    f.controls = Default::default();
                    f.page.install(None, vec![], None);
                    f.page.load_error = Some(error);
                    f.notice = None;
                } else if error == Notice::Unconfirmed && busy == Some(Busy::Changing) {
                    // An interrupted edit may already have succeeded. Dismiss the
                    // editor so Enter cannot resubmit it. Refresh is read-only.
                    f.finish_edit();
                    effects.push(Effect::EditorChanged);
                    f.notice = Some(error);
                } else {
                    if matches!(
                        error,
                        Notice::Local(Error::Changed | Error::Io(
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                        ))
                    ) {
                        if f.editing.is_some() {
                            f.finish_edit();
                            effects.push(Effect::EditorChanged);
                        }
                        f.read(&mut effects);
                    }
                    f.notice = Some(error);
                }
            }
        }
        effects
    }
}

impl<L: Default> FilesState<L> {
    pub fn changes(&mut self, visible: bool, composing: bool) -> Vec<Effect> {
        if !visible || self.page.directory.is_none() {
            self.watches.clear();
            self.watching.clear();
            return Vec::new();
        }
        if !self.allowed(Action::Refresh) || composing { return Vec::new(); }
        let mut effects = Vec::new();
        let shown = |path: &PathBuf| *path == self.page.location
            || self.preview.columns.panes().iter().any(|p| p.directory.path() == path);
        self.watches.retain(|w| shown(&w.path));
        self.watching.retain(&shown);
        if self.watches.iter_mut().any(|watch| watch.changed()) {
            effects.push(Effect::Redraw);
            self.refresh(&mut effects);
            return effects;
        }
        for path in std::iter::once(self.page.location.as_path())
            .chain(self.preview.columns.panes().iter().map(|pane| pane.directory.path()))
        {
            if !self.watches.iter().any(|w| w.path == path)
                && !self.watching.iter().any(|p| p == path)
            {
                self.watching.push(path.to_owned());
                effects.push(Effect::FileRequest(Box::new(Request {
                    serial: self.serial, work: Work::Watch(path.to_owned()),
                })));
            }
        }
        effects
    }

    pub fn preview_disconnected(&mut self) {
        self.child_focus = None;
        self.preview.worker_failed();
    }

    pub fn key(&mut self, key: u32, ctrl: bool, shift: bool, alt: bool, composing: bool) -> Key {
        use Action::*;
        let f = self;
        if !composing && !ctrl && !shift && !alt && f.column_key(key) {
            return Key::Redraw;
        }
        if f.editing.is_none() && !composing && f.preview.key(key, ctrl, shift, alt)
        {
            f.last_click = None;
            f.notice = None;
            return Key::Redraw;
        }
        let action = if f.editing.is_some() {
            match key {
                1 => Cancel,
                28 | 96 => Confirm,
                _ => return if f.editing == Some(Trash) || f.busy == Some(Busy::Changing) {
                    Key::Redraw
                } else { Key::Ignore },
            }
        } else {
            match key {
                103 if alt => Up,
                102 if alt => Home,
                14 if !ctrl && !f.searching() && !composing => Up,
                63 => Refresh,
                19 if ctrl => Refresh,
                35 if ctrl => ToggleHidden,
                49 if ctrl && shift => NewFolder,
                49 if ctrl => NewFile,
                46 if ctrl && shift => CopyPath,
                20 if ctrl => Terminal,
                30 if ctrl && shift => Attach,
                33 if ctrl && f.show_search => {
                    f.page.input.select_all();
                    return Key::SelectAll;
                }
                60 => Rename,
                61 if !ctrl && !shift && !alt => TogglePreview,
                111 if ctrl && shift => Trash,
                111 if !ctrl && !f.searching() && !composing => Trash,
                28 | 96 => Open,
                103 | 108 | 104 | 109 => {
                    f.select_parent();
                    f.last_click = None;
                    let step = if matches!(key, 104 | 109) {
                        f.page.capacity as isize
                    } else {
                        1
                    };
                    f.page.move_by(if matches!(key, 103 | 104) {
                        -step
                    } else {
                        step
                    });
                    if !f.page.rows.is_empty() {
                        f.notice = None;
                    }
                    return Key::Redraw;
                }
                _ => return Key::Ignore,
            }
        };
        Key::Action(action)
    }
}
