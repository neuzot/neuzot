//! File browser state. Keep native paths for navigation, selection and actions.
use crate::config::UiLanguage;
use neuzot_file_system::{Directory, Entry, Error, Kind};
use rice_input::InputBuffer;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preference {
    Search,
    Hidden,
    Preview,
}

impl Preference {
    pub const ALL: [Self; 3] = [Self::Search, Self::Hidden, Self::Preview];

    pub fn label(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::Search => lang.pick("검색창 표시", "Show search"),
            Self::Hidden => lang.pick("숨김 파일 표시", "Show hidden files"),
            Self::Preview => lang.pick("미리보기", "Preview"),
        }
    }

    pub fn enabled(self, files: &FilesState) -> bool {
        match self {
            Self::Search => files.show_search,
            Self::Hidden => files.show_hidden,
            Self::Preview => files.preview.enabled,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Up,
    Home,
    Refresh,
    Retry,
    ToggleHidden,
    TogglePreview,
    ZoomIn,
    ZoomOut,
    ZoomFit,
    PreviousPage,
    NextPage,
    TogglePlayback,
    Clear,
    Select(usize),
    SelectPreview(u64, usize),
    ColumnParent(u64),
    Activate(usize),
    Open,
    CopyPath,
    Terminal,
    Attach,
    NewFile,
    NewFolder,
    Rename,
    Trash,
    Confirm,
    Cancel,
}

impl Action {
    pub fn label(self, lang: UiLanguage) -> &'static str {
        use Action::*;
        match self {
            Up => lang.pick("상위로", "Up"),
            ColumnParent(_) => lang.pick("이전 열로", "Previous column"),
            Home => lang.pick("홈", "Home"),
            Refresh => lang.pick("새로고침", "Refresh"),
            Retry => lang.pick("다시 시도", "Retry"),
            ToggleHidden => lang.pick("숨김 파일 표시", "Show hidden files"),
            TogglePreview => lang.pick("미리보기", "Preview"),
            ZoomIn => lang.pick("확대", "Zoom in"),
            ZoomOut => lang.pick("축소", "Zoom out"),
            ZoomFit => lang.pick("화면에 맞추기", "Fit"),
            PreviousPage => lang.pick("이전 페이지", "Previous page"),
            NextPage => lang.pick("다음 페이지", "Next page"),
            TogglePlayback => lang.pick("재생", "Play"),
            Clear => lang.pick("파일 검색어 지우기", "Clear file search"),
            Select(_) | SelectPreview(..) => lang.pick("선택", "Select"),
            Open | Activate(_) => lang.pick("열기", "Open"),
            CopyPath => lang.pick("경로 복사", "Copy path"),
            Terminal => lang.pick("터미널에서 열기", "Open in terminal"),
            Attach => lang.pick("AI에 첨부", "Attach to AI"),
            NewFile => lang.pick("새 파일", "New file"),
            NewFolder => lang.pick("새 폴더", "New folder"),
            Rename => lang.pick("이름 변경", "Rename"),
            Trash => lang.pick("휴지통으로 이동", "Move to trash"),
            Confirm => lang.pick("확인", "Confirm"),
            Cancel => lang.pick("취소", "Cancel"),
        }
    }

    pub fn shortcut(self) -> &'static str {
        use Action::*;
        match self {
            Up => "Alt+↑",
            ColumnParent(_) => "←",
            Home => "Alt+Home",
            Refresh | Retry => "F5",
            ToggleHidden => "Ctrl+H",
            TogglePreview => "F3",
            ZoomIn => "Ctrl++",
            ZoomOut => "Ctrl+-",
            ZoomFit => "Ctrl+0",
            PreviousPage => "Alt+←",
            NextPage => "Alt+→",
            TogglePlayback => "F4",
            Open | Activate(_) | Confirm => "Enter",
            CopyPath => "Ctrl+Shift+C",
            Terminal => "Ctrl+T",
            Attach => "Ctrl+Shift+A",
            NewFile => "Ctrl+N",
            NewFolder => "Ctrl+Shift+N",
            Rename => "F2",
            Trash => "Del",
            Cancel | Clear => "Esc",
            _ => "",
        }
    }
}

