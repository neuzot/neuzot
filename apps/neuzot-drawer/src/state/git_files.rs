mod selection;

use crate::{
    config::UiLanguage,
    services::sidebar_status::{
        Repository, Tracking,
        git::{Change, Diff, LocalFile, Scope},
    },
};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    All,
    Local,
    Outgoing,
    Both,
    Incoming,
}

impl Filter {
    pub const ALL: [Self; 4] = [Self::All, Self::Local, Self::Outgoing, Self::Both];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn label(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::All => lang.pick("전체 경로", "All paths"),
            Self::Local => lang.pick("미커밋", "Uncommitted"),
            Self::Outgoing => lang.pick("푸시 대기", "Unpushed"),
            Self::Both => lang.pick("둘 다", "Both"),
            Self::Incoming => lang.pick("미수신", "Incoming"),
        }
    }
}

pub fn scope_label(scope: Scope, lang: UiLanguage) -> &'static str {
    match scope {
        Scope::Worktree => lang.pick("작업 트리", "Worktree"),
        Scope::Staged => lang.pick("스테이징", "Staged"),
        Scope::Outgoing => Filter::Outgoing.label(lang),
        Scope::Incoming => Filter::Incoming.label(lang),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Open(Option<usize>, bool),
    Back,
    Filter(Filter),
    Repositories,
    Repository(Option<usize>),
    Search,
    Reset,
    Untracked,
    CopyAll,
    File(u64, usize),
    Copy(u64, usize),
    Scope(Scope),
    CopyPreview,
    CopySelection,
    Jump(usize),
}

impl Action {
    pub fn name(self, lang: UiLanguage) -> (&'static str, &'static str) {
        match self {
            Self::Open(_, true) => (
                lang.pick("미수신 파일 보기", "View incoming files"),
                "GitOpenIncoming",
            ),
            Self::Open(None, false) => (lang.pick("Git 요약", "Git summary"), "GitSummary"),
            Self::Open(Some(_), false) => (
                lang.pick("Git 저장소 상태", "Git repository status"),
                "GitStatusRow",
            ),
            Self::Filter(filter) => (filter.label(lang), "GitFilter"),
            Self::Search => (
                lang.pick("경로·커밋 검색", "Search paths and commits"),
                "GitSearch",
            ),
            Self::Scope(scope) => (scope_label(scope, lang), "GitDiffScope"),
            Self::Back => (lang.pick("뒤로", "Back"), "GitBack"),
            Self::Repositories => (lang.pick("저장소 목록", "Repositories"), "GitRepositories"),
            Self::Repository(_) => (
                lang.pick("저장소 선택", "Select repository"),
                "GitRepository",
            ),
            Self::Reset => (lang.pick("초기화", "Reset"), "GitReset"),
            Self::Untracked => (
                lang.pick("미추적 포함", "Include untracked"),
                "GitUntracked",
            ),
            Self::CopyAll => (
                lang.pick("목록 경로 복사", "Copy listed paths"),
                "GitCopyPaths",
            ),
            Self::File(..) => (lang.pick("파일 변경 보기", "View file diff"), "GitFile"),
            Self::CopySelection => (
                lang.pick("선택한 텍스트 복사", "Copy selected text"),
                "GitCopySelection",
            ),
            Self::Copy(..) | Self::CopyPreview => (
                lang.pick("절대경로 복사", "Copy absolute path"),
                "GitCopyPath",
            ),
            Self::Jump(_) => (
                lang.pick("목록·변경 내용 이동", "Navigate files or diff"),
                "GitNavigate",
            ),
        }
    }
}

#[derive(Clone)]
pub struct FileRow {
    pub repo: usize,
    pub path: PathBuf,
    pub local: Option<LocalFile>,
    pub remote: Option<Change>,
}

fn kind(code: u8, lang: UiLanguage) -> &'static str {
    match code {
        b'A' => lang.pick("추가", "Added"),
        b'D' => lang.pick("삭제", "Deleted"),
        b'R' => lang.pick("이름 변경", "Renamed"),
        b'C' => lang.pick("복사", "Copied"),
        b'T' => lang.pick("유형 변경", "Type change"),
        _ => lang.pick("수정", "Modified"),
    }
}

