pub(crate) mod analysis;
pub(crate) mod assets;
mod formats;
pub(crate) use formats::{Menu, Picker};
use neuzot_formats::Format;
pub(crate) mod edit;
mod images;
pub(crate) mod markdown;

use rice_input::InputBuffer;
use serde::{Deserialize, Serialize};
use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MemoView {
    #[default]
    List,
    Editor,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MemoStatus {
    #[default]
    Ready,
    Saved,
    RecoveredCopy,
    Error,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Edit,
    Preview,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Preferences {
    pub mode: Mode,
    pub always_show_markers: bool,
    pub toolbar: bool,
}

const PREFS_FILE: &str = "Application/Memo/memo.json";

fn save_preferences(before: Preferences, next: Preferences) -> io::Result<()> {
    let target = crate::paths::user_file(PREFS_FILE);
    crate::config::update_json(target.clone(), |raw| {
        if !target.try_exists()? {
            match fs::read(crate::paths::config_path("memo.json")) {
                Ok(bytes) => *raw = serde_json::from_slice(&bytes)?,
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        if !raw.is_object() {
            return Err(ErrorKind::InvalidData.into());
        }
        // Do not replace unreadable settings, extensions or unrelated edits.
        let _: Preferences = serde_json::from_value(raw.clone())?;
        let previous = serde_json::to_value(before)?;
        let updated = serde_json::to_value(next)?;
        for (key, value) in updated.as_object().ok_or(ErrorKind::InvalidData)? {
            if previous[key] != *value {
                raw[key] = value.clone();
            }
        }
        Ok(())
    })
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            mode: Mode::Edit,
            always_show_markers: false,
            toolbar: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    SwitchMode,
    SetMode(Mode),
    Menu,
    Pick(Picker),
    Choose(Format),
    Reformat,
    Fold(analysis::Fold),
    Diagnostic,
    Markers,
    Toolbar,
    Format(edit::Format),
    Task(usize),
    Link(usize),
}

pub struct MemoNote {
    pub format: Format,
    name: OsString,
    title: String,
    pub summary: String,
    searchable: String,
    modified: SystemTime,
}

impl MemoNote {
    pub fn id(&self) -> &OsStr {
        &self.name
    }

    pub fn title(&self) -> &str {
        &self.title
    }
}

struct Document {
    name: OsString,
    // None means this draft has never been written. An empty saved file is Some("").
    original: Option<String>,
    // An override on a saved file affects only this editing session.
    choice: Option<Format>,
}

pub struct MemoState {
    directory: PathBuf,
    document: Option<Document>,
    next_check: Instant,
    previous_search: String,
    pub notes: Vec<MemoNote>,
    pub view: MemoView,
    pub status: MemoStatus,
    pub search: InputBuffer,
    pub editor: InputBuffer,
    pub highlight: usize,
    pub list_offset: usize,
    pub list_capacity: usize,
    pub prefs: Preferences,
    pub images: images::Images,
    pub menu: Option<Menu>,
    pub analysis: analysis::Workspace,
    pub session: u64,
    pub layout: crate::ui::memo_tab::Layout,
    pub input_scroll: f32,
    pub input_scroll_max: f32,
    pub manual_scroll_at: Option<(usize, usize, usize)>,
}

impl Default for MemoState {
    fn default() -> Self {
        let directory = std::env::var_os("NEUZOT_MEMO_DIR")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| crate::paths::data_home().join("neuzot-memo"));
        let mut state = Self::at(directory);
        state.prefs = fs::read(crate::paths::personal_source(PREFS_FILE, "memo.json"))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        state
    }
}

impl MemoState {
    fn at(directory: PathBuf) -> Self {
        Self {
            directory,
            document: None,
            next_check: Instant::now(),
            previous_search: String::new(),
            notes: Vec::new(),
            view: MemoView::List,
            status: MemoStatus::Ready,
            search: InputBuffer::new(),
            editor: InputBuffer::new(),
            highlight: 0,
            list_offset: 0,
            list_capacity: 1,
            prefs: Preferences::default(),
            images: Default::default(),
            menu: None,
            analysis: Default::default(),
            session: 0,
            layout: Default::default(),
            input_scroll: 0.0,
            input_scroll_max: 0.0,
            manual_scroll_at: None,
        }
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn editing(&self) -> bool {
        self.view == MemoView::Editor && self.prefs.mode == Mode::Edit && self.menu.is_none()
    }

    pub fn shortcut(&self, key: u32, shift: bool) -> Option<Action> {
        use edit::Format;
        if self.view != MemoView::Editor {
            return None;
        }
        match (key, shift) {
            (18, false) => Some(Action::SwitchMode),
            (38, true) => Some(Action::Pick(Picker::Document)), // Ctrl+Shift+L
            _ if !self.editing() => None,
            (33, true) => Some(Action::Reformat), // Ctrl+Shift+F
            (26 | 27, true) => self.fold_at_cursor(key == 27).map(Action::Fold),
            _ if !self.is_markdown() => None,
            (37, true) => Some(Action::Pick(Picker::Fence)),
            (18, true) => Some(Action::Markers),
            _ if self.in_code() => None,
            (48, false) => Some(Action::Format(Format::Bold)),
            (23, false) => Some(Action::Format(Format::Italic)),
            (37, false) => Some(Action::Format(Format::Link)),
            (45, true) => Some(Action::Format(Format::Task)),
            _ => None,
        }
    }

    pub fn act(&mut self, action: Action) {
        if self.view != MemoView::Editor {
            return;
        }
        let prefs = self.prefs;
        match action {
            Action::SetMode(mode) if mode == prefs.mode => return,
            Action::SwitchMode | Action::SetMode(_) => {
                self.session = self.session.wrapping_add(1);
                self.prefs.mode = match prefs.mode {
                    Mode::Edit => Mode::Preview,
                    Mode::Preview => Mode::Edit,
                };
            }
            Action::Menu => {
                self.menu = self.menu.is_none().then_some(Menu::Settings);
                return;
            }
            Action::Pick(picker) => {
                self.open_picker(picker);
                return;
            }
            Action::Choose(format) => self.choose_format(format),
            Action::Reformat if prefs.mode == Mode::Edit => self.request_format(),
            Action::Fold(id) => self.toggle_fold(id),
            Action::Diagnostic => self.go_to_problem(),
            Action::Markers => self.prefs.always_show_markers = !prefs.always_show_markers,
            Action::Toolbar => self.prefs.toolbar = !prefs.toolbar,
            Action::Format(kind) if self.editing() && self.is_markdown() && !self.in_code() => {
                edit::format(&mut self.editor, kind)
            }
            Action::Task(start) if self.menu.is_none() && self.is_markdown() => {
                markdown::toggle_task(&mut self.editor, start)
            }
            _ => return,
        }
        self.menu = None;
        if prefs != self.prefs && let Err(e) = save_preferences(prefs, self.prefs) {
            eprintln!("[memo] could not save view preferences: {e}");
            self.status = MemoStatus::Error;
        }
    }

    pub fn matches(&self) -> Vec<usize> {
        let query = self.search.text.trim().to_lowercase();
        self.notes
            .iter()
            .enumerate()
            .filter(|(_, note)| note.searchable.contains(&query))
            .map(|(index, _)| index)
            .collect()
    }

    pub fn scroll_list_to(&mut self, offset: usize) {
        self.list_offset = offset;
        let last = offset.saturating_add(self.list_capacity.saturating_sub(1));
        self.highlight = self.highlight.clamp(offset, last);
    }

    pub fn sync_search(&mut self) {
        if self.previous_search != self.search.text {
            self.previous_search.clone_from(&self.search.text);
            self.highlight = 0;
            self.list_offset = 0;
        }
    }

    pub fn active_id(&self) -> Option<&OsStr> {
        self.document.as_ref().map(|doc| doc.name.as_os_str())
    }

    pub fn is_dirty(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(|doc| self.editor.text != doc.original.as_deref().unwrap_or_default())
    }

    fn enter_editor(&mut self, name: OsString, original: Option<String>) {
        self.editor = InputBuffer::new();
        self.editor.text = original.clone().unwrap_or_default();
        self.editor.cursor = self.editor.text.len();
        self.document = Some(Document {
            name,
            original,
            choice: None,
        });
        self.view = MemoView::Editor;
        self.session = self.session.wrapping_add(1);
        self.images.clear();
        self.menu = None;
        self.layout = Default::default();
        self.analysis.reset();
        self.status = MemoStatus::Ready;
        self.input_scroll = 0.0;
        self.input_scroll_max = 0.0;
        self.manual_scroll_at = None;
    }

    pub fn new_note(&mut self) -> bool {
        if !self.flush() {
            return false;
        }
        match unique_id() {
            Ok(id) => {
                self.enter_editor(format!("{id:032x}.md").into(), None);
                true
            }
            Err(error) => self.fail(error),
        }
    }

    pub fn open(&mut self, index: usize) -> bool {
        let Some(note) = self.notes.get(index) else {
            return false;
        };
        let name = note.name.clone();
        if !self.flush() {
            return false;
        }
        match read_text(&self.directory.join(&name)) {
            Ok(text) => {
                self.enter_editor(name, Some(text));
                true
            }
            Err(error) => self.fail(error),
        }
    }

    pub fn show_list(&mut self) -> bool {
        if !self.flush() {
            return false;
        }
        let recovered = self.status == MemoStatus::RecoveredCopy;
        let previous = self.document.take();
        self.editor = InputBuffer::new();
        self.view = MemoView::List;
        self.images.clear();
        self.menu = None;
        self.layout = Default::default();
        self.analysis.reset();
        self.refresh();
        if recovered && self.status == MemoStatus::Ready {
            self.status = MemoStatus::RecoveredCopy;
        }
        if let Some(doc) = previous
            && let Some(row) = self
                .matches()
                .iter()
                .position(|&i| self.notes[i].name == doc.name)
        {
            self.highlight = row;
            let first = (row + 1).saturating_sub(self.list_capacity.max(1));
            self.list_offset = self.list_offset.clamp(first, row);
        }
        true
    }

    pub fn refresh(&mut self) {
        // A failed save leaves the editor, its undo history, and the draft intact.
        if !self.flush() {
            return;
        }
        if let Some(doc) = &self.document {
            if doc.original.is_none() {
                return;
            }
            match read_text(&self.directory.join(&doc.name)) {
                Ok(text) if Some(&text) == doc.original.as_ref() => {
                    if self.status == MemoStatus::Error {
                        self.status = MemoStatus::Ready;
                    }
                    return;
                }
                Ok(text) => {
                    self.enter_editor(doc.name.clone(), Some(text));
                    return;
                }
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    self.document = None;
                    self.editor = InputBuffer::new();
                    self.view = MemoView::List;
                    self.images.clear();
                    self.menu = None;
                    self.layout = Default::default();
                    self.analysis.reset();
                }
                Err(error) => {
                    self.fail(error);
                    return;
                }
            }
        }
        match read_notes(&self.directory) {
            Ok((notes, skipped)) => {
                self.notes = notes;
                self.highlight = self.highlight.min(self.matches().len().saturating_sub(1));
                self.list_offset = self.list_offset.min(self.highlight);
                self.status = if skipped {
                    MemoStatus::Error
                } else {
                    MemoStatus::Ready
                };
            }
            Err(error) => {
                self.fail(error);
            }
        }
    }

    // Bound write frequency during continuous typing and retry transient I/O failures.
    pub fn autosave(&mut self) -> bool {
        let now = Instant::now();
        if self.document.is_none() || now < self.next_check {
            return false;
        }
        self.next_check = now + Duration::from_millis(450);
        if !self.is_dirty() {
            return false;
        }
        if !self.flush() {
            self.next_check = now + Duration::from_secs(5);
        }
        true
    }

    pub fn flush(&mut self) -> bool {
        if !self.is_dirty() {
            return true;
        }
        let doc = self.document.as_mut().expect("dirty memo has a document");
        match save(&self.directory, doc, &self.editor.text) {
            Ok((name, recovered)) => {
                doc.name = name;
                doc.original = Some(self.editor.text.clone());
                self.status = if recovered || self.status == MemoStatus::RecoveredCopy {
                    MemoStatus::RecoveredCopy
                } else {
                    MemoStatus::Saved
                };
                true
            }
            Err(error) => self.fail(error),
        }
    }

    fn fail(&mut self, error: io::Error) -> bool {
        if self.status != MemoStatus::Error {
            eprintln!("Memo storage: {error}");
        }
        self.status = MemoStatus::Error;
        false
    }
}

fn open_regular(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "not a regular note file",
        ));
    }
    Ok(file)
}

