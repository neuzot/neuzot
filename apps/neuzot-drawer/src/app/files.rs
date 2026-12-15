use super::{AppCommand, SideEffect};
use crate::AppState;
use crate::services::file_preview::Request as PreviewRequest;
use crate::services::files::{Reply, Request, ResultData, Work};
use crate::state::files::{Action, Busy, FilesState, Location, Notice, PAGE_SIZE, Page, Row};
use crate::state::scrollbar::ScrollTarget;
use crate::state::{DomainState, TabId, drawer::SurfaceMode};
use crate::ui::ClickAction;
use neuzot_file_system::Change;
use rice_input::InputBuffer;

impl FilesState {
    fn start(&mut self, work: Work, effects: &mut Vec<SideEffect>) {
        self.last_click = None;
        self.serial = self.serial.wrapping_add(1);
        self.busy = match work {
            Work::Read(..) => Some(Busy::Reading),
            Work::Apply(..) => Some(Busy::Changing),
            Work::Attach(..) => Some(Busy::Attaching),
            Work::Open(_) | Work::Copy(_) => None,
        };
        effects.push(SideEffect::FileRequest(Box::new(Request {
            serial: self.serial,
            work,
        })));
    }

    fn read(&mut self, effects: &mut Vec<SideEffect>) {
        self.preview.invalidate();
        self.start(
            Work::Read(self.page.location.clone(), self.page.limit),
            effects,
        );
    }

    fn navigate(&mut self, to: Location, effects: &mut Vec<SideEffect>) {
        let old = std::mem::replace(&mut self.page, Page::new(to));
        // The reply can arrive before the first frame of the new directory.
        // Keep the real viewport when revealing the child in its parent.
        self.page.capacity = old.capacity;
        self.focus =
            (old.location.parent().as_ref() == Some(&self.page.location)).then_some(old.location);
        self.switch_input();
        self.read(effects);
    }

    fn begin_edit(&mut self, action: Action) {
        self.switch_input();
        self.name = InputBuffer::new();
        if action == Action::Rename
            && let Some(item) = self.page.current()
        {
            self.name.text = item.name().into_owned();
            self.name.select_all();
        }
        self.editing = Some(action);
    }

    fn change(&self) -> Option<Change> {
        let name = self.name.text.clone();
        match (self.editing?, self.page.current()) {
            (Action::NewFile, _) => Some(Change::NewFile(name)),
            (Action::NewFolder, _) => Some(Change::NewFolder(name)),
            (Action::Rename, Some(Row::Local(entry))) => Some(Change::Rename(entry.clone(), name)),
            (Action::Trash, Some(Row::Local(entry))) => Some(Change::Trash(entry.clone())),
            _ => None,
        }
    }

    fn finish_edit(&mut self) {
        self.switch_input();
        self.name = InputBuffer::new();
        self.editing = None;
    }
}