impl FileRow {
    pub fn local_label(&self, lang: UiLanguage) -> Option<&'static str> {
        let local = self.local.as_ref()?;
        Some(match local.xy {
            _ if local.conflict => lang.pick("충돌", "Conflict"),
            [b'?', b'?'] => lang.pick("미추적", "Untracked"),
            [b'.', y] => kind(y, lang),
            [x, b'.'] => kind(x, lang),
            [b'R', _] => lang.pick("이름 변경·부분 스테이징", "Renamed · partially staged"),
            [_, b'D'] => lang.pick("삭제·부분 스테이징", "Deleted · partially staged"),
            _ => lang.pick("부분 스테이징", "Partially staged"),
        })
    }

    pub fn remote_label(&self, incoming: bool, lang: UiLanguage) -> Option<String> {
        let change = self.remote.as_ref()?;
        let direction = if incoming {
            Filter::Incoming
        } else {
            Filter::Outgoing
        };
        Some(format!(
            "{} · {}",
            direction.label(lang),
            kind(change.kind, lang)
        ))
    }

    fn matches(&self, repo: &Repository, query: &str) -> bool {
        if query.is_empty() {
            return true;
        }
        let mut search = format!(
            "{} {}",
            self.path.display(),
            repo.name.as_deref().unwrap_or("홈 Home")
        );
        for path in [
            self.local.as_ref().and_then(|file| file.old_path.as_ref()),
            self.remote.as_ref().and_then(|file| file.old_path.as_ref()),
        ]
        .into_iter()
        .flatten()
        {
            search.push(' ');
            search.push_str(&path.to_string_lossy());
        }
        if let Some(change) = &self.remote {
            for hash in &change.commits {
                search.push(' ');
                search.push_str(hash);
            }
        }
        let search = search.to_lowercase();
        query.split_whitespace().all(|q| search.contains(q))
    }
}

pub struct Preview {
    pub file: FileRow,
    pub scope: Scope,
    pub scopes: Vec<Scope>,
    pub diff: Option<Diff>,
    pub offset: usize,
    pub max_offset: Cell<usize>,
    pub text: RefCell<selection::PreviewText>,
    refresh: bool,
}

impl Preview {
    fn new(file: FileRow, filter: Filter) -> Self {
        let mut scopes = Vec::new();
        let mut diff = None;
        if let Some(local) = &file.local {
            if local.xy[1] != b'.' || local.xy[0] == b'.' || local.conflict {
                scopes.push(Scope::Worktree);
            }
            if local.xy == *b"??" {
                diff = Some(Diff::Untracked);
            } else if local.xy[0] != b'.' && !local.conflict {
                scopes.push(Scope::Staged);
            }
        }
        if file.remote.is_some() {
            scopes.push(if filter == Filter::Incoming {
                Scope::Incoming
            } else {
                Scope::Outgoing
            });
        }
        let scope = if filter == Filter::Outgoing {
            Scope::Outgoing
        } else {
            scopes[0]
        };
        Self {
            file,
            scopes,
            scope,
            diff: if scope == Scope::Worktree { diff } else { None },
            offset: 0,
            max_offset: Cell::new(0),
            text: RefCell::default(),
            refresh: false,
        }
    }

    fn paths(&self) -> (&Path, Option<&Path>) {
        match self.scope {
            Scope::Worktree | Scope::Staged => {
                let local = self.file.local.as_ref().unwrap();
                let col = usize::from(self.scope == Scope::Worktree);
                let old = if matches!(local.xy[col], b'R' | b'C') {
                    local.old_path.as_deref()
                } else {
                    None
                };
                (&local.path, old)
            }
            _ => {
                let remote = self.file.remote.as_ref().unwrap();
                (&remote.path, remote.old_path.as_deref())
            }
        }
    }
}

pub enum Request {
    Compare(bool),
    Preview(Scope, PathBuf, Option<PathBuf>),
}

pub struct Job {
    pub token: Weak<()>,
    pub repo: Repository,
    pub index: usize,
    pub request: Request,
}