fn read_text(path: &Path) -> io::Result<String> {
    let mut text = String::new();
    open_regular(path)?.read_to_string(&mut text)?;
    if text.contains('\0') {
        return Err(io::Error::new(ErrorKind::InvalidData, "binary memo"));
    }
    Ok(text)
}

fn read_notes(directory: &Path) -> io::Result<(Vec<MemoNote>, bool)> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok((Vec::new(), false)),
        Err(error) => return Err(error),
    };
    let mut notes = Vec::new();
    let mut skipped = false;
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(format) = Format::from_path(Path::new(&name)) else {
            continue;
        };
        if name.as_bytes().starts_with(b".") || !entry.file_type()?.is_file() {
            continue;
        }
        let text = match read_text(&entry.path()) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(_) => {
                skipped = true;
                continue;
            }
        };
        let (title, summary) = formats::summary(&name, format, &text);
        let searchable = format!("{}\n{}", name.to_string_lossy(), text).to_lowercase();
        notes.push(MemoNote {
            format,
            name,
            title,
            summary,
            searchable,
            modified: entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH),
        });
    }
    notes.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok((notes, skipped))
}

fn unique_id() -> io::Result<u128> {
    let mut bytes = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(u128::from_be_bytes(bytes))
}

// The drawer can start a child process on another thread during autosave.
// A duplicate descriptor (including one inherited between fork and exec) keeps
// a flock alive after close. Explicitly unlock at the end of the write.
struct SaveLock(File);