pub struct Page {
    pub location: PathBuf,
    pub directory: Option<Directory>,
    pub load_error: Option<Notice>,
    pub rows: Vec<Entry>,
    pub input: InputBuffer,
    pub filtered: Vec<usize>,
    pub selected: usize,
    pub scroll: usize,
    pub capacity: usize,
    filter: String,
    hidden: bool,
}

impl Page {
    pub fn new(location: PathBuf) -> Self {
        Self {
            location,
            directory: None,
            load_error: None,
            rows: Vec::new(),
            input: InputBuffer::new(),
            filtered: Vec::new(),
            selected: 0,
            scroll: 0,
            capacity: 1,
            filter: String::new(),
            hidden: false,
        }
    }

    pub fn selected_index(&self) -> Option<usize> {
        self.filtered.get(self.selected).copied()
    }

    pub fn current(&self) -> Option<&Entry> {
        self.rows.get(self.selected_index()?)
    }

    pub fn visible(&self, index: usize) -> bool {
        self.filtered
            .iter()
            .skip(self.scroll)
            .take(self.capacity)
            .any(|&i| i == index)
    }

    pub fn scroll_to(&mut self, offset: usize) {
        self.scroll = offset.min(self.filtered.len().saturating_sub(self.capacity));
    }

    pub fn set_capacity(&mut self, capacity: usize) {
        let visible = self.selected_index().is_some_and(|i| self.visible(i));
        self.capacity = capacity.max(1);
        if visible {
            self.reveal();
        } else {
            self.scroll_to(self.scroll);
        }
    }

    pub fn reveal(&mut self) {
        self.selected = self.selected.min(self.filtered.len().saturating_sub(1));
        self.scroll_to(
            self.scroll
                .min(self.selected)
                .max((self.selected + 1).saturating_sub(self.capacity)),
        );
    }

    pub fn move_by(&mut self, delta: isize) {
        self.selected = self.selected.saturating_add_signed(delta);
        self.reveal();
    }

    pub fn sync_filter(&mut self, preedit: &str, hidden: bool, show_search: bool) -> bool {
        let filter = if show_search {
            rice_input::format_input_text(&self.input.text, self.input.cursor, preedit)
                .0
                .to_lowercase()
        } else {
            String::new()
        };
        if self.filter != filter || self.hidden != hidden {
            self.filter = filter;
            self.hidden = hidden;
            self.selected = 0;
            self.scroll = 0;
            self.refilter();
            return true;
        }
        false
    }

    pub fn filter_current(&self, show_search: bool) -> bool {
        if show_search {
            self.filter == self.input.text.to_lowercase()
        } else {
            self.filter.is_empty()
        }
    }

    fn refilter(&mut self) {
        self.filtered.clear();
        self.filtered.extend(
            self.rows
                .iter()
                .enumerate()
                .filter(|(_, row)| row.matches(&self.filter, self.hidden))
                .map(|(i, _)| i),
        );
    }

