use super::{AppCommand, SideEffect};
use crate::AppState;
use crate::services::file_preview::Request as PreviewRequest;
use crate::services::files::{Reply, Request, ResultData, Work};
use crate::state::files::{Action, Busy, FilesState, Notice, Page, Preference};
use crate::state::scrollbar::ScrollTarget;
use crate::state::{DomainState, TabId, drawer::SurfaceMode};
use crate::ui::ClickAction;
use neuzot_file_system::{Change, Directory, Entry, Error, Kind};
use rice_input::InputBuffer;
use std::path::PathBuf;

impl FilesState {
    fn start(&mut self, work: Work, effects: &mut Vec<SideEffect>) {
        self.last_click = None;
        self.serial = self.serial.wrapping_add(1);
        self.busy = match work {
            Work::Read(..) => Some(Busy::Reading),
            Work::Apply(..) => Some(Busy::Changing),
            Work::Attach { .. } => Some(Busy::Attaching),
            Work::Open(_) | Work::Copy(_) => None,
        };
        effects.push(SideEffect::FileRequest(Box::new(Request {
            serial: self.serial,
            work,
        })));
    }

    fn read(&mut self, effects: &mut Vec<SideEffect>) {
        self.select_parent();
        self.last_click = None;
        self.preview.invalidate();
        self.start(Work::Read(self.page.location.clone()), effects);
    }

    fn refresh(&mut self, effects: &mut Vec<SideEffect>) {
        let child = self.child_focus.take().or_else(|| self.child_path());
        self.read(effects);
        self.child_focus = child;
    }