impl SaveLock {
    fn acquire(directory: &Path) -> io::Result<Self> {
        let dir = File::open(directory)?;
        dir.try_lock()?;
        Ok(Self(dir))
    }
}

impl Drop for SaveLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn save(directory: &Path, doc: &Document, text: &str) -> io::Result<(OsString, bool)> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)?;
    // Serialize drawer processes even across atomic file replacement. The directory
    // itself is the lock, so a sync tool need only carry the Markdown files.
    let lock = SaveLock::acquire(directory)?;
    let temporary = format!(".{:032x}.tmp", unique_id()?);
    let tmp_path = directory.join(&temporary);
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp_path)?;
    let result = (|| {
        file.write_all(text.as_bytes())?;
        file.sync_all()?;

        let mut disk = Vec::new();
        let exists = match open_regular(&directory.join(&doc.name)) {
            Ok(mut current) => {
                current.read_to_end(&mut disk)?;
                true
            }
            Err(error) if error.kind() == ErrorKind::NotFound => false,
            Err(error) => return Err(error),
        };
        let matches_original = match &doc.original {
            Some(original) => exists && disk == original.as_bytes(),
            None => !exists,
        };
        let recovered = !matches_original;
        let name = if recovered {
            let ext = Path::new(&doc.name).extension().unwrap_or(OsStr::new("md"));
            PathBuf::from(format!("{:032x}", unique_id()?))
                .with_extension(ext)
                .into_os_string()
        } else {
            doc.name.clone()
        };
        if recovered || !exists {
            // Linux renameat2 publishes the whole note at once, including on FAT
            // volumes that cannot hard-link a temporary file. Never replace a new ID.
            let from = CString::new(temporary.as_bytes())?;
            let to = CString::new(name.as_bytes())?;
            let fd = lock.0.as_raw_fd();
            if unsafe {
                libc::renameat2(fd, from.as_ptr(), fd, to.as_ptr(), libc::RENAME_NOREPLACE)
            } < 0
            {
                return Err(io::Error::last_os_error());
            }
        } else {
            fs::rename(&tmp_path, directory.join(&name))?;
        }
        Ok((name, recovered))
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp_path);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Library(PathBuf);

    impl Library {
        fn new() -> Self {
            Self(
                std::env::temp_dir()
                    .join(format!("neuzot-memo-test-{:032x}", unique_id().unwrap())),
            )
        }
        fn state(&self) -> MemoState {
            MemoState::at(self.0.clone())
        }
    }

    impl Drop for Library {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn library_round_trips_markdown_and_searches_full_text() {
        let library = Library::new();
        let mut memo = library.state();
        memo.refresh();
        assert!(!library.0.exists());
        assert!(memo.new_note());
        let first = memo.active_id().unwrap().to_owned();
        memo.editor.insert_text("# 한글 제목\nMiXeD 한글 본문\n");
        assert!(memo.show_list());
        assert_eq!(
            fs::read_to_string(library.0.join(&first)).unwrap(),
            "# 한글 제목\nMiXeD 한글 본문\n"
        );
        fs::write(library.0.join("another.md"), "Imported\nfrom a phone").unwrap();
        let mut reopened = library.state();
        reopened.refresh();
        assert_eq!(reopened.notes.len(), 2);
        reopened.search.insert_text("mixed 한글");
        let matching = reopened.matches();
        assert_eq!(matching.len(), 1);
        assert_eq!(reopened.notes[matching[0]].title(), "한글 제목");
        assert!(reopened.open(matching[0]));
        assert_eq!(reopened.active_id(), Some(first.as_os_str()));
        reopened.editor.select_all();
        reopened.editor.insert_text("New title, same ID");
        assert!(reopened.flush());
        assert_eq!(
            fs::read_to_string(library.0.join(first)).unwrap(),
            "New title, same ID"
        );
    }

    #[test]
    fn preview_tasks_recover_to_a_copy_and_keep_original_line_endings() {
        let library = Library::new();
        fs::create_dir(&library.0).unwrap();
        let path = library.0.join("example.md");
        let raw = "# **원문**\r\n- [X] [한글](https://example.org)\r\n";
        fs::write(&path, raw).unwrap();
        let mut memo = library.state();
        memo.refresh();
        assert_eq!(memo.notes[0].title, "원문");
        assert_eq!(memo.notes[0].summary, "한글");
        for q in ["**원문**", "[X]", "https://example.org"] {
            memo.search.text = q.to_owned();
            assert_eq!(memo.matches(), vec![0]);
        }
        memo.prefs.mode = Mode::Preview;
        assert!(memo.open(0));
        memo.act(Action::Task(raw.find('[').unwrap()));
        fs::write(&path, "다른 기기에서 쓴 내용").unwrap();
        assert!(memo.flush());
        assert_eq!(memo.status, MemoStatus::RecoveredCopy);
        assert_eq!(fs::read_to_string(&path).unwrap(), "다른 기기에서 쓴 내용");
        let saved = library.0.join(memo.active_id().unwrap());
        assert_eq!(
            fs::read_to_string(saved).unwrap(),
            raw.replace("[X]", "[ ]")
        );
    }

    #[test]
    fn a_child_descriptor_cannot_extend_the_previous_save_lock() {
        let library = Library::new();
        fs::create_dir(&library.0).unwrap();
        let mut memo = library.state();
        assert!(memo.new_note());
        memo.editor.insert_text("pending");
        let lock = SaveLock::acquire(&library.0).unwrap();
        let child_copy = lock.0.try_clone().unwrap();
        assert!(!memo.flush());
        assert!(memo.is_dirty());
        drop(lock);
        assert!(memo.flush());
        assert!(!memo.is_dirty());
        drop(child_copy);
    }

    #[test]
    fn stale_edits_become_new_notes_after_external_change_or_deletion() {
        for deleted in [false, true] {
            let library = Library::new();
            let mut memo = library.state();
            assert!(memo.new_note());
            memo.editor.insert_text("original");
            assert!(memo.flush());
            let first = memo.active_id().unwrap().to_owned();
            let path = library.0.join(&first);
            if deleted {
                fs::remove_file(&path).unwrap();
            } else {
                fs::write(&path, "changed elsewhere").unwrap();
            }
            memo.editor.insert_text(" with another edit");
            assert!(memo.flush());
            assert_eq!(memo.status, MemoStatus::RecoveredCopy);
            let recovered = memo.active_id().unwrap();
            assert_ne!(recovered, first);
            assert_eq!(
                fs::read_to_string(library.0.join(recovered)).unwrap(),
                "original with another edit"
            );
            if deleted {
                assert!(!path.exists());
            } else {
                assert_eq!(fs::read_to_string(path).unwrap(), "changed elsewhere");
            }
        }
    }

    #[test]
    fn failed_save_keeps_the_editor_for_a_retry() {
        let library = Library::new();
        let mut memo = library.state();
        fs::write(&library.0, "unavailable directory").unwrap();
        assert!(memo.new_note());
        memo.editor.insert_text("unsaved");
        assert!(!memo.show_list());
        assert_eq!(memo.view, MemoView::Editor);
        assert_eq!(memo.status, MemoStatus::Error);
        assert!(memo.is_dirty());
        assert_eq!(memo.editor.text, "unsaved");
        fs::remove_file(&library.0).unwrap();
        assert!(memo.show_list());
        assert_eq!(memo.notes[0].title(), "unsaved");
    }

    #[test]
    fn returning_to_editor_keeps_selection_and_observes_external_edits() {
        let library = Library::new();
        let mut memo = library.state();
        assert!(memo.new_note());
        memo.editor.insert_text("hello");
        assert!(memo.flush());
        memo.editor.select_all();
        memo.refresh();
        assert_eq!(memo.editor.selected_text(), Some("hello"));
        let path = library.0.join(memo.active_id().unwrap());
        fs::write(path, "updated from phone").unwrap();
        memo.refresh();
        assert_eq!(memo.editor.text, "updated from phone");
        assert!(!memo.is_dirty());
    }

    #[test]
    fn registered_extensions_are_searchable_and_keep_identity_on_sync_conflict() {
        let library = Library::new();
        fs::create_dir(&library.0).unwrap();
        for &format in Format::ALL {
            let path = library.0.join(format!("test.{}", format.extension()));
            fs::write(path, "한글 원문\n**raw**\n").unwrap();
        }
        fs::write(library.0.join("ignored.png"), "binary").unwrap();
        fs::write(library.0.join(".hidden.py"), "hidden").unwrap();
        fs::write(library.0.join("sample.ts"), b"\0bad").unwrap();
        std::os::unix::fs::symlink(library.0.join("test.json"), library.0.join("skip.json"))
            .unwrap();
        let mut memo = library.state();
        memo.refresh();
        assert_eq!(memo.notes.len(), Format::ALL.len());
        memo.search.insert_text("**raw**");
        assert_eq!(memo.matches().len(), Format::ALL.len());
        memo.search.text = "test.jsonl".into();
        assert_eq!(memo.matches().len(), 1);
        let index = memo.matches()[0];
        assert_eq!(memo.notes[index].format, Format::JsonLines);
        assert!(memo.open(index));
        let original = library.0.join(memo.active_id().unwrap());
        memo.act(Action::Pick(Picker::Document));
        memo.act(Action::Choose(Format::Plain));
        assert_eq!(memo.format(), Format::Plain);
        assert_eq!(memo.file_format(), Format::JsonLines);
        memo.editor.insert_text("변경");
        fs::write(&original, "다른 메모").unwrap();
        assert!(memo.flush());
        let copy = library.0.join(memo.active_id().unwrap());
        assert_ne!(copy, original);
        assert_eq!(copy.extension().unwrap(), "jsonl");
        assert_eq!(fs::read_to_string(original).unwrap(), "다른 메모");
        assert_eq!(
            fs::read_to_string(copy).unwrap(),
            "한글 원문\n**raw**\n변경"
        );
    }

    #[test]
    fn automatic_paste_only_changes_the_extension_of_uncommitted_drafts() {
        let library = Library::new();
        let mut memo = library.state();
        assert!(memo.new_note());
        memo.detect_paste(r#"{"draft":1}"#);
        assert_eq!(memo.format(), Format::Json);
        memo.editor.insert_text(r#"{"draft":1}"#);
        assert!(memo.flush());
        let path = memo.active_id().unwrap().to_owned();
        memo.editor.select_all();
        assert!(memo.editor.backspace());
        memo.detect_paste("<doc/>");
        assert_eq!(memo.active_id(), Some(&*path));
        assert!(memo.new_note());
        memo.act(Action::Pick(Picker::Document));
        memo.act(Action::Choose(Format::Plain));
        memo.detect_paste(r#"{"draft":1}"#);
        assert_eq!(memo.file_format(), Format::Plain);
    }
}