impl DomainState {
    pub(crate) fn files_action(&mut self, action: Action, effects: &mut Vec<SideEffect>) {
        use Action::*;
        if self.drawer.active_tab != TabId::Files || !self.files.allowed(action) {
            return;
        }
        let f = &mut self.files;
        let epoch = f.input_epoch;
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
            Select(_) | Activate(_) | Open | Rename | Trash | Terminal | Attach | CopyPath
        ) && !f.page.filter_current()
        {
            return;
        }
        if !matches!(action, Clear | ToggleHidden) {
            f.notice = None;
        }
        // Only act on visible rows of the last rendered filter. In particular a
        // wheel scroll cannot turn Delete into a command on an invisible file.
        if matches!(action, Open | Rename | Trash | Terminal | Attach | CopyPath)
            && let Some(index) = f.page.selected_index()
            && (!f.page.visible(index)
                || !self
                    .drawer
                    .hitboxes
                    .iter()
                    .any(|h| h.action == ClickAction::Files(Select(index))))
        {
            f.page.reveal();
            return;
        }
        match action {
            Local | Store => {
                if f.page.local() == (action == Local) {
                    return;
                }
                std::mem::swap(&mut f.page, &mut f.other);
                f.switch_input();
                f.focus = None;
                f.read(effects);
            }
            Home => f.navigate(Location::Local(f.home.clone()), effects),
            Up => {
                if let Some(parent) = f.page.location.parent() {
                    f.navigate(parent, effects);
                }
            }
            Refresh | Retry => f.read(effects),
            More => {
                f.page.limit = f.page.limit.saturating_add(PAGE_SIZE);
                f.read(effects);
            }
            ToggleHidden => {
                f.show_hidden = !f.show_hidden;
                f.last_click = None;
                f.page.sync_filter("", f.show_hidden);
            }
            TogglePreview => {
                f.preview.enabled = !f.preview.enabled;
                f.last_click = None;
                if f.preview.enabled {
                    f.page.reveal();
                }
                self.drawer.scroll_drag = None;
            }
            ZoomIn | ZoomOut | ZoomFit | PreviousPage | NextPage | TogglePlayback => {
                f.preview.apply(action);
            }
            Clear => {
                f.page.input.select_all();
                f.page.input.backspace();
                f.page.sync_filter("", f.show_hidden);
                f.switch_input();
            }
            Select(i) | Activate(i) => {
                if let Some(index) = f.page.filtered.iter().position(|&row| row == i) {
                    f.page.selected = index;
                    if matches!(action, Activate(_)) {
                        self.files_action(Open, effects);
                    }
                }
                return;
            }
            Open => {
                if let Some(row) = f.page.current() {
                    if let Some(to) = row.destination() {
                        f.navigate(to, effects);
                    } else if let Some(path) = row.path() {
                        f.start(Work::Open(path.to_owned()), effects);
                    } else {
                        f.notice = Some(Notice::InvalidPath);
                    }
                }
            }
            CopyPath => {
                if let Some(path) = f.page.current().and_then(Row::path) {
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
                } else if let Some(path) = f.page.current().and_then(Row::path) {
                    f.start(
                        Work::Attach(
                            path.to_owned(),
                            self.ai.gen_id,
                            self.ai.active_session_id.clone(),
                        ),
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
                    && f.page
                        .current()
                        .is_some_and(|row| row.name() == f.name.text) =>
            {
                f.finish_edit();
            }
            Confirm => {
                if let (Some(directory), Some(change)) = (f.page.directory.clone(), f.change()) {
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
        let f = &mut self.files;
        if reply.serial != f.serial {
            return vec![];
        }
        let busy = f.busy.take();
        let mut effects = vec![SideEffect::Redraw];
        let drawer = &mut self.drawer;
        if busy.is_some() && drawer.active_tab == TabId::Files {
            drawer
                .hitboxes
                .retain(|h| !matches!(h.action, ClickAction::Files(_)));
            drawer.scroll_drag = None;
        }
        match reply.result {
            Ok(ResultData::Feedback(path, notice)) => {
                if drawer.active_tab != TabId::Files
                    || f.editing.is_some()
                    || f.page.current().and_then(Row::path) != Some(path.as_path())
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
                f.page.sync_filter("", f.show_hidden);
                f.page.install(dir, rows, f.focus.take().as_ref());
            }
            Ok(ResultData::Changed(path)) => {
                f.finish_edit();
                if let Some(path) = path {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    if !name
                        .to_lowercase()
                        .contains(&f.page.input.text.to_lowercase())
                    {
                        f.page.input = InputBuffer::new();
                    }
                    f.show_hidden |= name.starts_with('.');
                    f.focus = Some(Location::Local(path));
                } else {
                    f.notice = Some(Notice::Trashed);
                }
                f.read(&mut effects);
            }
            Ok(ResultData::Attachment(att, generation, session)) => {
                if drawer.surface_mode == SurfaceMode::Drawer
                    && drawer.active_tab == TabId::Files
                    && drawer.drawer_focused
                    && !drawer.compact
                    && !drawer.menu_open
                    && !drawer.info_modal_open
                    && !self.locus.is_open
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
                    f.notice = Some(error);
                }
            }
        }
        effects
    }
}

impl AppState {
    pub(crate) fn sync_file_preview(&mut self) {
        let drawer = &mut self.domain.drawer;
        let visible = drawer.surface_mode == SurfaceMode::Drawer
            && drawer.active_tab == TabId::Files
            && !drawer.compact;
        let files = &mut self.domain.files;
        if let Some(request) = files.sync_preview(visible, &self.runtime.wl.ime_preedit) {
            if !matches!(request, PreviewRequest::Playback { .. })
                && drawer
                    .scroll_drag
                    .is_some_and(|drag| drag.target == ScrollTarget::FilePreview)
            {
                drawer.scroll_drag = None;
            }
            if self.runtime.preview_tx.send(request).is_err() {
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
        if f.editing.is_none() && wl.ime_preedit.is_empty() && f.preview.key(key, ctrl, shift, alt)
        {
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
                15 if !ctrl && !alt => {
                    if f.page.local() {
                        Store
                    } else {
                        Local
                    }
                }
                103 if alt => Up,
                102 if alt => Home,
                14 if !ctrl && f.page.input.text.is_empty() && wl.ime_preedit.is_empty() => Up,
                63 => Refresh,
                19 if ctrl => Refresh,
                35 if ctrl => ToggleHidden,
                49 if ctrl && shift => NewFolder,
                49 if ctrl => NewFile,
                46 if ctrl && shift => CopyPath,
                20 if ctrl => Terminal,
                30 if ctrl && shift => Attach,
                33 if ctrl => {
                    self.domain.files.page.input.select_all();
                    self.domain.drawer.reset_cursor_blink();
                    self.domain.drawer.dirty = true;
                    return true;
                }
                60 => Rename,
                61 if !ctrl && !shift && !alt => TogglePreview,
                111 if ctrl && shift => Trash,
                111 if !ctrl && f.page.input.text.is_empty() && wl.ime_preedit.is_empty() => Trash,
                28 | 96 => Open,
                103 | 108 | 104 | 109 => {
                    if key == 109 && f.page.more && f.page.selected + 1 == f.page.filtered.len() {
                        self.dispatch(AppCommand::Click(ClickAction::Files(More)));
                        return true;
                    }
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