#[derive(Debug, Clone)]
pub enum Answer {
    Changes(usize, bool, Option<Vec<Change>>),
    Preview(Diff),
}

fn serial() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy)]
enum CopyContent {
    Paths(usize),
    Selection,
}

pub struct GitView {
    pub repo: Option<usize>,
    pub repo_menu: Option<usize>,
    pub filter: Filter,
    pub include_untracked: bool,
    pub input: rice_input::InputBuffer,
    pub query: String,
    pub preedit: String,
    pub searching: bool,
    pub counts: [Option<usize>; 5],
    pub rows: Vec<FileRow>,
    pub selected: usize,
    pub preview: Option<Preview>,
    pub busy: bool,
    pub revision: u64,
    token: Arc<()>,
    pending: bool,
    cache: HashMap<(usize, bool), Option<Vec<Change>>>,
    copy: Option<(u64, CopyContent)>,
    feedback: Option<(CopyContent, bool, Instant)>,
}

impl GitView {
    pub fn new(repos: &[Repository], repo: Option<usize>, incoming: bool) -> Self {
        let mut view = Self {
            repo,
            repo_menu: None,
            filter: if incoming {
                Filter::Incoming
            } else {
                Filter::All
            },
            include_untracked: true,
            input: rice_input::InputBuffer::new(),
            query: String::new(),
            preedit: String::new(),
            searching: false,
            counts: [None; 5],
            rows: Vec::new(),
            selected: 0,
            preview: None,
            busy: false,
            revision: 0,
            token: Arc::new(()),
            pending: false,
            cache: HashMap::new(),
            copy: None,
            feedback: None,
        };
        view.rebuild(repos, false);
        view
    }

    fn includes(&self, i: usize) -> bool {
        self.repo.is_none_or(|r| r == i)
    }

    fn missing(&self, repos: &[Repository], incoming: bool) -> Option<usize> {
        repos.iter().enumerate().position(|(i, r)| {
            self.includes(i)
                && matches!(r.tracking, Tracking::Tracked { ahead, behind }
                if (if incoming { behind } else { ahead }) > 0)
                && !self.cache.contains_key(&(i, incoming))
        })
    }

    fn cancel(&mut self) {
        self.token = Arc::new(());
        self.pending = false;
    }

    pub fn schedule(&mut self, repos: &[Repository], send: impl FnOnce(Job) -> bool) {
        if self.pending {
            return;
        }
        let incoming = self.filter == Filter::Incoming;
        let (index, request) = if let Some(p) = &self.preview {
            if p.diff.is_some() && !p.refresh {
                return;
            }
            let (path, old) = p.paths();
            (
                p.file.repo,
                Request::Preview(p.scope, path.to_owned(), old.map(Path::to_owned)),
            )
        } else if let Some(i) = self.missing(repos, incoming) {
            (i, Request::Compare(incoming))
        } else {
            return;
        };
        self.pending = send(Job {
            token: Arc::downgrade(&self.token),
            repo: repos[index].clone(),
            index,
            request,
        });
    }

    pub fn receive(&mut self, repos: &[Repository], token: Weak<()>, answer: Answer) -> bool {
        if !token.ptr_eq(&Arc::downgrade(&self.token)) {
            return false;
        }
        self.pending = false;
        match answer {
            Answer::Changes(i, incoming, changes) => {
                self.cache.insert((i, incoming), changes);
                self.rebuild(repos, self.selected != 0);
            }
            Answer::Preview(diff) => {
                if let Some(preview) = &mut self.preview {
                    if preview.diff.as_ref() != Some(&diff) {
                        *preview.text.get_mut() = Default::default();
                    }
                    preview.diff = Some(diff);
                    preview.refresh = false;
                }
            }
        }
        true
    }