    fn navigate(&mut self, to: PathBuf, effects: &mut Vec<SideEffect>) {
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

    fn change(&self) -> Option<(Directory, Change)> {
        let name = self.name.text.clone();
        match (self.editing?, &self.edit_item) {
            (Action::NewFile, _) => Some((self.page.directory.clone()?, Change::NewFile(name))),
            (Action::NewFolder, _) => Some((self.page.directory.clone()?, Change::NewFolder(name))),
            (Action::Rename, Some((dir, entry))) => {
                Some((dir.clone(), Change::Rename(entry.clone(), name)))
            }
            (Action::Trash, Some((dir, entry))) => {
                Some((dir.clone(), Change::Trash(entry.clone())))
            }
            _ => None,
        }
    }

    fn finish_edit(&mut self) {
        self.switch_input();
        self.name = InputBuffer::new();
        self.editing = None;
        self.edit_item = None;
    }
}

impl DomainState {
    pub(crate) fn files_action(&mut self, action: Action, effects: &mut Vec<SideEffect>) {
        use Action::*;
        if !self.files_active() || !self.files.allowed(action) {
            return;
        }
        let f = &mut self.files;
        let epoch = f.input_epoch;
        if !matches!(action, Select(_) | SelectPreview(..)) {
            f.last_click = None;
        }
        effects.push(SideEffect::Redraw);
        if action == Confirm
            && f.editing == Some(Trash)
            && !self
                .drawer
                .hitboxes
                .iter()
                .any(|h| h.action == ClickAction::Files(Confirm))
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
        let rendered = |a| {
            self.drawer
                .hitboxes
                .iter()
                .any(|h| h.action == ClickAction::Files(a))
        };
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
                self.drawer.scroll_drag = None;
                effects.push(SideEffect::SaveAppConfig);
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
                        self.files_action(Open, effects);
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
                        f.start(Work::Open(row.path().to_owned()), effects);
                    }
                }
            }
            CopyPath => {
                if let Some(path) = f.target().map(Entry::path) {
                    f.start(Work::Copy(path.to_owned()), effects);
                }
            }
            Terminal => {
                if let Some(path) = f.terminal_path() {
                    effects.push(SideEffect::TerminalAt(path.to_owned()));
                }
            }
            Attach => {
                if !self.ai.can_add_attachment() {
                    f.notice = Some(Notice::AttachmentLimit);
                } else if self.ai.is_waiting_auth_code() {
                    f.notice = Some(Notice::AttachmentFailed);
                } else if let Some(row) = f.target() {
                    f.start(
                        Work::Attach {
                            path: row.path().to_owned(),
                            kind: row.kind(),
                            generation: self.ai.gen_id,
                            session: self.ai.active_session_id.clone(),
                        },
                        effects,
                    );
                }
            }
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
                if let Some((directory, change)) = f.change() {
                    f.start(Work::Apply(directory, change), effects);
                }
            }
        }
        if f.input_epoch != epoch {
            self.drawer
                .hitboxes
                .retain(|h| !matches!(h.action, ClickAction::Files(_)));
            self.drawer.active_input_box = None;
            self.drawer.mouse_selecting = false;
            self.drawer.reset_cursor_blink();
            effects.push(SideEffect::ResetImeInput);
        }
    }

    pub(crate) fn finish_files(&mut self, reply: Reply) -> Vec<SideEffect> {
        let files_active = self.files_active();
        let f = &mut self.files;
        if reply.serial != f.serial {
            return vec![];
        }
        let busy = f.busy.take();
        let mut effects = vec![SideEffect::Redraw];
        let drawer = &mut self.drawer;
        if busy.is_some() && files_active {
            drawer
                .hitboxes
                .retain(|h| !matches!(h.action, ClickAction::Files(_)));
            drawer.scroll_drag = None;
        }
        match reply.result {
            Ok(ResultData::Feedback(path, notice)) => {
                if !files_active
                    || f.editing.is_some()
                    || f.target().map(Entry::path) != Some(path.as_path())
                {
                    return vec![];
                }
                f.notice = Some(notice);
                if notice == Notice::Copied {
                    drawer.set_copied_feedback(None);
                }
            }
            Ok(_) if busy.is_none() => return vec![],
            Ok(ResultData::Listing(dir, rows)) => {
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
                if drawer.surface_mode == SurfaceMode::Drawer
                    && files_active
                    && drawer.drawer_focused
                    && !drawer.compact
                    && !drawer.menu_open
                    && !drawer.info_modal_open
                    && self.ai.gen_id == generation
                    && self.ai.active_session_id == session
                    && !self.ai.is_waiting_auth_code()
                    && self.ai.push_attachment(att)
                {
                    self.ai.history_open = false;
                    effects.extend(super::reducer::reduce(self, AppCommand::OpenTab(TabId::Ai)));
                } else {
                    f.notice = Some(Notice::AttachmentFailed);
                }
            }
            Err(error) => {
                if busy == Some(Busy::Reading) {
                    f.page.install(None, vec![], None);
                    f.page.load_error = Some(error);
                    f.notice = None;
                } else {
                    if matches!(
                        error,
                        Notice::Local(Error::Changed | Error::Io(
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                        ))
                    ) {
                        if f.editing.is_some() {
                            f.finish_edit();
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

impl AppState {
    pub(crate) fn sync_file_changes(&mut self) {
        let watches = &mut self.runtime.file_watches;
        let drawer = &self.domain.drawer;
        if !self.domain.files_active()
            || drawer.surface_mode != SurfaceMode::Drawer
            || drawer.compact
        {
            watches.clear();
            return;
        }
        let files = &mut self.domain.files;
        // Leave events queued while an editor or a file operation owns the selection.
        if !files.allowed(Action::Refresh) || !self.runtime.wl.ime_preedit.is_empty() {
            return;
        }
        if files.page.directory.is_none() {
            watches.clear();
            return;
        }
        let panes = files.preview.columns.panes();
        watches.resize_with(1 + panes.len(), Default::default);
        watches[0].sync(&files.page.location);
        for (watch, pane) in watches[1..].iter_mut().zip(panes) {
            watch.sync(pane.directory.path());
        }
        if watches.iter().any(|watch| watch.take_changed()) {
            let mut effects = vec![SideEffect::Redraw];
            files.refresh(&mut effects);
            self.execute_effects(effects);
        }
    }

    pub(crate) fn sync_file_preview(&mut self) {
        let visible = self.domain.files_active()
            && self.domain.drawer.surface_mode == SurfaceMode::Drawer
            && !self.domain.drawer.compact;
        let drawer = &mut self.domain.drawer;
        let files = &mut self.domain.files;
        if let Some(request) = files.sync_preview(visible, &self.runtime.wl.ime_preedit) {
            if !matches!(request, PreviewRequest::Playback { .. })
                && drawer.scroll_drag.is_some_and(|drag| {
                    matches!(
                        drag.target,
                        ScrollTarget::FilePreview | ScrollTarget::FileColumn(_)
                    )
                })
            {
                drawer.scroll_drag = None;
            }
            if self.runtime.preview_tx.send(request).is_err() {
                files.child_focus = None;
                files.preview.worker_failed();
            }
            drawer.dirty |= visible;
        }
    }

    pub(crate) fn handle_file_key(&mut self, key: u32) -> bool {
        use Action::*;
        let wl = &self.runtime.wl;
        let f = &mut self.domain.files;
        let ctrl = wl.ctrl_down;
        let shift = wl.shift_down;
        let alt = wl.alt_down;
        if wl.super_down {
            return false;
        }
        if !wl.ime_preedit.is_empty() && matches!(key, 1 | 28 | 96 | 103 | 108) {
            if key == 1 {
                self.reset_ime_input();
            } else {
                self.commit_ime_preedit();
            }
            self.domain.drawer.dirty = true;
            return true;
        }
        if wl.ime_preedit.is_empty() && !ctrl && !shift && !alt && f.column_key(key) {
            self.domain.drawer.dirty = true;
            return true;
        }
        if f.editing.is_none() && wl.ime_preedit.is_empty() && f.preview.key(key, ctrl, shift, alt)
        {
            f.last_click = None;
            f.notice = None;
            self.domain.drawer.dirty = true;
            return true;
        }
        let action = if f.editing.is_some() {
            match key {
                1 => Cancel,
                28 | 96 => Confirm,
                _ => return f.editing == Some(Trash) || f.busy == Some(Busy::Changing),
            }
        } else {
            match key {
                103 if alt => Up,
                102 if alt => Home,
                14 if !ctrl && !f.searching() && wl.ime_preedit.is_empty() => Up,
                63 => Refresh,
                19 if ctrl => Refresh,
                35 if ctrl => ToggleHidden,
                49 if ctrl && shift => NewFolder,
                49 if ctrl => NewFile,
                46 if ctrl && shift => CopyPath,
                20 if ctrl => Terminal,
                30 if ctrl && shift => Attach,
                33 if ctrl && f.show_search => {
                    self.domain.files.page.input.select_all();
                    self.domain.drawer.reset_cursor_blink();
                    self.domain.drawer.dirty = true;
                    return true;
                }
                60 => Rename,
                61 if !ctrl && !shift && !alt => TogglePreview,
                111 if ctrl && shift => Trash,
                111 if !ctrl && !f.searching() && wl.ime_preedit.is_empty() => Trash,
                28 | 96 => Open,
                103 | 108 | 104 | 109 => {
                    f.select_parent();
                    f.last_click = None;
                    let step = if matches!(key, 104 | 109) {
                        f.page.capacity as isize
                    } else {
                        1
                    };
                    self.domain.files.page.move_by(if matches!(key, 103 | 104) {
                        -step
                    } else {
                        step
                    });
                    if !self.domain.files.page.rows.is_empty() {
                        self.domain.files.notice = None;
                    }
                    self.domain.drawer.dirty = true;
                    return true;
                }
                _ => return false,
            }
        };
        self.dispatch(AppCommand::Click(ClickAction::Files(action)));
        true
    }
}