    /// Restore by native path so a reordered listing keeps the same selection.
    pub fn install(
        &mut self,
        directory: Option<Directory>,
        rows: Vec<Entry>,
        focus: Option<&Path>,
    ) {
        let was_visible = self.selected_index().is_some_and(|i| self.visible(i));
        let previous = self.current().map(|entry| entry.path().to_owned());
        self.rows = rows;
        self.directory = directory;
        self.load_error = None;
        self.refilter();
        let selected = focus.or(previous.as_deref()).and_then(|path| {
            self.filtered
                .iter()
                .position(|&i| self.rows[i].path() == path)
        });
        self.selected = selected
            .unwrap_or(self.selected)
            .min(self.filtered.len().saturating_sub(1));
        if focus.is_some() || was_visible {
            self.reveal();
        } else {
            self.scroll_to(self.scroll);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    Local(Error),
    OpenFailed,
    CopyFailed,
    Copied,
    AttachmentFailed,
    AttachmentLimit,
    TermFailed,
    InvalidPath,
    Trashed,
}

impl Notice {
    pub fn text(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::Local(Error::InvalidName) => {
                lang.pick("올바른 이름을 입력하세요", "Enter a valid name")
            }
            Self::Local(Error::Changed) => lang.pick(
                "항목이 변경됨 · 새로고침하세요",
                "Item changed. Refresh to retry.",
            ),
            Self::Local(Error::TrashUnavailable) => {
                lang.pick("휴지통으로 옮길 수 없습니다", "Could not move to trash")
            }
            Self::Local(Error::Io(ErrorKind::AlreadyExists)) => {
                lang.pick("이미 있는 이름입니다", "Name already in use")
            }
            Self::Local(Error::Io(ErrorKind::PermissionDenied)) => {
                lang.pick("접근 권한이 없습니다", "Permission denied")
            }
            Self::Local(Error::Io(ErrorKind::NotFound)) => {
                lang.pick("항목을 찾을 수 없습니다", "Item not found")
            }
            Self::Local(Error::Io(_)) => lang.pick(
                "파일 작업 실패 · 다시 시도하세요",
                "File operation failed. Retry.",
            ),
            Self::OpenFailed => lang.pick("파일을 열 수 없습니다", "Could not open file"),
            Self::CopyFailed => lang.pick("경로를 복사할 수 없습니다", "Could not copy path"),
            Self::Copied => lang.pick("경로를 복사했습니다", "Path copied"),
            Self::AttachmentFailed => {
                lang.pick("첨부할 수 없는 항목입니다", "Could not attach item")
            }
            Self::AttachmentLimit => lang.pick("첨부는 최대 4개입니다", "Attach up to four items"),
            Self::TermFailed => {
                lang.pick("새 터미널을 열 수 없습니다", "Could not start a terminal")
            }
            Self::InvalidPath => lang.pick("사용할 수 없는 경로입니다", "Unsupported path"),
            Self::Trashed => lang.pick("휴지통으로 옮겼습니다", "Moved to trash"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
    Reading,
    Changing,
    Attaching,
}

pub struct FilesState {
    pub home: PathBuf,
    pub preview: super::file_preview::Preview,
    pub page: Page,
    pub show_hidden: bool,
    pub show_search: bool,
    pub editing: Option<Action>,
    pub(crate) edit_item: Option<(Directory, Entry)>,
    pub(crate) child_focus: Option<PathBuf>,
    pub name: InputBuffer,
    pub notice: Option<Notice>,
    pub busy: Option<Busy>,
    pub serial: u64,
    pub focus: Option<PathBuf>,
    pub input_epoch: u64,
    pub input_scroll: f32,
    pub(crate) last_click: Option<(Action, u32)>,
}

impl FilesState {
    pub fn new(home: PathBuf) -> Self {
        Self {
            page: Page::new(home.clone()),
            home,
            preview: Default::default(),
            show_hidden: false,
            show_search: true,
            editing: None,
            edit_item: None,
            child_focus: None,
            name: InputBuffer::new(),
            notice: None,
            busy: None,
            serial: 0,
            focus: None,
            input_epoch: 0,
            input_scroll: 0.,
            last_click: None,
        }
    }

    pub fn with_config(mut self, cfg: &crate::config::AppsConfig) -> Self {
        self.show_search = cfg.show_search;
        self.show_hidden = cfg.show_hidden;
        self.preview.enabled = cfg.preview;
        self
    }

    /// The toolbar, shortcuts and System settings share the same preferences.
    pub fn toggle_preference(&mut self, pref: Preference) {
        self.last_click = None;
        match pref {
            Preference::Search => {
                self.show_search = !self.show_search;
                if self.editing.is_none() {
                    self.switch_input();
                }
            }
            Preference::Hidden => self.show_hidden = !self.show_hidden,
            Preference::Preview => {
                self.preview.enabled = !self.preview.enabled;
                self.select_parent();
                if self.preview.enabled {
                    self.page.reveal();
                }
                return;
            }
        }
        if self.editing.is_none() {
            self.sync_filter("");
        }
    }

    pub fn searching(&self) -> bool {
        self.show_search && !self.page.input.text.is_empty()
    }

    pub fn sync_filter(&mut self, preedit: &str) {
        if self
            .page
            .sync_filter(preedit, self.show_hidden, self.show_search)
        {
            self.select_parent();
            self.last_click = None;
            self.notice = None;
        }
    }

    pub fn input(&self) -> Option<&InputBuffer> {
        match self.editing {
            Some(Action::Trash) => None,
            Some(_) => Some(&self.name),
            None => self.show_search.then_some(&self.page.input),
        }
    }

    pub fn input_mut(&mut self) -> Option<&mut InputBuffer> {
        if self.busy == Some(Busy::Changing) {
            return None;
        }
        match self.editing {
            Some(Action::Trash) => None,
            Some(_) => Some(&mut self.name),
            None => self.show_search.then_some(&mut self.page.input),
        }
    }

    pub fn switch_input(&mut self) {
        self.input_epoch = self.input_epoch.wrapping_add(1);
        self.last_click = None;
        self.input_scroll = 0.;
        self.notice = None;
    }

    /// A late read must never switch tabs once the user has left Files, even
    /// if they return before it completes. Confirmed disk changes still finish.
    pub fn leave(&mut self) {
        self.last_click = None;
        if self.busy == Some(Busy::Attaching) {
            self.serial = self.serial.wrapping_add(1);
            self.busy = None;
        }
    }

    pub fn click(&mut self, action: Action, time: u32) -> Action {
        if self
            .last_click
            .take()
            .is_some_and(|(previous, at)| previous == action && time.wrapping_sub(at) < 400)
        {
            match action {
                Action::Select(index) => Action::Activate(index),
                Action::SelectPreview(..) if self.preview.columns.action() == Some(action) => {
                    Action::Open
                }
                _ => action,
            }
        } else {
            self.last_click = Some((action, time));
            action
        }
    }

    pub fn select_parent(&mut self) {
        self.child_focus = None;
        self.preview.columns.parent();
    }

    pub fn child_path(&self) -> Option<PathBuf> {
        let (col, index) = self.preview.columns.active()?;
        Some(col.rows.get(index)?.path().to_owned())
    }

    pub fn target(&self) -> Option<&Entry> {
        match self.preview.columns.active() {
            Some((col, index)) => col.rows.get(index),
            None => self.page.current(),
        }
    }

    pub fn target_directory(&self) -> Option<&Directory> {
        match self.preview.columns.active() {
            Some((col, _)) => Some(&col.directory),
            None => self.page.directory.as_ref(),
        }
    }

    pub fn column_key(&mut self, key: u32) -> bool {
        if !self.preview.enabled
            || self.busy.is_some()
            || self.editing.is_some()
            || !self.page.filter_current(self.show_search)
        {
            return false;
        }
        if matches!(key, 105 | 106)
            && self.searching()
            && (self.page.input.selection_range().is_some()
                || self.page.input.cursor < self.page.input.text.len()
                || (key == 105 && self.preview.columns.active().is_none()))
        {
            return false;
        }
        if !self.preview.columns.key(key) {
            return false;
        }
        self.child_focus = None;
        if self.preview.columns.active().is_none() {
            self.page.reveal();
        }
        self.notice = None;
        self.last_click = None;
        true
    }

    pub fn edit_detail(&self, action: Action, lang: UiLanguage) -> String {
        if matches!(action, Action::Trash | Action::Rename) {
            if let Some((_, item)) = &self.edit_item {
                if let Ok(relative) = item.path().strip_prefix(&self.page.location) {
                    return relative.to_string_lossy().into_owned();
                }
                return item.name().into_owned();
            }
            self.target()
                .map(|r| r.name().into_owned())
                .unwrap_or_default()
        } else {
            self.location_name(lang)
        }
    }

    pub fn trash_question(&self, lang: UiLanguage) -> &'static str {
        match &self.edit_item {
            Some((_, e)) if e.is_link() => lang.pick(
                "링크만 휴지통으로 옮길까요?",
                "Move only this link to trash?",
            ),
            Some((_, e)) if e.kind() == Kind::Folder => {
                lang.pick("폴더와 내용을 모두 옮길까요?", "Trash folder and contents?")
            }
            _ => lang.pick("이 파일을 휴지통으로 옮길까요?", "Move this file to trash?"),
        }
    }

    pub fn input_label(&self, lang: UiLanguage) -> &'static str {
        if self.editing.is_some() {
            return lang.pick("이름", "Name");
        }
        lang.pick("파일 검색", "Search files")
    }

    pub fn location_name(&self, lang: UiLanguage) -> String {
        let path = &self.page.location;
        if *path == self.home {
            return Action::Home.label(lang).to_string();
        }
        match path.strip_prefix(&self.home) {
            Ok(relative) => format!("~/{}", relative.display()),
            Err(_) => path.display().to_string(),
        }
    }

    pub fn status(&self, lang: UiLanguage) -> Option<&'static str> {
        match self.busy {
            Some(Busy::Reading) => Some(lang.pick("불러오는 중…", "Loading…")),
            Some(Busy::Changing) => Some(lang.pick("변경 중…", "Applying changes…")),
            Some(Busy::Attaching) => Some(lang.pick("첨부 중…", "Attaching…")),
            None if self.child_focus.is_some() => Some(lang.pick("불러오는 중…", "Loading…")),
            None if self.notice.is_none() && !self.preview.columns.panes().is_empty() => {
                self.preview.message(lang)
            }
            None => self.page.load_error.or(self.notice).map(|n| n.text(lang)),
        }
    }

    pub fn empty_label(&self, lang: UiLanguage) -> &'static str {
        if self.page.load_error.is_some()
            || self.busy.is_some()
            || self
                .notice
                .is_some_and(|n| !matches!(n, Notice::Trashed | Notice::Copied))
        {
            return "";
        }
        if self.page.filter.is_empty() {
            lang.pick("빈 폴더입니다", "Empty folder")
        } else {
            lang.pick("검색 결과가 없습니다", "No matches")
        }
    }