    pub fn refresh(&mut self, before: &[Repository], repos: &[Repository]) {
        if before == repos {
            if let Some(p) = &mut self.preview
                && matches!(p.scope, Scope::Worktree | Scope::Staged)
                && !matches!(p.diff, Some(Diff::Untracked))
            {
                p.refresh = true;
            }
            return;
        }
        self.cancel();
        self.repo_menu = None;
        self.cache.retain(|&(i, _), _| {
            before.get(i).zip(repos.get(i)).is_some_and(|(a, b)| {
                a.root == b.root
                    && a.head == b.head
                    && a.upstream == b.upstream
                    && a.tracking == b.tracking
            })
        });
        self.repo = self
            .repo
            .and_then(|i| repos.iter().position(|r| r.root == before[i].root));
        let previous = self.preview.take();
        self.rebuild(repos, true);
        if let Some(p) = previous
            && let Some(file) = self
                .rows
                .get(self.selected)
                .filter(|r| r.path == p.file.path)
        {
            let mut preview = Preview::new(file.clone(), self.filter);
            if preview.scopes.contains(&p.scope) {
                preview.scope = p.scope;
                if preview.scope != Scope::Worktree {
                    preview.diff = None;
                }
                preview.offset = p.offset;
            }
            self.preview = Some(preview);
        }
    }

    fn rebuild(&mut self, repos: &[Repository], keep_selection: bool) {
        let incoming = self.filter == Filter::Incoming;
        let query = self.query.trim().to_lowercase();
        let mut counts = [0; 5];
        let mut rows = Vec::new();
        let mut tracked = false;
        let mut local_ok = true;
        let mut failed = [false; 2];
        for (i, repo) in repos.iter().enumerate().filter(|(i, _)| self.includes(*i)) {
            tracked |= matches!(repo.tracking, Tracking::Tracked { .. });
            local_ok &= repo.changes.is_some();
            let mut files = BTreeMap::new();
            let row = |path: &Path| FileRow {
                repo: i,
                path: repo.root.join(path),
                local: None,
                remote: None,
            };
            for file in repo.files.iter() {
                if self.include_untracked || file.xy != *b"??" {
                    files
                        .entry(&file.path)
                        .or_insert_with(|| row(&file.path))
                        .local = Some(file.clone());
                }
            }
            for direction in [false, true] {
                let Some(result) = self.cache.get(&(i, direction)) else {
                    continue;
                };
                let Some(changes) = result else {
                    failed[usize::from(direction)] = true;
                    continue;
                };
                for change in changes {
                    if direction {
                        let mut file = row(&change.path);
                        file.remote = Some(change.clone());
                        if file.matches(repo, &query) {
                            counts[4] += 1;
                            if incoming {
                                rows.push(file);
                            }
                        }
                    } else {
                        files
                            .entry(&change.path)
                            .or_insert_with(|| row(&change.path))
                            .remote = Some(change.clone());
                    }
                }
            }
            for file in files.into_values().filter(|r| r.matches(repo, &query)) {
                let local = file.local.is_some();
                let remote = file.remote.is_some();
                for (filter, included) in
                    Filter::ALL
                        .into_iter()
                        .zip([true, local, remote, local && remote])
                {
                    counts[filter.index()] += usize::from(included);
                }
                if !incoming && [true, local, remote, local && remote][self.filter.index()] {
                    rows.push(file);
                }
            }
        }
        let waiting = [false, true].map(|d| self.missing(repos, d).is_some());
        self.counts = counts.map(Some);
        if waiting[0] {
            self.counts[0] = None;
        }
        if !tracked || failed[0] || waiting[0] {
            self.counts[2..4].fill(None);
        }
        if !tracked || failed[1] || waiting[1] {
            self.counts[4] = None;
        }
        if !local_ok || repos.is_empty() {
            if rows.is_empty() {
                self.counts[0] = None;
            }
            self.counts[1] = None;
            self.counts[3] = None;
        }
        rows.sort_by(|a, b| {
            let rank = |r: &FileRow| {
                (
                    !(r.local.is_some() && r.remote.is_some()),
                    r.local.is_none(),
                    r.repo,
                )
            };
            rank(a).cmp(&rank(b)).then_with(|| a.path.cmp(&b.path))
        });
        self.busy = waiting[usize::from(incoming)];
        self.selected = self
            .rows
            .get(self.selected)
            .filter(|_| keep_selection)
            .and_then(|f| rows.iter().position(|r| r.path == f.path))
            .unwrap_or(0);
        self.rows = rows;
        self.revision = serial();
    }
}

