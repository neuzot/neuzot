//! The two sources keep independent locations, searches and selections.
use crate::config::UiLanguage;
use neuzot_file_system::{Directory, Entry, Error, Kind};
use rice_input::InputBuffer;
use std::borrow::Cow;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct StoreSpace {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub intent: String,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct StoreObject {
    pub id: i64,
    pub title: String,
    pub backing_path: String,
    #[serde(default)]
    pub mime_type: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub spaces: Vec<String>,
    #[serde(default)]
    pub last_used_at: i64,
}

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
    Local,
    Store,
    Up,
    Home,
    Refresh,
    Retry,
    More,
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
            Local => lang.pick("로컬", "Local"),
            Store => lang.pick("저장소", "Store"),
            Up => lang.pick("상위로", "Up"),
            ColumnParent(_) => lang.pick("이전 열로", "Previous column"),
            Home => lang.pick("홈", "Home"),
            Refresh => lang.pick("새로고침", "Refresh"),
            Retry => lang.pick("다시 시도", "Retry"),
            More => lang.pick("더 보기", "Load more"),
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
            Local => "Shift+Tab",
            Store => "Tab",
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    Local(PathBuf),
    Spaces,
    Objects(String),
}

impl Location {
    pub fn parent(&self) -> Option<Self> {
        match self {
            Self::Local(path) => path.parent().map(|p| Self::Local(p.to_owned())),
            Self::Objects(_) => Some(Self::Spaces),
            Self::Spaces => None,
        }
    }
}

#[derive(Debug)]
pub enum Row {
    Local(Entry),
    Space(StoreSpace),
    Object(StoreObject),
}

impl Row {
    pub fn name(&self) -> Cow<'_, str> {
        match self {
            Self::Local(e) => e.name(),
            Self::Space(s) => Cow::Borrowed(&s.name),
            Self::Object(o) => Cow::Borrowed(&o.title),
        }
    }

    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Local(e) => Some(e.path()),
            Self::Object(o) if Path::new(&o.backing_path).is_absolute() => {
                Some(Path::new(&o.backing_path))
            }
            _ => None,
        }
    }

    pub fn folder_path(&self) -> Option<&Path> {
        match self {
            Self::Local(e) if e.kind() == Kind::Folder => Some(e.path()),
            _ => None,
        }
    }

    pub fn destination(&self) -> Option<Location> {
        match self {
            Self::Local(_) => self
                .folder_path()
                .map(|path| Location::Local(path.to_owned())),
            Self::Space(s) => Some(Location::Objects(s.name.clone())),
            _ => None,
        }
    }

    pub fn attachment(&self) -> Option<(&Path, Kind)> {
        match self {
            Self::Local(e) if e.kind() != Kind::Other => Some((e.path(), e.kind())),
            Self::Object(_) => Some((self.path()?, Kind::File)),
            _ => None,
        }
    }

    pub fn can_open(&self) -> bool {
        match self {
            Self::Local(e) => e.kind() != Kind::Other,
            Self::Space(_) => true,
            Self::Object(_) => self.path().is_some(),
        }
    }

    fn matches(&self, query: &str, hidden: bool) -> bool {
        match self {
            Self::Local(e) => e.matches(query, hidden),
            Self::Space(s) => {
                query.is_empty()
                    || s.name.to_lowercase().contains(query)
                    || s.intent.to_lowercase().contains(query)
            }
            Self::Object(o) => {
                query.is_empty()
                    || o.title.to_lowercase().contains(query)
                    || o.tags.iter().any(|t| t.to_lowercase().contains(query))
                    || o.backing_path.to_lowercase().contains(query)
            }
        }
    }
}

pub const PAGE_SIZE: u32 = 200;

pub struct Page {
    pub location: Location,
    pub directory: Option<Directory>,
    pub load_error: Option<Notice>,
    pub rows: Vec<Row>,
    pub input: InputBuffer,
    pub filtered: Vec<usize>,
    pub selected: usize,
    pub scroll: usize,
    pub capacity: usize,
    pub more: bool,
    pub limit: u32,
    filter: String,
    hidden: bool,
}