    pub fn terminal_path(&self) -> Option<&Path> {
        match self.target() {
            Some(row) if row.kind() == Kind::Folder => Some(row.path()),
            Some(row) => row.path().parent(),
            None => self.page.directory.as_ref().map(Directory::path),
        }
    }

    pub fn allowed(&self, action: Action) -> bool {
        use Action::*;
        if self.busy == Some(Busy::Changing) {
            return false;
        }
        if self.editing.is_some() {
            return matches!(action, Cancel | Confirm);
        }
        let page = &self.page;
        let selected = self.target();
        let can_open = |entry: &Entry| entry.kind() != Kind::Other;
        match action {
            Home | ToggleHidden | TogglePreview => true,
            Up => page.location.parent().is_some(),
            Refresh => self.busy.is_none(),
            Retry => self.busy.is_none() && page.load_error.is_some(),
            Clear => self.show_search,
            _ if self.busy.is_some() => false,
            ZoomIn | ZoomOut | ZoomFit | PreviousPage | NextPage | TogglePlayback => {
                self.preview.allows(action)
            }
            NewFile | NewFolder => page.directory.is_some(),
            Select(i) => page.visible(i),
            ColumnParent(id) => self.preview.enabled && self.preview.columns.get(id).is_some(),
            SelectPreview(id, i) => {
                self.preview.enabled
                    && self.preview.columns.get(id).is_some_and(|col| col.shows(i))
                    && self.preview.columns.panes().first().is_some_and(|root| {
                        page.current().map(Entry::path) == Some(root.directory.path())
                    })
            }
            _ if self.child_focus.is_some() => false,
            Activate(i) => page.visible(i) && page.rows.get(i).is_some_and(can_open),
            Rename | Trash => selected.is_some() && self.target_directory().is_some(),
            Terminal => self.terminal_path().is_some(),
            Attach | Open => selected.is_some_and(can_open),
            CopyPath => selected.is_some(),
            Cancel | Confirm => false,
        }
    }

