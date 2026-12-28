//! The window owns one folder snapshot per view. IDs refer to native entries
//! in that snapshot, including when two filenames have the same display text.
use neuzot_explorer::files::{self, DirectoryWatch, Entry, Kind};
use neuzot_proto::view::{Action, Event, Frame, Input, MAX_QUERY, PAGE, Row};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub enum Outcome {
    Changed,
    Apps,
    Opened(bool),
}

pub struct FolderView {
    location: PathBuf,
    watch: DirectoryWatch,
    last_scan: Instant,
    generation: u64,
    entries: Vec<Entry>,
    filtered: Vec<usize>,
    query: String,
    offset: usize,
    notice: Option<&'static str>,
}

fn action(id: &str, label: &str) -> Action {
    Action { id: id.into(), label: label.into() }
}

fn display(name: &str, limit: usize) -> String {
    let mut chars = name.chars().map(|c| if c.is_control() { '�' } else { c });
    let mut label: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() { label.push('…'); }
    if label.trim().is_empty() { return "(빈 이름)".into(); }
    label
}

impl FolderView {
    pub fn home() -> Self {
        let mut folder = Self {
            location: neuzot_config::paths::home_dir(),
            generation: 0,
            watch: DirectoryWatch::default(),
            last_scan: Instant::now(),
            entries: Vec::new(),
            filtered: Vec::new(),
            query: String::new(),
            offset: 0,
            notice: None,
        };
        folder.refresh();
        folder
    }

    pub fn refresh(&mut self) -> bool {
        self.load(&self.location.clone(), None)
    }

    // View hosts poll snapshots. Do not re-enumerate an unchanged directory
    // on every poll. A periodic scan catches changes through symlink targets.
    pub fn refresh_if_changed(&mut self) -> bool {
        if self.notice.is_none() && self.watch.as_fd().is_some()
            && !self.watch.take_changed() && self.last_scan.elapsed() < Duration::from_secs(30)
        {
            return false;
        }
        self.refresh()
    }

    // Commit navigation only after a successful read. An inaccessible child
    // leaves the previous path, search, page and row identities intact.
    fn load(&mut self, target: &Path, selected: Option<&Entry>) -> bool {
        let mut watch = DirectoryWatch::default();
        watch.arm(target);
        let Ok((directory, entries)) = files::read(target) else {
            let message = "폴더를 읽을 수 없습니다. 접근 권한과 경로를 확인하세요.";
            return self.notice.replace(message) != Some(message);
        };
        if selected.is_some_and(|entry| entry.check_current().is_err()) {
            self.notice = Some("선택한 폴더가 변경되었습니다. 목록을 새로 고치세요.");
            return true;
        }
        self.watch = watch;
        self.last_scan = Instant::now();
        if directory.path() != self.location {
            self.location = directory.path().to_owned();
            self.query.clear();
            self.offset = 0;
        } else if self.generation != 0 && entries == self.entries {
            return self.notice.take().is_some();
        }
        self.notice = None;
        self.generation = self.generation.wrapping_add(1);
        self.entries = entries;
        self.filter();
        true
    }

    fn capacity(&self) -> usize {
        if self.location.parent().is_some() { PAGE - 1 } else { PAGE }
    }

    fn filter(&mut self) {
        let needle = self.query.trim().to_lowercase();
        let hidden = needle.starts_with('.');
        self.filtered = files::matching(&self.entries, &needle, hidden).collect();
        let capacity = self.capacity();
        self.offset = self.offset.min(self.filtered.len().saturating_sub(1) / capacity * capacity);
    }

    fn visible(&self) -> &[usize] {
        let end = (self.offset + self.capacity()).min(self.filtered.len());
        &self.filtered[self.offset..end]
    }

    fn row_id(&self, index: usize) -> String {
        format!("entry-{}-{index}", self.generation)
    }

    pub fn screen(&self, view: u64, rev: u64) -> Frame {
        let total = self.filtered.len();
        let visible = self.visible();
        let end = self.offset + visible.len();
        let mut buttons = vec![action("apps", "앱")];
        if self.offset > 0 { buttons.push(action("prev", "이전")); }
        if end < total { buttons.push(action("next", "다음")); }

        let mut rows: Vec<Row> = visible.iter().map(|&index| {
            let entry = &self.entries[index];
            let (icon, detail) = match entry.kind() {
                Kind::Folder => ("folder", "폴더"),
                Kind::File => ("text-x-generic", "파일"),
                Kind::Other => ("unknown", "열 수 없는 항목"),
            };
            Row {
                id: self.row_id(index),
                label: display(&entry.name(), 120),
                detail: detail.into(),
                icon: icon.into(),
            }
        }).collect();
        if self.location.parent().is_some() && (self.query.is_empty() || !rows.is_empty()) {
            let parent = Row {
                id: format!("up-{}", self.generation),
                label: "상위 폴더".into(),
                detail: String::new(),
                icon: "go-up".into(),
            };
            // Enter after typing should open the first match.
            if self.query.is_empty() { rows.insert(0, parent); } else { rows.push(parent); }
        }

        let folder = self.location.file_name()
            .map(|name| display(&name.to_string_lossy(), 36))
            .unwrap_or_else(|| "/".into());
        let summary = match self.notice {
            Some(message) => message.to_owned(),
            None if total == 0 => format!("{folder} · 표시할 항목 없음"),
            None => format!("{folder} · {}–{end} / {total}", self.offset + 1),
        };
        Frame {
            view, rev, layout: Default::default(), summary, buttons, rows,
            query: self.query.clone(),
            field: action("folderFilter", "폴더 안에서 검색"),
            list: action("browse", "파일과 폴더"),
        }
    }

    pub fn event(&mut self, event: &Event) -> Outcome {
        match (&event.input, event.action.as_str()) {
            (Input::Press, "apps") => return Outcome::Apps,
            (Input::Press, "next") if self.offset + self.capacity() < self.filtered.len() => {
                self.offset += self.capacity();
            }
            (Input::Press, "prev") if self.offset > 0 => {
                self.offset = self.offset.saturating_sub(self.capacity());
            }
            (Input::Text(query), "folderFilter") if query.len() <= MAX_QUERY => {
                self.query.clone_from(query);
                self.offset = 0;
                self.filter();
            }
            (Input::Item(id), "browse") if *id == format!("up-{}", self.generation) => {
                if let Some(parent) = self.location.parent().map(Path::to_owned) {
                    self.load(&parent, None);
                }
            }
            (Input::Item(id), "browse") => {
                let Some(&index) = self.visible().iter().find(|&&i| self.row_id(i) == *id) else {
                    self.notice = Some("목록이 변경되었습니다. 다시 선택하세요.");
                    return Outcome::Changed;
                };
                let entry = &self.entries[index];
                if entry.check_current().is_err() {
                    self.notice = Some("선택한 항목이 변경되었습니다. 목록을 새로 고치세요.");
                } else {
                    match entry.kind() {
                        Kind::File => return Outcome::Opened(files::open(entry).is_ok()),
                        Kind::Folder => {
                            let child = entry.clone();
                            self.load(child.path(), Some(&child));
                        }
                        Kind::Other => self.notice = Some("일반 파일과 폴더만 열 수 있습니다."),
                    }
                }
            }
            _ => self.notice = Some("현재 화면에서 사용할 수 없는 동작입니다."),
        }
        Outcome::Changed
    }
}