impl Page {
    pub fn new(location: Location) -> Self {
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
            more: false,
            limit: PAGE_SIZE,
            filter: String::new(),
            hidden: false,
        }
    }

    pub fn local(&self) -> bool {
        matches!(self.location, Location::Local(_))
    }

    pub fn selected_index(&self) -> Option<usize> {
        self.filtered.get(self.selected).copied()
    }

    pub fn current(&self) -> Option<&Row> {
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
        let hidden = self.local() && hidden;
        let filter = if show_search {
            rice_input::format_input_text(&self.input.text, self.input.cursor, preedit).0.to_lowercase()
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
        if show_search { self.filter == self.input.text.to_lowercase() } else { self.filter.is_empty() }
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

    /// Restore by native path or store id. A refresh must not silently
    /// redirect an action to whatever happens to occupy the old row number.
    pub fn install(
        &mut self,
        directory: Option<Directory>,
        mut rows: Vec<Row>,
        focus: Option<&Location>,
    ) {
        let old = self.selected_index();
        let was_visible = old.is_some_and(|i| self.visible(i));
        self.more =
            matches!(self.location, Location::Objects(_)) && rows.len() > self.limit as usize;
        if self.more {
            rows.truncate(self.limit as usize);
        }
        let previous = std::mem::replace(&mut self.rows, rows);
        self.directory = directory;
        self.load_error = None;
        self.refilter();
        let previous = old.and_then(|i| previous.get(i));
        let selected = self.filtered.iter().position(|&i| {
            let row = &self.rows[i];
            match (focus, row, previous) {
                (Some(Location::Local(p)), _, _) => row.path() == Some(p),
                (Some(Location::Objects(s)), Row::Space(space), _) => space.name == *s,
                (None, Row::Local(e), Some(Row::Local(old))) => e.path() == old.path(),
                (None, Row::Space(s), Some(Row::Space(old))) => s.id == old.id,
                (None, Row::Object(o), Some(Row::Object(old))) => o.id == old.id,
                _ => false,
            }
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
    Offline,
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
            Self::Offline => lang.pick("저장소에 연결할 수 없습니다", "Cannot connect to Store"),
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
    pub other: Page,
    pub show_hidden: bool,
    pub show_search: bool,
    pub editing: Option<Action>,
    pub(crate) edit_item: Option<(Directory, Entry)>,
    pub(crate) child_focus: Option<PathBuf>,
    pub name: InputBuffer,
    pub notice: Option<Notice>,
    pub busy: Option<Busy>,
    pub serial: u64,
    pub focus: Option<Location>,
    pub input_epoch: u64,
    pub input_scroll: f32,
    pub(crate) last_click: Option<(Action, u32)>,
}

impl FilesState {
    pub fn new(home: PathBuf) -> Self {
        Self {
            page: Page::new(Location::Local(home.clone())),
            other: Page::new(Location::Spaces),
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
        col.rows.get(index)?.path().map(Path::to_owned)
    }

    pub fn target(&self) -> Option<&Row> {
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
                if let Location::Local(base) = &self.page.location
                    && let Ok(relative) = item.path().strip_prefix(base)
                {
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
        match self.page.location {
            Location::Local(_) => lang.pick("파일 검색", "Search files"),
            Location::Spaces => lang.pick("공간 검색", "Search spaces"),
            Location::Objects(_) => lang.pick("객체 검색", "Search objects"),
        }
    }

    pub fn location_name(&self, lang: UiLanguage) -> String {
        match &self.page.location {
            Location::Local(path) if *path == self.home => Action::Home.label(lang).to_string(),
            Location::Local(path) => match path.strip_prefix(&self.home) {
                Ok(relative) => format!("~/{}", relative.display()),
                Err(_) => path.display().to_string(),
            },
            Location::Spaces => lang.pick("공간", "Spaces").to_string(),
            Location::Objects(name) => format!("{} / {name}", lang.pick("공간", "Spaces")),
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
        if !self.page.filter.is_empty() {
            if self.page.more {
                return lang.pick(
                    "불러온 객체에 결과가 없습니다",
                    "No matches in loaded objects",
                );
            }
            return lang.pick("검색 결과가 없습니다", "No matches");
        }
        match self.page.location {
            Location::Local(_) => lang.pick("빈 폴더입니다", "Empty folder"),
            Location::Spaces => lang.pick("공간이 없습니다", "No spaces"),
            Location::Objects(_) => lang.pick("객체가 없습니다", "No objects"),
        }
    }

    pub fn terminal_path(&self) -> Option<&Path> {
        match self.target() {
            Some(row) => row.folder_path().or_else(|| row.path()?.parent()),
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
        let local = page.directory.is_some();
        match action {
            Local | Store | TogglePreview => true,
            Up => page.location.parent().is_some(),
            Home => page.local(),
            Refresh => self.busy.is_none(),
            Retry => self.busy.is_none() && page.load_error.is_some(),
            Clear => self.show_search,
            ToggleHidden => page.local(),
            More => page.more && self.busy.is_none(),
            _ if self.busy.is_some() => false,
            ZoomIn | ZoomOut | ZoomFit | PreviousPage | NextPage | TogglePlayback => {
                self.preview.allows(action)
            }
            NewFile | NewFolder => local,
            Select(i) => page.visible(i),
            ColumnParent(id) => self.preview.enabled && self.preview.columns.get(id).is_some(),
            SelectPreview(id, i) => {
                self.preview.enabled
                    && self.preview.columns.get(id).is_some_and(|col| col.shows(i))
                    && self.preview.columns.panes().first().is_some_and(|root| {
                        page.current().and_then(Row::path) == Some(root.directory.path())
                    })
            }
            _ if self.child_focus.is_some() => false,
            Activate(i) => page.visible(i) && page.rows.get(i).is_some_and(Row::can_open),
            Rename | Trash => local && matches!(selected, Some(Row::Local(_))),
            Terminal => self.terminal_path().is_some(),
            Attach => selected.and_then(Row::attachment).is_some(),
            Open => selected.is_some_and(Row::can_open),
            CopyPath => selected.and_then(Row::path).is_some(),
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

    fn object(id: i64, title: &str) -> Row {
        Row::Object(StoreObject {
            id,
            title: title.into(),
            backing_path: format!("/work/{id}"),
            mime_type: "text/plain".into(),
            tags: vec!["문서".into()],
            spaces: vec!["Lab".into()],
            last_used_at: 0,
        })
    }

    #[test]
    fn store_view_preserves_object_identity_and_limits_search_to_its_page() {
        let mut page = Page::new(Location::Objects("Lab".into()));
        page.limit = 2;
        page.install(
            None,
            vec![object(1, "Report"), object(2, "Photo"), object(3, "Other")],
            None,
        );
        assert!(page.more);
        assert_eq!(page.filtered.len(), 2);
        page.move_by(1);
        assert_eq!(page.scroll, 1);
        page.limit += PAGE_SIZE;
        page.install(
            None,
            vec![object(2, "Photo"), object(3, "Other"), object(1, "Report")],
            None,
        );
        assert_eq!(page.current().unwrap().name(), "Photo");
        assert!(!page.more);
        page.input.insert_text("RE");
        page.sync_filter("p", false, true);
        assert_eq!(page.current().unwrap().name(), "Report");
        assert!(!page.filter_current(true));
        page.input.select_all();
        page.input.insert_text("문서");
        page.sync_filter("", false, true);
        assert_eq!(page.filtered.len(), 3);
        assert_eq!(page.scroll, 0);
        assert_eq!(page.location.parent(), Some(Location::Spaces));
    }

    #[test]
    fn hidden_search_suspends_the_filter_without_clearing_or_editing_the_query() {
        let mut f = FilesState::new("/home/fixture".into());
        f.page = Page::new(Location::Objects("Lab".into()));
        f.page.install(None, vec![object(1, "Report"), object(2, "Photo")], None);
        f.page.input.insert_text("photo");
        f.sync_filter("");
        assert_eq!(f.page.filtered, [1]);
        f.toggle_preference(Preference::Search);
        f.sync_filter("한");
        assert_eq!(f.page.filtered, [0, 1]);
        assert!(f.input_mut().is_none() && !f.allowed(Action::Clear));
        assert_eq!(f.escape(), None);
        f.toggle_preference(Preference::Search);
        assert_eq!(f.input().unwrap().text, "photo");
        assert_eq!(f.page.filtered, [1]);
    }

    #[test]
    fn store_rows_are_read_only_and_relative_backings_are_not_launched() {
        let mut f = FilesState::new("/home/fixture".into());
        f.page = Page::new(Location::Objects("Lab".into()));
        f.page.install(None, vec![object(42, "아이디어")], None);
        assert!(!f.allowed(Action::NewFile));
        assert!(!f.allowed(Action::NewFolder));
        assert!(!f.allowed(Action::Rename));
        assert!(!f.allowed(Action::Trash));
        assert!(f.allowed(Action::Attach));
        assert!(f.allowed(Action::CopyPath));
        assert_eq!(f.terminal_path(), Some(Path::new("/work")));
        if let Row::Object(o) = &mut f.page.rows[0] {
            o.backing_path = "relative.txt".into();
        }
        assert!(!f.allowed(Action::CopyPath));
        assert!(!f.allowed(Action::Open));
        assert!(!f.allowed(Action::Attach));
        assert_eq!(f.terminal_path(), None);
        assert_eq!(f.page.current().unwrap().path(), None);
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
        assert!(!f.allowed(Action::Store));
    }

    #[test]
    fn retry_state_survives_a_search_reset_and_uses_the_current_language() {
        let mut f = FilesState::new("/home/test".into());
        f.page = Page::new(Location::Spaces);
        f.page.load_error = Some(Notice::Offline);
        f.switch_input();
        assert!(f.allowed(Action::Retry));
        assert_eq!(f.empty_label(UiLanguage::Ko), "");
        assert_eq!(f.status(UiLanguage::En), Some("Cannot connect to Store"));
        assert_eq!(
            f.status(UiLanguage::Ko),
            Some("저장소에 연결할 수 없습니다")
        );
        f.page.install(None, vec![], None);
        assert!(!f.allowed(Action::Retry));
        assert_eq!(f.empty_label(UiLanguage::En), "No spaces");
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