    pub fn escape(&self) -> Option<Action> {
        if self.editing.is_some() {
            Some(Action::Cancel)
        } else if self.preview.enabled {
            Some(Action::TogglePreview)
        } else if self.searching() {
            Some(Action::Clear)
        } else {
            None
        }
    }

    pub fn action_name(&self, action: Action, lang: UiLanguage) -> Option<String> {
        use Action::*;
        Some(match action {
            TogglePlayback if self.preview.playing => lang.pick("일시 정지", "Pause").into(),
            Select(i) => self.page.rows.get(i)?.name().into_owned(),
            SelectPreview(id, i) => self
                .preview
                .columns
                .get(id)?
                .rows
                .get(i)?
                .name()
                .into_owned(),
            Activate(i) => format!("{} · {}", Open.label(lang), self.page.rows.get(i)?.name()),
            Confirm if self.editing == Some(Trash) => {
                format!("{} · {}", Trash.label(lang), self.edit_detail(Trash, lang))
            }
            Confirm if self.editing == Some(Rename) => Rename.label(lang).into(),
            Confirm => lang.pick("만들기", "Create").into(),
            _ => action.label(lang).into(),
        })
    }

    pub fn shortcut(&self, action: Action) -> &'static str {
        if action == Action::Trash && self.searching() {
            "Ctrl+Shift+Del"
        } else {
            action.shortcut()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> FilesState {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = FilesState::new(root.to_owned());
        let (directory, rows) = Directory::read(root).unwrap();
        let rows = rows
            .into_iter()
            .filter(|e| matches!(e.name().as_ref(), "src" | "Cargo.toml"))
            .collect();
        files.page.install(Some(directory), rows, None);
        files
    }

    #[test]
    fn refresh_preserves_the_selected_path_after_a_reorder() {
        let mut page = fixture().page;
        page.move_by(1);
        assert_eq!(page.scroll, 1);
        let mut rows = page.rows.clone();
        rows.reverse();
        page.install(page.directory.clone(), rows, None);
        assert_eq!(page.current().unwrap().name(), "Cargo.toml");
        assert_eq!(page.scroll, 0);
        page.input.insert_text("S");
        page.sync_filter("rc", false, true);
        assert_eq!(page.current().unwrap().name(), "src");
        assert!(!page.filter_current(true));
    }

    #[test]
    fn hidden_search_suspends_the_filter_without_clearing_or_editing_the_query() {
        let mut f = fixture();
        f.page.input.insert_text("cargo");
        f.sync_filter("");
        assert_eq!(f.page.filtered, [1]);
        f.toggle_preference(Preference::Search);
        f.sync_filter("한");
        assert_eq!(f.page.filtered, [0, 1]);
        assert!(f.input_mut().is_none() && !f.allowed(Action::Clear));
        assert_eq!(f.escape(), None);
        f.toggle_preference(Preference::Search);
        assert_eq!(f.input().unwrap().text, "cargo");
        assert_eq!(f.page.filtered, [1]);
    }

    #[test]
    fn leaving_files_cancels_pending_attachments_but_never_a_confirmed_change() {
        let mut f = FilesState::new("/home/fixture".into());
        f.busy = Some(Busy::Attaching);
        let original = f.serial;
        f.leave();
        assert_ne!(f.serial, original);
        assert_eq!(f.busy, None);
        let current = f.serial;
        f.busy = Some(Busy::Changing);
        f.leave();
        assert_eq!(f.serial, current);
        assert_eq!(f.busy, Some(Busy::Changing));
        assert!(!f.allowed(Action::Confirm));
        assert!(!f.allowed(Action::Home));
    }

    #[test]
    fn retry_state_survives_a_search_reset_and_uses_the_current_language() {
        let mut f = FilesState::new("/home/test".into());
        f.page.load_error = Some(Notice::Local(Error::Io(ErrorKind::PermissionDenied)));
        f.switch_input();
        assert!(f.allowed(Action::Retry));
        assert_eq!(f.empty_label(UiLanguage::Ko), "");
        assert_eq!(f.status(UiLanguage::En), Some("Permission denied"));
        assert_eq!(f.status(UiLanguage::Ko), Some("접근 권한이 없습니다"));
        assert!(!f.allowed(Action::NewFile));
        f.page.install(fixture().page.directory, vec![], None);
        assert!(!f.allowed(Action::Retry));
        assert!(f.allowed(Action::NewFile));
        assert_eq!(f.empty_label(UiLanguage::En), "Empty folder");
    }

    #[test]
    fn file_click_needs_the_same_row_and_a_short_interval() {
        let mut f = FilesState::new("/home/fixture".into());
        assert_eq!(f.click(Action::Select(1), 100), Action::Select(1));
        assert_eq!(f.click(Action::Select(1), 800), Action::Select(1));
        assert_eq!(f.click(Action::Select(0), 810), Action::Select(0));
        assert_eq!(f.click(Action::Select(0), 900), Action::Activate(0));
        assert_eq!(f.click(Action::Select(0), 950), Action::Select(0));
        f.switch_input();
        assert_eq!(f.click(Action::Select(0), 980), Action::Select(0));
    }
}