impl GitView {
    pub fn note(&self, repos: &[Repository], lang: UiLanguage) -> String {
        let mut parts = Vec::new();
        let mut home = false;
        if repos.is_empty() {
            return lang.pick("저장소 없음", "No repositories").into();
        }
        let mut reasons = Vec::new();
        for (i, r) in repos.iter().enumerate().filter(|(i, _)| self.includes(*i)) {
            home |= r.name.is_none();
            let issue = match r.tracking {
                _ if r.changes.is_none() => Some(lang.pick("상태 조회 실패", "Status unavailable")),
                _ if r.head.as_deref() == Some("(initial)") => {
                    Some(lang.pick("첫 커밋 전", "No commits yet"))
                }
                Tracking::Unset => Some(lang.pick("업스트림 없음", "No upstream")),
                Tracking::Unknown if r.upstream.is_some() => {
                    Some(lang.pick("추적 참조 유실", "Missing upstream ref"))
                }
                Tracking::Unknown => Some(lang.pick("비교 불가", "Comparison unavailable")),
                Tracking::Tracked { .. }
                    if self.cache.get(&(i, self.filter == Filter::Incoming)) == Some(&None) =>
                {
                    Some(lang.pick("비교 실패", "Comparison failed"))
                }
                Tracking::Tracked { ahead, behind } => {
                    if self.repo.is_some() {
                        parts.push(format!(
                            "{} → {}  ↑{ahead} ↓{behind}",
                            r.branch.as_deref().unwrap_or("HEAD"),
                            r.upstream.as_deref().unwrap_or("—")
                        ));
                    }
                    None
                }
            };
            if let Some(issue) = issue
                && !reasons.contains(&issue)
            {
                reasons.push(issue);
            }
        }
        if !reasons.is_empty() {
            parts.push(reasons.join(" · "));
        }
        if home {
            parts.insert(
                0,
                lang.pick("홈은 추적 파일만 표시", "Home shows tracked files only")
                    .into(),
            );
        }
        parts.insert(
            usize::from(home),
            lang.pick("로컬 추적 정보 기준", "Local tracking refs")
                .into(),
        );
        parts.join(" · ")
    }

    pub fn notice(&self, lang: UiLanguage) -> Option<String> {
        let (content, ok, deadline) = self.feedback?;
        if Instant::now() >= deadline {
            return None;
        }
        Some(match (content, ok) {
            (CopyContent::Selection, true) => {
                lang.pick("선택한 텍스트 복사됨", "Selection copied").into()
            }
            (CopyContent::Selection, false) => {
                lang.pick("텍스트 복사 실패", "Could not copy text").into()
            }
            (CopyContent::Paths(_), false) => {
                lang.pick("경로 복사 실패", "Could not copy paths").into()
            }
            (CopyContent::Paths(n), true) if lang == UiLanguage::Ko => format!("경로 {n}개 복사됨"),
            (CopyContent::Paths(1), true) => "Path copied".into(),
            (CopyContent::Paths(n), true) => format!("{n} paths copied"),
        })
    }

    pub fn copied(&mut self, id: u64, ok: bool) -> bool {
        let Some((_, content)) = self.copy.filter(|(req, _)| *req == id) else {
            return false;
        };
        self.copy = None;
        self.feedback = Some((content, ok, Instant::now() + Duration::from_secs(2)));
        true
    }

    pub fn expire_notice(&mut self) -> bool {
        if self
            .feedback
            .is_some_and(|(.., deadline)| Instant::now() >= deadline)
        {
            self.feedback = None;
            return true;
        }
        false
    }

    fn copy_paths(&mut self, action: Action) -> Option<(u64, String)> {
        let files = match action {
            Action::CopyAll if !self.busy && !self.rows.is_empty() => self.rows.as_slice(),
            Action::Copy(rev, i) if self.revision == rev => std::slice::from_ref(self.rows.get(i)?),
            Action::CopyPreview => std::slice::from_ref(&self.preview.as_ref()?.file),
            _ => return None,
        };
        let mut seen = HashSet::new();
        let paths = files
            .iter()
            .filter(|f| seen.insert(&f.path))
            .map(|f| f.path.to_str())
            .collect::<Option<Vec<_>>>();
        let id = serial();
        self.copy = Some((id, CopyContent::Paths(seen.len())));
        if let Some(paths) = paths {
            Some((id, paths.join("\n")))
        } else {
            self.copied(id, false);
            None
        }
    }

