//! Pure domain state and query/filtering logic for the Raycast-inspired
//! Omni-Locus & Spaces floating palette (`SurfaceMode::Locus`).

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::apps::{AppEntry, AppId, FrecencyEntry};
use crate::services::clipboard_store::{ClipEntry, SnippetEntry};
use crate::services::job_runs::JobRun;
use crate::services::store_client::{LocusFlow, LocusObject, LocusSpace};

pub const LOCUS_WIDTH: u32 = 780;
pub const LOCUS_HEIGHT: u32 = 520;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocusScope {
    All,
    ActiveSpace,
    Space(String),
}

impl LocusScope {
    pub fn filter_space<'a>(&'a self, active_space: &'a str) -> Option<&'a str> {
        match self {
            Self::All => None,
            Self::ActiveSpace => Some(active_space),
            Self::Space(name) => Some(name.as_str()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryPrefix {
    Windows,
    None,
    Spaces,    // @
    Flows,     // ~
    Clipboard, // !
    Commands,  // >
    Tag,       // #
    Shortcuts, // ?
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocusCommandId {
    CreateSpace,
    OpenControlCenter,
    OpenClipboard,
    OpenShortcuts,
    GarbageCollect,
    ToggleTheme,
    OpenDrawer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocusCommandDef {
    pub id: LocusCommandId,
    pub title: &'static str,
    pub ko_title: &'static str,
    pub ko_subtitle: &'static str,
    pub subtitle: &'static str,
    pub keywords: &'static str,
}

impl LocusCommandDef {
    pub fn title(&self, lang: crate::config::UiLanguage) -> &'static str {
        lang.pick(self.ko_title, self.title)
    }

    pub fn subtitle(&self, lang: crate::config::UiLanguage) -> &'static str {
        lang.pick(self.ko_subtitle, self.subtitle)
    }
}

pub const LOCUS_COMMANDS: [LocusCommandDef; 7] = [
    LocusCommandDef {
        id: LocusCommandId::CreateSpace,
        ko_title: "새 공간 만들기…",
        ko_subtitle: "작업 목적에 맞는 새 공간 추가",
        title: "Create New Space...",
        subtitle: "Add an intent-based workspace in neuzot-store",
        keywords: "new space create workspace",
    },
    LocusCommandDef {
        id: LocusCommandId::OpenControlCenter,
        ko_title: "제어 센터 열기",
        ko_subtitle: "오디오 · 네트워크 · 블루투스 · 디스플레이",
        title: "Open Control Center",
        subtitle: "Audio (PipeWire) · Network · Bluetooth · Display",
        keywords: "control center audio sound volume pipewire network wifi bluetooth display monitor",
    },
    LocusCommandDef {
        id: LocusCommandId::OpenClipboard,
        ko_title: "클립보드 기록과 스니펫",
        ko_subtitle: "복사한 항목과 스니펫 검색 (!)",
        title: "Clipboard History & Snippets",
        subtitle: "Search recent clipboard items and quick snippets (!)",
        keywords: "clipboard history paste copy snippet template",
    },
    LocusCommandDef {
        id: LocusCommandId::OpenShortcuts,
        ko_title: "단축키 안내 (?)",
        ko_subtitle: "현재 키보드 단축키 검색",
        title: "Shortcuts Guide (?)",
        subtitle: "Live shortcuts from ~/.config/neuzot/keybinds.json (?)",
        keywords: "shortcuts keys keybinds cheatsheet hotkeys guide help mango vim 빔 단축키 가이드",
    },
    LocusCommandDef {
        id: LocusCommandId::GarbageCollect,
        ko_title: "저장소 정리",
        ko_subtitle: "원본 파일이 사라진 항목 삭제",
        title: "Garbage Collect Store",
        subtitle: "Remove stale objects whose backing files no longer exist",
        keywords: "gc clean store prune",
    },
    LocusCommandDef {
        id: LocusCommandId::ToggleTheme,
        ko_title: "테마 전환",
        ko_subtitle: "글래스 다크 · 기본 다크 · 라이트",
        title: "Toggle Theme",
        subtitle: "Cycle Liquid Glass Dark / Basic Dark / Light",
        keywords: "theme dark light appearance",
    },
    LocusCommandDef {
        id: LocusCommandId::OpenDrawer,
        ko_title: "드로어 열기",
        ko_subtitle: "AI · 번역 · 앱 · 터미널",
        title: "Open Side Drawer",
        subtitle: "Switch to AI · Translate · Apps · Term drawer",
        keywords: "drawer sidebar ai translate terminal",
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuideHotkey {
    pub keys: String,
    pub category: String,
    pub desc: String,
}

fn clean_md_cell(s: &str) -> String {
    s.trim()
        .replace('`', "")
        .replace("**", "")
        .replace("\\`", "`")
        .trim()
        .to_string()
}

/// Parse `~/.config/neuzot/KEYMAP.md` tables into searchable shortcut rows.
pub fn parse_mango_guide(md: &str, lang: crate::config::UiLanguage) -> Vec<GuideHotkey> {
    let mut out = Vec::new();
    let mut category = lang.pick("일반", "General").to_string();
    let mut in_code_fence = false;
    let mut table_header: Vec<String> = Vec::new();

    for raw_line in md.lines() {
        let line = raw_line.trim();
        if line.starts_with("```") {
            in_code_fence = !in_code_fence;
            continue;
        }
        if in_code_fence {
            continue;
        }
        if let Some(rest) = line.strip_prefix("## ") {
            let trimmed = rest.trim();
            // Strip leading "1. " section number if present
            let clean = trimmed
                .split_once(". ")
                .filter(|(num, _)| !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()))
                .map(|(_, name)| name.trim())
                .unwrap_or(trimmed);
            category = clean.to_string();
            table_header.clear();
            continue;
        }
        if !line.starts_with('|') || !line.ends_with('|') {
            table_header.clear();
            continue;
        }
        let cells: Vec<String> = line
            .trim_matches('|')
            .split('|')
            .map(clean_md_cell)
            .collect();
        if cells.is_empty() {
            continue;
        }
        // Skip alignment separator row like | :--- | :--- |
        if cells
            .iter()
            .all(|c| c.is_empty() || c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
        {
            continue;
        }
        // First non-separator row of a table is the header
        if table_header.is_empty() {
            table_header = cells;
            continue;
        }

        // Detect multi-pair tables (e.g. | 키 | 레이아웃 | 키 | 레이아웃 |)
        let first_hdr = table_header.first().map(String::as_str).unwrap_or("");
        if table_header.len() >= 4 && matches!(first_hdr, "키" | "물리 키") {
            for pair in cells.chunks(2) {
                if pair.len() == 2 && !pair[0].is_empty() && !pair[1].is_empty() {
                    let desc = if first_hdr == "물리 키" {
                        format!("{} {} (Corne)", lang.pick("태그 이동", "Switch to tag"), pair[1])
                    } else {
                        format!("{}: {}", lang.pick("레이아웃", "Layout"), pair[1])
                    };
                    let keys = if first_hdr == "물리 키" {
                        format!("Meta + {}", pair[0])
                    } else {
                        format!("F17 → {}", pair[0])
                    };
                    out.push(GuideHotkey {
                        keys,
                        category: category.clone(),
                        desc,
                    });
                }
            }
            continue;
        }

        // Standard 2- or 3-column table: | 기능/동작 | 단축키/물리 키 | (optional Mango 수신) |
        if cells.len() >= 2 && !cells[0].is_empty() && !cells[1].is_empty() {
            out.push(GuideHotkey {
                keys: cells[1].clone(),
                category: category.clone(),
                desc: cells[0].clone(),
            });
        }
    }
    out
}

#[derive(Debug, serde::Deserialize)]
struct KeybindsJsonFile {
    #[serde(default)]
    bindings: Vec<KeybindJsonEntry>,
}

#[derive(Debug, serde::Deserialize)]
struct KeybindJsonEntry {
    #[serde(default)]
    mods: Vec<String>,
    key: String,
    action: String,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    desc: Option<String>,
}

fn format_key_label(key: &str) -> String {
    match key.trim() {
        "space" => "Space".to_string(),
        "comma" => ",".to_string(),
        "period" => ".".to_string(),
        "equal" => "=".to_string(),
        "minus" => "-".to_string(),
        "Return" | "return" => "Enter".to_string(),
        "Escape" | "escape" => "Esc".to_string(),
        k if k.len() == 1 => k.to_ascii_uppercase(),
        k => k.to_string(),
    }
}

fn format_mod_label(m: &str) -> String {
    match m.trim().to_ascii_lowercase().as_str() {
        "super" | "meta" | "logo" | "mod4" => "Super".to_string(),
        "ctrl" | "control" => "Ctrl".to_string(),
        "shift" => "Shift".to_string(),
        "alt" | "mod1" => "Alt".to_string(),
        other => other.to_string(),
    }
}

fn infer_keybind_category(action: &str, lang: crate::config::UiLanguage) -> &'static str {
    let a = action.trim();
    if a.starts_with("ws ") || a.starts_with("move-ws ") {
        lang.pick("작업 공간", "Workspace")
    } else if a.starts_with("focus") {
        lang.pick("포커스", "Focus")
    } else if a.starts_with("toggle-") || a.starts_with("layout") || a.starts_with("resize-focused ") || a == "close" {
        lang.pick("창", "Window")
    } else if a == "reload" || a == "quit" {
        lang.pick("시스템", "System")
    } else if a.starts_with("spawn") {
        lang.pick("앱과 명령", "Apps & Commands")
    } else {
        lang.pick("일반", "General")
    }
}

/// Parse `~/.config/neuzot/keybinds.json` into searchable shortcut rows.
pub fn parse_keybinds_json_hotkeys(raw: &str, lang: crate::config::UiLanguage) -> Vec<GuideHotkey> {
    let Ok(parsed) = serde_json::from_str::<KeybindsJsonFile>(raw) else {
        return Vec::new();
    };
    parsed
        .bindings
        .into_iter()
        .filter(|b| !b.key.trim().is_empty() && !b.action.trim().is_empty())
        .map(|b| {
            let mut parts: Vec<String> = b.mods.iter().map(|m| format_mod_label(m)).collect();
            parts.push(format_key_label(&b.key));
            let keys = parts.join(" + ");
            let category = b
                .category
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| infer_keybind_category(&b.action, lang))
                .to_string();
            let desc = b
                .desc
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                // The previous generator described a tile action that never
                // existed. Refresh only its exact default, keeping custom text.
                .filter(|s| {
                    b.action.trim() != "spawn neuzot-drawer ipc smart-width-cycle"
                        || *s != "타일/드로어 너비 프리셋 순환"
                })
                .map(str::to_owned)
                .unwrap_or_else(|| crate::cheatsheet::binding_label(b.action.trim(), lang));
            GuideHotkey {
                keys,
                category,
                desc,
            }
        })
        .collect()
}

pub fn load_mango_guide_hotkeys(lang: crate::config::UiLanguage) -> Vec<GuideHotkey> {
    let config = crate::paths::config_home();
    let keybinds_json = config.join("neuzot/keybinds.json");
    if let Ok(raw) = std::fs::read_to_string(&keybinds_json) {
        let items = parse_keybinds_json_hotkeys(&raw, lang);
        if !items.is_empty() {
            return items;
        }
    }

    let primary = config.join("neuzot/KEYMAP.md");
    let path = if primary.exists() {
        primary
    } else {
        config.join("mango/MANGO_GUIDE.md")
    };
    std::fs::read_to_string(path)
        .map(|md| parse_mango_guide(&md, lang))
        .unwrap_or_default()
}

pub fn downloads_title(lang: crate::config::UiLanguage) -> &'static str {
    lang.pick("다운로드 폴더 · 최근 수정", "Downloads · Recently modified")
}

pub enum RecentDownloads {
    Loading(u64),
    Ready(Vec<PathBuf>),
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocusItem {
    Window(crate::mango_ipc::OpenWindow),
    Space(LocusSpace),
    Flow(LocusFlow),
    ClipEntry(ClipEntry),
    Snippet(SnippetEntry),
    Object(LocusObject),
    RecentDownloads,
    DownloadFile(PathBuf),
    JobRun(JobRun),
    App {
        app_idx: usize,
        name: String,
        subtitle: String,
    },
    Command(LocusCommandId),
    GuideHotkey(GuideHotkey),
}

impl LocusItem {
    pub fn primary_action_label(&self, lang: crate::config::UiLanguage) -> &'static str {
        match self {
            Self::Window(_) => lang.pick("창 전환", "Switch window"),
            Self::Space(_) => lang.pick("공간 전환", "Switch Space"),
            Self::Flow(_) => lang.pick("흐름 실행", "Activate Flow"),
            Self::ClipEntry(_) => lang.pick("복사", "Copy"),
            Self::Snippet(_) => lang.pick("스니펫 복사", "Copy Snippet"),
            Self::Object(_) | Self::DownloadFile(_) => lang.pick("열기", "Open"),
            Self::RecentDownloads => lang.pick("목록 보기", "Show files"),
            Self::JobRun(_) => lang.pick("로그 열기", "Open log"),
            Self::App { .. } => lang.pick("실행", "Launch"),
            Self::Command(_) => lang.pick("실행", "Run"),
            Self::GuideHotkey(_) => lang.pick("단축키 복사", "Copy Key"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocusRow {
    Section(String),
    Item(LocusItem),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocusActionId {
    Primary,
    MirrorToSpace,
    CopyPath,
    OpenInTerminal,
    BrowseSpace,
    CreateSpace,
    CopyExec,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocusActionEntry {
    pub id: LocusActionId,
    pub label: &'static str,
    pub shortcut: &'static str,
}

#[derive(Debug, Clone)]
pub enum ActionPanelMode {
    Closed,
    Root {
        selected: usize,
    },
    MirrorPicker {
        object_id: i64,
        selected: usize,
    },
    CreateSpace {
        name: Box<rice_input::InputBuffer>,
        intent: Box<rice_input::InputBuffer>,
        focus_intent: bool,
    },
}

pub struct LocusState {
    pub windows: Vec<crate::mango_ipc::OpenWindow>,
    pub is_open: bool,
    pub input: rice_input::InputBuffer,
    pub scope: LocusScope,
    pub store_online: bool,
    pub active_space: String,
    pub spaces: Vec<LocusSpace>,
    pub flows: Vec<LocusFlow>,
    pub clips: Vec<ClipEntry>,
    pub snippets: Vec<SnippetEntry>,
    pub objects: Vec<LocusObject>,
    pub recent_downloads: Option<RecentDownloads>,
    next_downloads_id: u64,
    pub job_runs: Vec<JobRun>,
    pub guide_hotkeys: Vec<GuideHotkey>,
    pub selected: usize,
    pub scroll: usize,
    pub inspector_open: bool,
    pub action_panel: ActionPanelMode,
    pub status_flash: Option<(String, Instant)>,
    last_filter: Option<(QueryPrefix, String, Option<String>)>,
}

impl Default for LocusState {
    fn default() -> Self {
        Self::new()
    }
}

impl LocusState {
    pub fn new() -> Self {
        Self {
            windows: Vec::new(),
            is_open: false,
            input: rice_input::InputBuffer::new(),
            scope: LocusScope::All,
            store_online: false,
            active_space: "Inbox".to_string(),
            spaces: Vec::new(),
            flows: Vec::new(),
            clips: Vec::new(),
            snippets: Vec::new(),
            objects: Vec::new(),
            recent_downloads: None,
            next_downloads_id: 0,
            job_runs: Vec::new(),
            guide_hotkeys: Vec::new(),
            selected: 0,
            scroll: 0,
            inspector_open: false,
            action_panel: ActionPanelMode::Closed,
            status_flash: None,
            last_filter: None,
        }
    }

    pub fn reset_on_open(&mut self) {
        self.recent_downloads = None;
        self.job_runs.clear();
        self.input.text.clear();
        self.input.cursor = 0;
        self.input.sel_anchor = None;
        self.selected = 0;
        self.scroll = 0;
        self.action_panel = ActionPanelMode::Closed;
        self.last_filter = None;
    }

    pub fn request_downloads(&mut self) -> u64 {
        self.next_downloads_id = self.next_downloads_id.wrapping_add(1);
        self.selected = 0;
        self.scroll = 0;
        self.action_panel = ActionPanelMode::Closed;
        self.recent_downloads = Some(RecentDownloads::Loading(self.next_downloads_id));
        self.next_downloads_id
    }

    pub fn finish_downloads(
        &mut self,
        id: u64,
        result: Result<Vec<PathBuf>, neuzot_file_system::Error>,
    ) -> bool {
        if !matches!(self.recent_downloads, Some(RecentDownloads::Loading(now)) if now == id) {
            return false;
        }
        self.recent_downloads = Some(match result {
            Ok(paths) => RecentDownloads::Ready(paths),
            Err(_) => RecentDownloads::Unavailable,
        });
        true
    }

    pub fn leave_downloads(&mut self) -> bool {
        if self.recent_downloads.take().is_none() {
            return false;
        }
        self.selected = 0;
        self.scroll = 0;
        self.action_panel = ActionPanelMode::Closed;
        true
    }

    pub fn set_flash(&mut self, msg: impl Into<String>) {
        self.status_flash = Some((msg.into(), Instant::now() + Duration::from_secs(3)));
    }

    pub fn active_flash(&self) -> Option<&str> {
        let (msg, until) = self.status_flash.as_ref()?;
        if Instant::now() <= *until {
            Some(msg.as_str())
        } else {
            None
        }
    }

    pub fn parse_query<'a>(&self, raw: &'a str) -> (QueryPrefix, &'a str) {
        let trimmed = raw.trim_start();
        if let Some(rest) = trimmed.strip_prefix('=') {
            (QueryPrefix::Windows, rest.trim())
        } else if let Some(rest) = trimmed.strip_prefix('@') {
            (QueryPrefix::Spaces, rest.trim())
        } else if let Some(rest) = trimmed.strip_prefix('~') {
            (QueryPrefix::Flows, rest.trim())
        } else if let Some(rest) = trimmed.strip_prefix('!') {
            (QueryPrefix::Clipboard, rest.trim())
        } else if let Some(rest) = trimmed.strip_prefix('>') {
            (QueryPrefix::Commands, rest.trim())
        } else if let Some(rest) = trimmed.strip_prefix('#') {
            (QueryPrefix::Tag, rest.trim())
        } else if let Some(rest) = trimmed.strip_prefix('?') {
            (QueryPrefix::Shortcuts, rest.trim())
        } else {
            (QueryPrefix::None, trimmed.trim())
        }
    }

    pub fn select_query(&mut self) {
        self.input.cursor = self.input.text.len();
        self.input.sel_anchor = (!self.input.text.is_empty()).then_some(0);
    }

    /// Edits reset navigation even for local filters. An empty query still
    /// requests a fresh object list when the space changes.
    pub fn sync_query(&mut self) -> Option<(String, Option<String>)> {
        if !matches!(self.action_panel, ActionPanelMode::Closed) {
            return None;
        }
        let (prefix, term) = self.parse_query(&self.input.text);
        let scope = self.scope.filter_space(&self.active_space).map(str::to_owned);
        let filter = (prefix, term.to_owned(), scope);
        if self.last_filter.as_ref() == Some(&filter) {
            return None;
        }
        self.selected = 0;
        self.scroll = 0;
        self.last_filter = Some(filter.clone());
        matches!(prefix, QueryPrefix::None | QueryPrefix::Tag).then_some((filter.1, filter.2))
    }

    pub fn accepts_results(&self, query: &str, scope: Option<&str>) -> bool {
        matches!(&self.last_filter, Some((QueryPrefix::None | QueryPrefix::Tag, term, space))
            if term == query && space.as_deref() == scope)
    }

    pub fn build_rows(
        &self,
        lang: crate::config::UiLanguage,
        ime_preedit: &str,
        all_apps: &[AppEntry],
        frecency: &HashMap<AppId, FrecencyEntry>,
    ) -> Vec<LocusRow> {
        if let Some(downloads) = &self.recent_downloads {
            let message = match downloads {
                RecentDownloads::Loading(_) => lang.pick("다운로드 폴더 읽는 중…", "Reading Downloads…"),
                RecentDownloads::Unavailable => lang.pick("다운로드 폴더를 읽을 수 없습니다", "Downloads folder unavailable"),
                RecentDownloads::Ready(paths) if paths.is_empty() => lang.pick("표시할 파일이 없습니다", "No files to show"),
                RecentDownloads::Ready(paths) => return paths.iter().cloned()
                    .map(|path| LocusRow::Item(LocusItem::DownloadFile(path))).collect(),
            };
            return vec![LocusRow::Section(message.into())];
        }
        let full_query = if ime_preedit.is_empty() {
            self.input.text.clone()
        } else {
            rice_input::format_input_text(&self.input.text, self.input.cursor, ime_preedit).0
        };
        let (prefix, term) = self.parse_query(&full_query);
        let term_lower = term.to_ascii_lowercase();
        let mut rows = Vec::new();

        let windows_only = prefix == QueryPrefix::Windows;
        if windows_only || (prefix == QueryPrefix::None && !term_lower.is_empty()
            && matches!(self.scope, LocusScope::All)) {
            let matches = self.windows.iter().filter(|w| {
                term_lower.is_empty() || w.title.to_ascii_lowercase().contains(&term_lower)
                    || w.app_id.to_ascii_lowercase().contains(&term_lower)
                    || format!("t{}", w.workspace) == term_lower
            });
            for w in matches.take(if windows_only { usize::MAX } else { 4 }) {
                if rows.is_empty() {
                    rows.push(LocusRow::Section(lang.pick("열린 창", "Windows").into()));
                }
                rows.push(LocusRow::Item(LocusItem::Window(w.clone())));
            }
            if windows_only {
                if rows.is_empty() {
                    rows.push(LocusRow::Section(lang.pick("일치하는 창이 없습니다", "No matching windows").into()));
                }
                return rows;
            }
        }

        // 1. SPACES section
        if matches!(prefix, QueryPrefix::None | QueryPrefix::Spaces) {
            let mut matched_spaces: Vec<&LocusSpace> = self
                .spaces
                .iter()
                .filter(|sp| {
                    if term_lower.is_empty() {
                        true
                    } else {
                        sp.name.to_ascii_lowercase().contains(&term_lower)
                            || sp.intent.to_ascii_lowercase().contains(&term_lower)
                    }
                })
                .collect();
            // Active space first
            matched_spaces.sort_by_key(|sp| !sp.name.eq_ignore_ascii_case(&self.active_space));
            let cap = if prefix == QueryPrefix::Spaces { 12 } else { 3 };
            if !matched_spaces.is_empty() {
                rows.push(LocusRow::Section(lang.pick("공간", "Spaces").to_string()));
                for sp in matched_spaces.into_iter().take(cap) {
                    rows.push(LocusRow::Item(LocusItem::Space(sp.clone())));
                }
            }
        }

        if prefix == QueryPrefix::None && term_lower.is_empty() {
            rows.push(LocusRow::Section(lang.pick("빠른 접근", "Quick access").into()));
            rows.push(LocusRow::Item(LocusItem::RecentDownloads));
        }

        // Opt-in local jobs aren't Store objects and are never mirrored.
        if prefix == QueryPrefix::None && matches!(self.scope, LocusScope::All) {
            let mut jobs = self.job_runs.iter().filter(|job| {
                job.name.to_ascii_lowercase().contains(&term_lower)
                    || job.id.to_ascii_lowercase().contains(&term_lower)
            }).take(if term_lower.is_empty() { 3 } else { 8 }).peekable();
            if jobs.peek().is_some() {
                rows.push(LocusRow::Section(lang.pick("작업 실행 기록", "Job Runs").into()));
                rows.extend(jobs.cloned().map(|job| LocusRow::Item(LocusItem::JobRun(job))));
            }
        }

        // 1.5. FLOWS section (Mercury OS reusable workflow contexts)
        if matches!(prefix, QueryPrefix::None | QueryPrefix::Flows) {
            let matched_flows: Vec<&LocusFlow> = self
                .flows
                .iter()
                .filter(|f| {
                    if term_lower.is_empty() {
                        true
                    } else {
                        f.name.to_ascii_lowercase().contains(&term_lower)
                            || f.space_name.to_ascii_lowercase().contains(&term_lower)
                            || f.description.to_ascii_lowercase().contains(&term_lower)
                    }
                })
                .collect();
            let cap = if prefix == QueryPrefix::Flows { 12 } else { 3 };
            if !matched_flows.is_empty() {
                rows.push(LocusRow::Section(lang.pick("흐름", "Flows").to_string()));
                for f in matched_flows.into_iter().take(cap) {
                    rows.push(LocusRow::Item(LocusItem::Flow(f.clone())));
                }
            }
        }

        // 1.7. CLIPBOARD HISTORY & SNIPPETS section (`!` prefix or `;` snippet keyword)
        if prefix == QueryPrefix::Clipboard || term_lower.starts_with(';') {
            let matched_clips: Vec<&ClipEntry> = self
                .clips
                .iter()
                .filter(|c| {
                    term_lower.is_empty()
                        || c.content.to_ascii_lowercase().contains(&term_lower)
                        || c.preview.to_ascii_lowercase().contains(&term_lower)
                })
                .collect();
            if prefix == QueryPrefix::Clipboard && !matched_clips.is_empty() {
                rows.push(LocusRow::Section(lang.pick("클립보드 기록", "Clipboard History").to_string()));
                for c in matched_clips.into_iter().take(12) {
                    rows.push(LocusRow::Item(LocusItem::ClipEntry(c.clone())));
                }
            }

            let matched_snips: Vec<&SnippetEntry> = self
                .snippets
                .iter()
                .filter(|sn| {
                    term_lower.is_empty()
                        || sn.keyword.to_ascii_lowercase().contains(&term_lower)
                        || sn.name.to_ascii_lowercase().contains(&term_lower)
                        || sn.content.to_ascii_lowercase().contains(&term_lower)
                })
                .collect();
            if !matched_snips.is_empty() {
                rows.push(LocusRow::Section(lang.pick("스니펫", "Snippets").to_string()));
                for sn in matched_snips.into_iter().take(8) {
                    rows.push(LocusRow::Item(LocusItem::Snippet(sn.clone())));
                }
            }
        }

        // 2. OBJECTS section (from neuzot-store)
        if matches!(prefix, QueryPrefix::None | QueryPrefix::Tag) {
            let filtered_objs: Vec<&LocusObject> = self
                .objects
                .iter()
                .filter(|obj| {
                    if let Some(sp) = self.scope.filter_space(&self.active_space)
                        && !obj.spaces.iter().any(|s| s.eq_ignore_ascii_case(sp))
                    {
                        return false;
                    }
                    if prefix == QueryPrefix::Tag {
                        if term_lower.is_empty() {
                            return !obj.tags.is_empty();
                        }
                        return obj
                            .tags
                            .iter()
                            .any(|t| t.to_ascii_lowercase().contains(&term_lower));
                    }
                    if term_lower.is_empty() {
                        return true;
                    }
                    obj.title.to_ascii_lowercase().contains(&term_lower)
                        || obj
                            .tags
                            .iter()
                            .any(|t| t.to_ascii_lowercase().contains(&term_lower))
                        || obj
                            .spaces
                            .iter()
                            .any(|s| s.to_ascii_lowercase().contains(&term_lower))
                        || obj.backing_path.to_ascii_lowercase().contains(&term_lower)
                })
                .collect();

            if !filtered_objs.is_empty() {
                let header = if term_lower.is_empty() && prefix == QueryPrefix::None {
                    match &self.scope {
                        LocusScope::All | LocusScope::ActiveSpace => self.active_space.clone(),
                        LocusScope::Space(name) => name.clone(),
                    }
                } else if prefix == QueryPrefix::Tag {
                    lang.pick("태그가 있는 항목", "Tagged Objects").to_string()
                } else {
                    lang.pick("항목", "Objects").to_string()
                };
                rows.push(LocusRow::Section(header));
                let cap = if term_lower.is_empty() { 6 } else { 12 };
                for obj in filtered_objs.into_iter().take(cap) {
                    rows.push(LocusRow::Item(LocusItem::Object(obj.clone())));
                }
            }
        }

        // 3. APPLICATIONS section (reuses existing neuzot-shell frecency catalog)
        if prefix == QueryPrefix::None && matches!(self.scope, LocusScope::All) {
            let mut apps: Vec<(usize, &AppEntry, u32)> = all_apps
                .iter()
                .enumerate()
                .filter(|(_, a)| {
                    if term_lower.is_empty() {
                        true
                    } else {
                        a.name.to_ascii_lowercase().contains(&term_lower)
                            || a.generic_name.to_ascii_lowercase().contains(&term_lower)
                            || a.comment.to_ascii_lowercase().contains(&term_lower)
                    }
                })
                .map(|(idx, a)| {
                    let count = frecency.get(&a.id).map(|f| f.count).unwrap_or(0);
                    (idx, a, count)
                })
                .collect();
            apps.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.name.cmp(&b.1.name)));
            let cap = if term_lower.is_empty() { 4 } else { 8 };
            if !apps.is_empty() {
                rows.push(LocusRow::Section(if term_lower.is_empty() {
                    lang.pick("추천", "Suggestions").to_string()
                } else {
                    lang.pick("앱", "Applications").to_string()
                }));
                for (app_idx, app, _) in apps.into_iter().take(cap) {
                    let subtitle = if !app.comment.is_empty() {
                        app.comment.clone()
                    } else if !app.generic_name.is_empty() {
                        app.generic_name.clone()
                    } else {
                        lang.pick("앱", "Application").to_string()
                    };
                    rows.push(LocusRow::Item(LocusItem::App {
                        app_idx,
                        name: app.name.clone(),
                        subtitle,
                    }));
                }
            }
        }

        // 4. COMMANDS section
        if matches!(prefix, QueryPrefix::None | QueryPrefix::Commands) {
            let cmds: Vec<&LocusCommandDef> = LOCUS_COMMANDS
                .iter()
                .filter(|c| {
                    if prefix == QueryPrefix::Commands {
                        term_lower.is_empty()
                            || c.title.to_ascii_lowercase().contains(&term_lower)
                            || c.ko_title.contains(&term_lower)
                            || c.subtitle.to_ascii_lowercase().contains(&term_lower)
                            || c.ko_subtitle.contains(&term_lower)
                            || c.keywords.contains(&term_lower)
                    } else if term_lower.is_empty() {
                        // Show Create Space on empty query as a subtle discovery affordance
                        c.id == LocusCommandId::CreateSpace
                    } else {
                        c.title.to_ascii_lowercase().contains(&term_lower)
                            || c.ko_title.contains(&term_lower)
                            || c.keywords.contains(&term_lower)
                    }
                })
                .collect();
            if !cmds.is_empty() {
                rows.push(LocusRow::Section(lang.pick("명령", "Commands").to_string()));
                for c in cmds {
                    rows.push(LocusRow::Item(LocusItem::Command(c.id)));
                }
            }
        }

        // 5. SHORTCUTS GUIDE section (`?` prefix loads live from ~/.config/neuzot/KEYMAP.md)
        if prefix == QueryPrefix::Shortcuts
            || (!term_lower.is_empty() && prefix == QueryPrefix::None)
        {
            let matched: Vec<&GuideHotkey> = self
                .guide_hotkeys
                .iter()
                .filter(|hk| {
                    if prefix == QueryPrefix::Shortcuts && term_lower.is_empty() {
                        return true;
                    }
                    if term_lower.is_empty() {
                        return false;
                    }
                    hk.keys.to_ascii_lowercase().contains(&term_lower)
                        || hk.category.to_ascii_lowercase().contains(&term_lower)
                        || hk.desc.to_ascii_lowercase().contains(&term_lower)
                })
                .collect();

            if !matched.is_empty() {
                if prefix == QueryPrefix::Shortcuts {
                    let mut last_cat: Option<&str> = None;
                    for hk in matched {
                        if last_cat != Some(hk.category.as_str()) {
                            rows.push(LocusRow::Section(hk.category.clone()));
                            last_cat = Some(hk.category.as_str());
                        }
                        rows.push(LocusRow::Item(LocusItem::GuideHotkey(hk.clone())));
                    }
                } else {
                    rows.push(LocusRow::Section(lang.pick("단축키", "Shortcuts").to_string()));
                    for hk in matched.into_iter().take(6) {
                        rows.push(LocusRow::Item(LocusItem::GuideHotkey(hk.clone())));
                    }
                }
            }
        }

        rows
    }

    pub fn selectable_items(rows: &[LocusRow]) -> Vec<(usize, &LocusItem)> {
        rows.iter()
            .enumerate()
            .filter_map(|(idx, r)| match r {
                LocusRow::Item(item) => Some((idx, item)),
                LocusRow::Section(_) => None,
            })
            .collect()
    }

    pub fn clamp_selection(&mut self, item_count: usize) {
        if item_count == 0 {
            self.selected = 0;
            self.scroll = 0;
        } else if self.selected >= item_count {
            self.selected = item_count - 1;
        }
    }

    pub fn move_selection(&mut self, delta: isize, item_count: usize) {
        if item_count == 0 {
            self.selected = 0;
            return;
        }
        let next = (self.selected as isize + delta).rem_euclid(item_count as isize) as usize;
        self.selected = next;
    }

    pub fn copy_action(item: &LocusItem) -> Option<LocusActionId> {
        Self::actions_for_item(item, crate::config::UiLanguage::Ko)
            .into_iter()
            .map(|action| action.id)
            .find(|id| matches!(id, LocusActionId::CopyPath | LocusActionId::CopyExec))
    }

    pub fn actions_for_item(item: &LocusItem, lang: crate::config::UiLanguage) -> Vec<LocusActionEntry> {
        match item {
            LocusItem::Object(_) => vec![
                LocusActionEntry {
                    id: LocusActionId::Primary,
                    label: lang.pick("항목 열기", "Open Object"),
                    shortcut: "↵",
                },
                LocusActionEntry {
                    id: LocusActionId::MirrorToSpace,
                    label: lang.pick("다른 공간에 표시…", "Mirror to Space..."),
                    shortcut: "^M",
                },
                LocusActionEntry {
                    id: LocusActionId::CopyPath,
                    label: lang.pick("원본 경로 복사", "Copy Backing Path"),
                    shortcut: "^⇧C",
                },
                LocusActionEntry {
                    id: LocusActionId::OpenInTerminal,
                    label: lang.pick("상위 폴더를 터미널에서 열기", "Open Parent in Terminal"),
                    shortcut: "^T",
                },
            ],
            LocusItem::Space(_) => vec![
                LocusActionEntry {
                    id: LocusActionId::Primary,
                    label: lang.pick("공간 전환", "Switch Active Space"),
                    shortcut: "↵",
                },
                LocusActionEntry {
                    id: LocusActionId::BrowseSpace,
                    label: lang.pick("공간 내 항목 보기", "Browse Objects in Space"),
                    shortcut: "Tab",
                },
                LocusActionEntry {
                    id: LocusActionId::CreateSpace,
                    label: lang.pick("새 공간 만들기…", "Create New Space..."),
                    shortcut: "^N",
                },
            ],
            LocusItem::Window(_) => vec![LocusActionEntry {
                id: LocusActionId::Primary,
                label: lang.pick("창 전환", "Switch window"),
                shortcut: "↵",
            }],
            LocusItem::Flow(_) => vec![LocusActionEntry {
                id: LocusActionId::Primary,
                label: lang.pick("흐름 실행 (공간 + 명령)", "Activate Flow (Space + Commands)"),
                shortcut: "↵",
            }],
            LocusItem::ClipEntry(_) => vec![LocusActionEntry {
                id: LocusActionId::Primary,
                label: lang.pick("클립보드에 복사", "Copy to Clipboard"),
                shortcut: "↵",
            }],
            LocusItem::Snippet(_) => vec![LocusActionEntry {
                id: LocusActionId::Primary,
                label: lang.pick("스니펫 복사", "Copy Snippet to Clipboard"),
                shortcut: "↵",
            }],
            LocusItem::App { .. } => vec![
                LocusActionEntry {
                    id: LocusActionId::Primary,
                    label: lang.pick("앱 실행", "Launch Application"),
                    shortcut: "↵",
                },
                LocusActionEntry {
                    id: LocusActionId::CopyExec,
                    label: lang.pick("실행 명령 복사", "Copy Exec Command"),
                    shortcut: "^⇧C",
                },
            ],
            LocusItem::RecentDownloads | LocusItem::DownloadFile(_) | LocusItem::JobRun(_) => vec![LocusActionEntry {
                id: LocusActionId::Primary,
                label: item.primary_action_label(lang),
                shortcut: "↵",
            }],
            LocusItem::Command(_) => vec![LocusActionEntry {
                id: LocusActionId::Primary,
                label: lang.pick("명령 실행", "Run Command"),
                shortcut: "↵",
            }],
            LocusItem::GuideHotkey(_) => vec![LocusActionEntry {
                id: LocusActionId::Primary,
                label: lang.pick("단축키 복사", "Copy Shortcut"),
                shortcut: "↵",
            }],
        }
    }

    pub fn open_create_space_form(&mut self, prefill_name: &str) {
        let mut name = rice_input::InputBuffer::new();
        name.text = prefill_name.trim().to_string();
        name.cursor = name.text.len();
        self.action_panel = ActionPanelMode::CreateSpace {
            name: Box::new(name),
            intent: Box::default(),
            focus_intent: false,
        };
    }

    pub fn toggle_scope(&mut self) {
        self.scope = match &self.scope {
            LocusScope::All => LocusScope::ActiveSpace,
            LocusScope::ActiveSpace | LocusScope::Space(_) => LocusScope::All,
        };
        self.selected = 0;
        self.scroll = 0;
    }

    /// Stable 1-based MangoWC tag (`1..=9`) assigned to a Space ordered by `id`.
    pub fn tag_for_space(&self, space_name: &str) -> Option<usize> {
        let mut ordered: Vec<&LocusSpace> = self.spaces.iter().collect();
        ordered.sort_by_key(|s| s.id);
        ordered
            .iter()
            .take(9)
            .position(|s| s.name.eq_ignore_ascii_case(space_name))
            .map(|idx| idx + 1)
    }

    /// Resolves the Space bound to a 1-based MangoWC tag (`1..=9`), ordered by `id`.
    pub fn space_for_tag(&self, tag_1_based: usize) -> Option<&LocusSpace> {
        if tag_1_based == 0 || tag_1_based > 9 {
            return None;
        }
        let mut ordered: Vec<&LocusSpace> = self.spaces.iter().collect();
        ordered.sort_by_key(|s| s.id);
        ordered.get(tag_1_based - 1).copied()
    }
}

pub fn command_def(id: LocusCommandId) -> &'static LocusCommandDef {
    LOCUS_COMMANDS
        .iter()
        .find(|c| c.id == id)
        .expect("command id must exist in LOCUS_COMMANDS")
}

#[cfg(test)]
mod tests {
    #[test]
    fn recent_downloads_only_appear_at_root_and_keep_space_unchanged() {
        use crate::config::UiLanguage;
        let mut state = sample_state();
        let active_space = state.active_space.clone();
        let rows = |st: &LocusState| st.build_rows(UiLanguage::Ko, "", &[], &HashMap::new());
        let entry = LocusRow::Item(LocusItem::RecentDownloads);
        assert!(rows(&state).contains(&entry));
        assert!(!state.build_rows(UiLanguage::Ko, "한", &[], &HashMap::new()).contains(&entry));
        state.input.text = "ordinary".into();
        assert!(!rows(&state).contains(&entry));
        state.reset_on_open();
        let old = state.request_downloads();
        assert!(state.leave_downloads());
        let current = state.request_downloads();
        let files = vec![PathBuf::from("/fixture/verify.txt")];
        assert!(!state.finish_downloads(old, Ok(files.clone())));
        assert!(state.finish_downloads(current, Ok(files.clone())));
        assert_eq!(rows(&state), [LocusRow::Item(LocusItem::DownloadFile(files[0].clone()))]);
        assert_eq!(state.active_space, active_space);
        assert!(state.leave_downloads());
        assert!(rows(&state).contains(&entry));
    }

    #[test]
    fn managed_job_rows_filter_on_name_or_id_without_store_objects() {
        use crate::{config::UiLanguage, services::job_runs::RunState};
        let mut state = LocusState::new();
        let run = JobRun {
            id: "run-20261216T030405123456789-aB1cdE345678".into(),
            name: "render-fixture".into(),
            state: RunState::Finished,
        };
        state.job_runs = vec![run.clone()];
        let item = LocusRow::Item(LocusItem::JobRun(run));
        let rows = |st: &LocusState| st.build_rows(UiLanguage::Ko, "", &[], &HashMap::new());
        assert!(rows(&state).contains(&LocusRow::Section("작업 실행 기록".into())));
        assert!(rows(&state).contains(&item));
        for term in ["render", "aB1cdE"] {
            state.input.text = term.into();
            assert!(rows(&state).contains(&item));
        }
        state.input.text = "text only present in the log".into();
        assert!(!rows(&state).contains(&item));
        state.input.text.clear();
        state.scope = LocusScope::ActiveSpace;
        assert!(!rows(&state).contains(&item));
    }

    #[test]
    fn copy_shortcut_never_activates_flows() {
        let flow = LocusItem::Flow(serde_json::from_str(
            r#"{"name":"demo","space_name":"test","commands":["example"]}"#,
        ).unwrap());
        assert_eq!(LocusState::copy_action(&flow), None);
        let app = LocusItem::App { app_idx: 1, name: "a".into(), subtitle: String::new() };
        assert_eq!(LocusState::copy_action(&app), Some(LocusActionId::CopyExec));
    }

    use super::*;
    use std::collections::HashMap;

    fn sample_state() -> LocusState {
        let mut st = LocusState::new();
        st.store_online = true;
        st.active_space = "Dev".to_string();
        st.spaces = vec![
            LocusSpace {
                id: 1,
                name: "Inbox".to_string(),
                intent: "Default".to_string(),
                created_at: 1,
            },
            LocusSpace {
                id: 2,
                name: "Dev".to_string(),
                intent: "Rust & Wayland".to_string(),
                created_at: 2,
            },
        ];
        st.objects = vec![
            LocusObject {
                id: 10,
                title: "ADR-002-neuzot.md".to_string(),
                backing_path: "/home/han/docs/adr.md".to_string(),
                mime_type: "text/markdown".to_string(),
                tags: vec!["adr".to_string(), "no-fs".to_string()],
                spaces: vec!["Dev".to_string(), "Inbox".to_string()],
                last_used_at: 100,
            },
            LocusObject {
                id: 11,
                title: "invoice.pdf".to_string(),
                backing_path: "/home/han/docs/invoice.pdf".to_string(),
                mime_type: "application/pdf".to_string(),
                tags: vec!["finance".to_string()],
                spaces: vec!["Inbox".to_string()],
                last_used_at: 90,
            },
        ];
        st
    }

    #[test]
    fn unchanged_filter_keeps_selection_and_rejects_unrelated_results() {
        for prefix in ["", "=", "!"] {
            let mut st = sample_state();
            st.input.insert_text(&format!("{prefix}beta"));
            st.sync_query();
            st.selected = 2;
            st.scroll = 1;
            st.input.delete_forward();
            assert_eq!(st.sync_query(), None);
            assert_eq!((st.selected, st.scroll), (2, 1));
            assert_eq!(st.accepts_results("beta", None), prefix.is_empty());
            assert!(!st.accepts_results("beta", Some("Dev")));
        }
    }

    #[test]
    fn empty_query_refreshes_objects_when_scope_changes() {
        let mut st = sample_state();
        assert_eq!(st.sync_query(), Some((String::new(), None)));
        assert_eq!(st.sync_query(), None);
        st.toggle_scope();
        assert_eq!(st.sync_query(), Some((String::new(), Some("Dev".into()))));
        st.toggle_scope();
        assert_eq!(st.sync_query(), Some((String::new(), None)));
    }

    #[test]
    fn replacing_selected_query_refreshes_search_and_resets_navigation() {
        let mut st = sample_state();
        st.input.insert_text("=beta");
        st.input.cursor = 2;
        st.select_query();
        st.input.insert_text("한글");
        st.selected = 1;
        st.scroll = 1;
        assert_eq!(st.sync_query(), Some(("한글".into(), None)));
        assert_eq!((st.selected, st.scroll), (0, 0));
        assert_eq!(st.input.sel_anchor, None);
    }

    #[test]
    fn local_filter_resets_selection_but_form_edits_leave_search_intact() {
        let mut st = sample_state();
        st.input.insert_text("한글");
        assert_eq!(st.sync_query(), Some(("한글".into(), None)));
        st.selected = 2;
        st.scroll = 1;
        st.open_create_space_form("");
        assert_eq!(st.sync_query(), None);
        assert_eq!((st.selected, st.scroll), (2, 1));
        st.action_panel = ActionPanelMode::Closed;
        st.select_query();
        st.input.insert_text("!검색");
        assert_eq!(st.sync_query(), None);
        assert_eq!((st.selected, st.scroll), (0, 0));
    }

    #[test]
    fn prefix_parsing_works() {
        let st = LocusState::new();
        assert_eq!(st.parse_query("@dev"), (QueryPrefix::Spaces, "dev"));
        assert_eq!(st.parse_query("  >gc "), (QueryPrefix::Commands, "gc"));
        assert_eq!(st.parse_query("#adr"), (QueryPrefix::Tag, "adr"));
        assert_eq!(st.parse_query("firefox"), (QueryPrefix::None, "firefox"));
    }

    #[test]
    fn window_search_preserves_duplicate_titles_and_isolates_prefix() {
        let mut st = sample_state();
        for id in 1..=6 {
            st.windows.push(crate::mango_ipc::OpenWindow {
                id, app_id: "Firefox".into(), title: "Dev".into(),
                workspace: id as usize, is_visible: id == 1,
                ..Default::default()
            });
        }
        for (query, count) in [("firefox", 4), ("= DEV", 6), ("=T2", 1), ("=missing", 0)] {
            st.input.text = query.into();
            st.input.cursor = query.len();
            let rows = st.build_rows(crate::config::UiLanguage::Ko, "", &[], &HashMap::new());
            let items = LocusState::selectable_items(&rows);
            let ids: Vec<_> = items.iter().filter_map(|(_, item)| match item {
                LocusItem::Window(w) => Some(w.id),
                _ => None,
            }).collect();
            assert_eq!(ids.len(), count);
            if query.starts_with('=') { assert_eq!(ids.len(), items.len()); }
            if query == "=T2" { assert_eq!(ids, vec![2]); }
        }
    }

    #[test]
    fn empty_query_shows_active_space_first_and_objects() {
        let st = sample_state();
        let rows = st.build_rows(crate::config::UiLanguage::Ko, "", &[], &HashMap::new());
        let items = LocusState::selectable_items(&rows);
        assert!(matches!(items[0].1, LocusItem::Space(sp) if sp.name == "Dev"));
        assert!(
            items
                .iter()
                .any(|(_, it)| matches!(it, LocusItem::Object(o) if o.id == 10))
        );
        assert!(
            items
                .iter()
                .any(|(_, it)| matches!(it, LocusItem::Command(LocusCommandId::CreateSpace)))
        );
    }

    #[test]
    fn space_scope_filters_objects() {
        let mut st = sample_state();
        st.scope = LocusScope::ActiveSpace; // "Dev"
        let rows = st.build_rows(crate::config::UiLanguage::Ko, "", &[], &HashMap::new());
        let objs: Vec<i64> = LocusState::selectable_items(&rows)
            .into_iter()
            .filter_map(|(_, it)| match it {
                LocusItem::Object(o) => Some(o.id),
                _ => None,
            })
            .collect();
        assert_eq!(objs, vec![10]);
    }

    #[test]
    fn tag_prefix_filters_by_tag_only() {
        let mut st = sample_state();
        st.input.text = "#fin".to_string();
        let rows = st.build_rows(crate::config::UiLanguage::Ko, "", &[], &HashMap::new());
        let items = LocusState::selectable_items(&rows);
        assert_eq!(items.len(), 1);
        assert!(matches!(items[0].1, LocusItem::Object(o) if o.id == 11));
    }

    #[test]
    fn selection_wraps_cleanly() {
        let mut st = sample_state();
        st.move_selection(-1, 5);
        assert_eq!(st.selected, 4);
        st.move_selection(1, 5);
        assert_eq!(st.selected, 0);
    }

    #[test]
    fn space_and_mango_tag_mapping_is_stable_by_id() {
        let st = sample_state();
        assert_eq!(st.tag_for_space("Inbox"), Some(1));
        assert_eq!(st.tag_for_space("Dev"), Some(2));
        assert_eq!(st.tag_for_space("Missing"), None);
        assert_eq!(st.space_for_tag(1).map(|s| s.name.as_str()), Some("Inbox"));
        assert_eq!(st.space_for_tag(2).map(|s| s.name.as_str()), Some("Dev"));
        assert_eq!(st.space_for_tag(0), None);
        assert_eq!(st.space_for_tag(9), None);
    }

    #[test]
    fn drawer_width_help_updates_only_the_obsolete_default() {
        use crate::config::UiLanguage::{En, Ko};
        let raw = r#"{"bindings":[
            {"key":"a","action":"spawn neuzot-drawer ipc smart-width-cycle","desc":"타일/드로어 너비 프리셋 순환"},
            {"key":"b","action":"spawn neuzot-drawer ipc smart-width-cycle","desc":"내 단축키"},
            {"key":"Up","action":"resize-focused height 50"}
        ]}"#;
        let ko = parse_keybinds_json_hotkeys(raw, Ko);
        let en = parse_keybinds_json_hotkeys(raw, En);
        assert_eq!(ko[0].desc, "드로어 너비 순환");
        assert_eq!(en[0].desc, "Cycle drawer width");
        assert_eq!(ko[1].desc, "내 단축키");
        assert_eq!(en[1].desc, ko[1].desc);
        assert_eq!(en[2].category, "Window");
        assert_eq!(ko[2].category, "창");
    }

    #[test]
    fn parses_keybinds_json_hotkeys_with_optional_metadata() {
        let raw = r#"{
          "bindings": [
            { "mods": ["super"], "key": "space", "action": "spawn neuzot-drawer ipc locus toggle", "category": "Apps", "desc": "Omni-Locus 토글" },
            { "mods": ["super", "shift"], "key": "1", "action": "move-ws 1" }
          ]
        }"#;
        let items = parse_keybinds_json_hotkeys(raw, crate::config::UiLanguage::En);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].keys, "Super + Space");
        assert_eq!(items[0].category, "Apps");
        assert_eq!(items[0].desc, "Omni-Locus 토글");
        assert_eq!(items[1].keys, "Super + Shift + 1");
        assert_eq!(items[1].category, "Workspace");
        assert_eq!(items[1].desc, "Move window to workspace 1");
        let ko = parse_keybinds_json_hotkeys(raw, crate::config::UiLanguage::Ko);
        assert_eq!(ko[0].desc, items[0].desc);
        assert_eq!(ko[1].keys, items[1].keys);
        assert_eq!(ko[1].desc, "창 이동 · 작업 공간 1");
    }
}
