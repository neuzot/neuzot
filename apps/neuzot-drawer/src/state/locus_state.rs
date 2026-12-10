//! Pure domain state and query/filtering logic for the Raycast-inspired
//! Omni-Locus & Spaces floating palette (`SurfaceMode::Locus`).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::apps::{AppEntry, AppId, FrecencyEntry};
use crate::services::clipboard_store::{ClipEntry, SnippetEntry};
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
    OpenCheatsheet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocusCommandDef {
    pub id: LocusCommandId,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub keywords: &'static str,
}

pub const LOCUS_COMMANDS: [LocusCommandDef; 8] = [
    LocusCommandDef {
        id: LocusCommandId::CreateSpace,
        title: "Create New Space...",
        subtitle: "Add an intent-based workspace in neuzot-store",
        keywords: "new space create workspace",
    },
    LocusCommandDef {
        id: LocusCommandId::OpenControlCenter,
        title: "Open Control Center",
        subtitle: "Audio (PipeWire) · Network · Bluetooth · Display",
        keywords: "control center audio sound volume pipewire network wifi bluetooth display monitor",
    },
    LocusCommandDef {
        id: LocusCommandId::OpenClipboard,
        title: "Clipboard History & Snippets",
        subtitle: "Search recent clipboard items and quick snippets (!)",
        keywords: "clipboard history paste copy snippet template",
    },
    LocusCommandDef {
        id: LocusCommandId::OpenShortcuts,
        title: "Shortcuts Guide (?)",
        subtitle: "Live shortcuts from ~/.config/neuzot/keybinds.json (?)",
        keywords: "shortcuts keys hotkeys guide mango vim 빔 단축키 가이드",
    },
    LocusCommandDef {
        id: LocusCommandId::GarbageCollect,
        title: "Garbage Collect Store",
        subtitle: "Remove stale objects whose backing files no longer exist",
        keywords: "gc clean store prune",
    },
    LocusCommandDef {
        id: LocusCommandId::ToggleTheme,
        title: "Toggle Theme",
        subtitle: "Cycle Liquid Glass Dark / Basic Dark / Light",
        keywords: "theme dark light appearance",
    },
    LocusCommandDef {
        id: LocusCommandId::OpenDrawer,
        title: "Open Side Drawer",
        subtitle: "Switch to AI · Translate · Apps · Term drawer",
        keywords: "drawer sidebar ai translate terminal",
    },
    LocusCommandDef {
        id: LocusCommandId::OpenCheatsheet,
        title: "Show Keybinds Cheatsheet",
        subtitle: "Display MangoWC & Neuzot keyboard shortcuts",
        keywords: "keys shortcuts cheatsheet help",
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
pub fn parse_mango_guide(md: &str) -> Vec<GuideHotkey> {
    let mut out = Vec::new();
    let mut category = "General".to_string();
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
                        format!("태그 {} 이동 (Corne 넘패드)", pair[1])
                    } else {
                        format!("레이아웃: {}", pair[1])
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

fn infer_keybind_category(action: &str) -> &'static str {
    let a = action.trim();
    if a.starts_with("ws ") || a.starts_with("move-ws ") {
        "Workspace"
    } else if a.starts_with("focus") {
        "Focus"
    } else if a.starts_with("toggle-") || a.starts_with("layout") || a == "close" {
        "Window"
    } else if a == "reload" || a == "quit" {
        "System"
    } else if a.starts_with("spawn") {
        "Apps & Commands"
    } else {
        "General"
    }
}

/// Parse `~/.config/neuzot/keybinds.json` into searchable shortcut rows.
pub fn parse_keybinds_json_hotkeys(raw: &str) -> Vec<GuideHotkey> {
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
                .unwrap_or_else(|| infer_keybind_category(&b.action))
                .to_string();
            let desc = b
                .desc
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| b.action.trim())
                .to_string();
            GuideHotkey {
                keys,
                category,
                desc,
            }
        })
        .collect()
}