    pub fn sync_search(&mut self, repos: &[Repository], preedit: &str) {
        if self.searching {
            if self.preedit != preedit {
                self.preedit = preedit.to_owned();
            }
            if self.query != self.input.text {
                self.query.clone_from(&self.input.text);
                self.rebuild(repos, false);
            }
        }
    }

    pub fn position(&self) -> usize {
        self.preview.as_ref().map_or_else(
            || self.repo_menu.unwrap_or(self.selected),
            |p| p.offset.min(p.max_offset.get()),
        )
    }

    pub fn step(&self, delta: isize) -> Action {
        Action::Jump(self.position().saturating_add_signed(delta))
    }

    pub fn back(&mut self) -> bool {
        if self.preview.take().is_some() {
            self.cancel();
            return true;
        }
        self.repo_menu.take().is_some()
    }

    pub fn apply(&mut self, repos: &[Repository], action: Action) -> Option<(u64, String)> {
        self.feedback = None;
        match action {
            Action::CopySelection => {
                let text = self.preview.as_ref()?.text.borrow().selected()?.to_owned();
                let id = serial();
                self.copy = Some((id, CopyContent::Selection));
                return Some((id, text));
            }
            Action::Copy(..) | Action::CopyAll | Action::CopyPreview => {
                return self.copy_paths(action);
            }
            _ => {}
        }
        self.searching = action == Action::Search;
        self.preedit.clear();
        match action {
            Action::Open(..) | Action::Back => return None,
            Action::Jump(n) => {
                if let Some(p) = &mut self.preview {
                    p.offset = n.min(p.max_offset.get());
                } else if self.repo_menu.is_some() {
                    self.repo_menu = Some(n.min(repos.len()));
                } else {
                    self.selected = n.min(self.rows.len().saturating_sub(1));
                }
                return None;
            }
            Action::Repositories => {
                self.repo_menu = if self.repo_menu.is_some() {
                    None
                } else {
                    Some(self.repo.map_or(0, |i| i + 1))
                };
                return None;
            }
            Action::Search => {
                self.repo_menu = None;
                return None;
            }
            Action::Repository(repo) => {
                if repo.is_some_and(|i| i >= repos.len()) {
                    return None;
                }
                if self.repo != repo {
                    self.cancel();
                }
                self.repo = repo;
            }
            Action::Filter(filter) => {
                if (filter == Filter::Incoming) != (self.filter == Filter::Incoming) {
                    self.cancel();
                }
                self.filter = filter;
            }
            Action::Reset => {
                self.cancel();
                self.filter = Filter::All;
                self.include_untracked = true;
                self.repo = None;
                self.query.clear();
                self.input = rice_input::InputBuffer::new();
            }
            Action::Untracked => self.include_untracked = !self.include_untracked,
            Action::File(rev, i) => {
                if self.revision == rev
                    && let Some(file) = self.rows.get(i)
                {
                    let preview = Preview::new(file.clone(), self.filter);
                    self.selected = i;
                    self.cancel();
                    self.preview = Some(preview);
                }
                return None;
            }
            Action::Scope(scope) => {
                if let Some(p) = &mut self.preview
                    && p.scope != scope
                    && p.scopes.contains(&scope)
                {
                    p.scope = scope;
                    *p.text.get_mut() = Default::default();
                    p.refresh = false;
                    p.diff = (scope == Scope::Worktree
                        && p.file.local.as_ref().is_some_and(|f| f.xy == *b"??"))
                    .then_some(Diff::Untracked);
                    p.offset = 0;
                    self.cancel();
                }
                return None;
            }
            Action::Copy(..) | Action::CopyAll | Action::CopyPreview | Action::CopySelection => {
                unreachable!()
            }
        }
        self.repo_menu = None;
        self.preview = None;
        self.rebuild(repos, false);
        None
    }
}

#[cfg(test)]
mod tests;