pub fn load_mango_guide_hotkeys() -> Vec<GuideHotkey> {
    let home = std::env::var("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from("/home/han"));

    let keybinds_json = home.join(".config/neuzot/keybinds.json");
    if let Ok(raw) = std::fs::read_to_string(&keybinds_json) {
        let items = parse_keybinds_json_hotkeys(&raw);
        if !items.is_empty() {
            return items;
        }
    }

    let primary = home.join(".config/neuzot/KEYMAP.md");
    let path = if primary.exists() {
        primary
    } else {
        home.join(".config/mango/MANGO_GUIDE.md")
    };
    std::fs::read_to_string(path)
        .map(|md| parse_mango_guide(&md))
        .unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocusItem {
    Space(LocusSpace),
    Flow(LocusFlow),
    ClipEntry(ClipEntry),
    Snippet(SnippetEntry),
    Object(LocusObject),
    App {
        app_idx: usize,
        name: String,
        subtitle: String,
    },
    Command(LocusCommandId),
    GuideHotkey(GuideHotkey),
}

impl LocusItem {
    pub fn primary_action_label(&self) -> &'static str {
        match self {
            Self::Space(_) => "Switch Space",
            Self::Flow(_) => "Activate Flow",
            Self::ClipEntry(_) => "Copy",
            Self::Snippet(_) => "Copy Snippet",
            Self::Object(_) => "Open",
            Self::App { .. } => "Launch",
            Self::Command(_) => "Run",
            Self::GuideHotkey(_) => "Copy Key",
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
        name: rice_input::InputBuffer,
        intent: rice_input::InputBuffer,
        focus_intent: bool,
    },
}

pub struct LocusState {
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
    pub guide_hotkeys: Vec<GuideHotkey>,
    pub selected: usize,
    pub scroll: usize,
    pub inspector_open: bool,
    pub action_panel: ActionPanelMode,
    pub status_flash: Option<(String, Instant)>,
    pub last_queried: String,
}

impl Default for LocusState {
    fn default() -> Self {
        Self::new()
    }
}

impl LocusState {
    pub fn new() -> Self {
        Self {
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
            guide_hotkeys: Vec::new(),
            selected: 0,
            scroll: 0,
            inspector_open: false,
            action_panel: ActionPanelMode::Closed,
            status_flash: None,
            last_queried: String::new(),
        }
    }

    pub fn reset_on_open(&mut self) {
        self.input.text.clear();
        self.input.cursor = 0;
        self.input.sel_anchor = None;
        self.selected = 0;
        self.scroll = 0;
        self.action_panel = ActionPanelMode::Closed;
        self.last_queried.clear();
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
        if let Some(rest) = trimmed.strip_prefix('@') {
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

    pub fn build_rows(
        &self,
        ime_preedit: &str,
        all_apps: &[AppEntry],
        frecency: &HashMap<AppId, FrecencyEntry>,
    ) -> Vec<LocusRow> {
        let full_query = if ime_preedit.is_empty() {
            self.input.text.clone()
        } else {
            rice_input::format_input_text(&self.input.text, self.input.cursor, ime_preedit).0
        };
        let (prefix, term) = self.parse_query(&full_query);
        let term_lower = term.to_ascii_lowercase();
        let mut rows = Vec::new();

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
                rows.push(LocusRow::Section("Spaces".to_string()));
                for sp in matched_spaces.into_iter().take(cap) {
                    rows.push(LocusRow::Item(LocusItem::Space(sp.clone())));
                }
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
                rows.push(LocusRow::Section("Flows".to_string()));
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
                rows.push(LocusRow::Section("Clipboard History".to_string()));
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
                rows.push(LocusRow::Section("Snippets".to_string()));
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
                    if let Some(sp) = self.scope.filter_space(&self.active_space) {
                        if !obj.spaces.iter().any(|s| s.eq_ignore_ascii_case(sp)) {
                            return false;
                        }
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
                    "Tagged Objects".to_string()
                } else {
                    "Objects".to_string()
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
                    "Suggestions".to_string()
                } else {
                    "Applications".to_string()
                }));
                for (app_idx, app, _) in apps.into_iter().take(cap) {
                    let subtitle = if !app.comment.is_empty() {
                        app.comment.clone()
                    } else if !app.generic_name.is_empty() {
                        app.generic_name.clone()
                    } else {
                        "Application".to_string()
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
                            || c.subtitle.to_ascii_lowercase().contains(&term_lower)
                            || c.keywords.contains(&term_lower)
                    } else if term_lower.is_empty() {
                        // Show Create Space on empty query as a subtle discovery affordance
                        c.id == LocusCommandId::CreateSpace
                    } else {
                        c.title.to_ascii_lowercase().contains(&term_lower)
                            || c.keywords.contains(&term_lower)
                    }
                })
                .collect();
            if !cmds.is_empty() {
                rows.push(LocusRow::Section("Commands".to_string()));
                for c in cmds {
                    rows.push(LocusRow::Item(LocusItem::Command(c.id)));
                }
            }
        }

        // 5. SHORTCUTS GUIDE section (`?` prefix loads live from ~/.config/neuzot/KEYMAP.md)
        if prefix == QueryPrefix::Shortcuts || (!term_lower.is_empty() && prefix == QueryPrefix::None)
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
                    rows.push(LocusRow::Section("Shortcuts".to_string()));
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

    pub fn actions_for_item(item: &LocusItem) -> Vec<LocusActionEntry> {
        match item {
            LocusItem::Object(_) => vec![
                LocusActionEntry {
                    id: LocusActionId::Primary,
                    label: "Open Object",
                    shortcut: "↵",
                },
                LocusActionEntry {
                    id: LocusActionId::MirrorToSpace,
                    label: "Mirror to Space...",
                    shortcut: "^M",
                },
                LocusActionEntry {
                    id: LocusActionId::CopyPath,
                    label: "Copy Backing Path",
                    shortcut: "^⇧C",
                },
                LocusActionEntry {
                    id: LocusActionId::OpenInTerminal,
                    label: "Open Parent in Terminal",
                    shortcut: "^T",
                },
            ],
            LocusItem::Space(_) => vec![
                LocusActionEntry {
                    id: LocusActionId::Primary,
                    label: "Switch Active Space",
                    shortcut: "↵",
                },
                LocusActionEntry {
                    id: LocusActionId::BrowseSpace,
                    label: "Browse Objects in Space",
                    shortcut: "Tab",
                },
                LocusActionEntry {
                    id: LocusActionId::CreateSpace,
                    label: "Create New Space...",
                    shortcut: "^N",
                },
            ],
            LocusItem::Flow(_) => vec![LocusActionEntry {
                id: LocusActionId::Primary,
                label: "Activate Flow (Space + Commands)",
                shortcut: "↵",
            }],
            LocusItem::ClipEntry(_) => vec![LocusActionEntry {
                id: LocusActionId::Primary,
                label: "Copy to Clipboard",
                shortcut: "↵",
            }],
            LocusItem::Snippet(_) => vec![LocusActionEntry {
                id: LocusActionId::Primary,
                label: "Copy Snippet to Clipboard",
                shortcut: "↵",
            }],
            LocusItem::App { .. } => vec![
                LocusActionEntry {
                    id: LocusActionId::Primary,
                    label: "Launch Application",
                    shortcut: "↵",
                },
                LocusActionEntry {
                    id: LocusActionId::CopyExec,
                    label: "Copy Exec Command",
                    shortcut: "^⇧C",
                },
            ],
            LocusItem::Command(_) => vec![LocusActionEntry {
                id: LocusActionId::Primary,
                label: "Run Command",
                shortcut: "↵",
            }],
            LocusItem::GuideHotkey(_) => vec![LocusActionEntry {
                id: LocusActionId::Primary,
                label: "Copy Shortcut",
                shortcut: "↵",
            }],
        }
    }

    pub fn open_create_space_form(&mut self, prefill_name: &str) {
        let mut name = rice_input::InputBuffer::new();
        name.text = prefill_name.trim().to_string();
        name.cursor = name.text.len();
        self.action_panel = ActionPanelMode::CreateSpace {
            name,
            intent: rice_input::InputBuffer::new(),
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
    fn prefix_parsing_works() {
        let st = LocusState::new();
        assert_eq!(st.parse_query("@dev"), (QueryPrefix::Spaces, "dev"));
        assert_eq!(st.parse_query("  >gc "), (QueryPrefix::Commands, "gc"));
        assert_eq!(st.parse_query("#adr"), (QueryPrefix::Tag, "adr"));
        assert_eq!(st.parse_query("firefox"), (QueryPrefix::None, "firefox"));
    }

    #[test]
    fn empty_query_shows_active_space_first_and_objects() {
        let st = sample_state();
        let rows = st.build_rows("", &[], &HashMap::new());
        let items = LocusState::selectable_items(&rows);
        assert!(matches!(items[0].1, LocusItem::Space(sp) if sp.name == "Dev"));
        assert!(items.iter().any(|(_, it)| matches!(it, LocusItem::Object(o) if o.id == 10)));
        assert!(items.iter().any(|(_, it)| matches!(it, LocusItem::Command(LocusCommandId::CreateSpace))));
    }

    #[test]
    fn space_scope_filters_objects() {
        let mut st = sample_state();
        st.scope = LocusScope::ActiveSpace; // "Dev"
        let rows = st.build_rows("", &[], &HashMap::new());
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
        let rows = st.build_rows("", &[], &HashMap::new());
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
    fn parses_keybinds_json_hotkeys_with_optional_metadata() {
        let raw = r#"{
          "bindings": [
            { "mods": ["super"], "key": "space", "action": "spawn neuzot-drawer ipc locus toggle", "category": "Apps", "desc": "Omni-Locus 토글" },
            { "mods": ["super", "shift"], "key": "1", "action": "move-ws 1" }
          ]
        }"#;
        let items = parse_keybinds_json_hotkeys(raw);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].keys, "Super + Space");
        assert_eq!(items[0].category, "Apps");
        assert_eq!(items[0].desc, "Omni-Locus 토글");
        assert_eq!(items[1].keys, "Super + Shift + 1");
        assert_eq!(items[1].category, "Workspace");
        assert_eq!(items[1].desc, "move-ws 1");
    }
}
