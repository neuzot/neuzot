use crate::ipc::IpcCommand;
use crate::theme::Theme;
use neuzot_translate_popup::settings::{POPUP_HEIGHT, POPUP_WIDTH, PopupTranslateConfig};
use neuzot_shell_common::{
    services::{ai_backend::{execution::Report, policy::Selection}, translate_provider::TranslateRequest},
    translate_state::routing::Plan,
};
use neuzot_ui::UiLanguage;
use neuzot_ui::glass::{CapsuleInstance, GlassRenderer, TextAlign, TextItem};
use smithay_client_toolkit::reexports::calloop::channel::Sender as CalloopSender;
use smithay_client_toolkit::reexports::client::protocol::wl_surface::WlSurface;
use smithay_client_toolkit::reexports::client::{Connection, Proxy};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerSurface, LayerSurfaceConfigure,
};
use std::ffi::c_void;
use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[derive(Clone, Copy)]
struct ChromeMetrics {
    zoom: f32,
    extra_height: u32,
}

impl ChromeMetrics {
    fn for_popup(large: bool, width: f32) -> Self {
        // At narrow widths favor fitting the existing actions over scaling them.
        let zoom = if large { (width / 580.0).clamp(1.0, 1.45) } else { 1.0 };
        Self { zoom, extra_height: (148.0 * (zoom - 1.0)).ceil() as u32 }
    }
}

pub const WIKI_PRESET_TAGS: [&str; 6] = ["OS/Linux", "Rust", "Wayland", "AI/ML", "Net/Sec", "경제"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupHitAction {
    Confirm(bool),
    Cancel,
    Retry,
    Details,
    ToggleTag(usize),
    FocusContextInput,
    SaveMyDic,
    OpenWikiLink(usize),
}

pub fn mydic_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join("Documents").join("MyDic")
}

pub fn sanitize_dic_filename(term: &str) -> String {
    let cleaned: String = term
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' || (c as u32) >= 0xAC00 {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        "untitled".to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn mydic_entry_path(term: &str) -> PathBuf {
    mydic_dir().join(format!("{}.md", sanitize_dic_filename(term)))
}

/// Formats a highlighted term as a Zettelkasten wikilink (`[[name]]` or `[[file|label]]`).
pub fn format_wikilink(term: &str) -> String {
    let label = term.trim();
    let target = sanitize_dic_filename(label);
    if target == label {
        format!("[[{target}]]")
    } else {
        format!("[[{target}|{label}]]")
    }
}

fn parse_highlight_label(raw: &str) -> String {
    let s = raw.trim().trim_matches('=').trim();
    if let Some(inner) = s.strip_prefix("[[").and_then(|v| v.strip_suffix("]]")) {
        if let Some((_, label)) = inner.split_once('|') {
            return label.trim().to_string();
        }
        return inner.trim().to_string();
    }
    s.to_string()
}

pub fn load_mydic_entry(term: &str) -> Option<(String, Vec<String>)> {
    let path = mydic_entry_path(term);
    let raw = std::fs::read_to_string(&path).ok()?;
    let mut highlights = Vec::new();
    let mut summary_lines = Vec::new();
    let mut section = "";
    for line in raw.lines() {
        let t = line.trim();
        if let Some(hdr) = t.strip_prefix("## ") {
            section = hdr.trim();
            continue;
        }
        match section {
            "Summary" => summary_lines.push(line),
            "Highlights" | "Links & Highlights" => {
                if let Some(rest) = t.strip_prefix("- ") {
                    let label = parse_highlight_label(rest);
                    if !label.is_empty() && !highlights.contains(&label) {
                        highlights.push(label);
                    }
                }
            }
            _ => {}
        }
    }
    // Strip ==[[target|label]]== / ==[[label]]== back to readable plain text for popup display
    let mut summary = summary_lines.join("\n").trim().to_string();
    for hl in &highlights {
        let wl = format!("=={}==", format_wikilink(hl));
        summary = summary.replace(&wl, hl);
        summary = summary.replace(&format!("=={hl}=="), hl);
    }
    Some((summary, highlights))
}

pub fn load_mydic_meta(term: &str) -> (bool, Vec<String>) {
    match load_mydic_entry(term) {
        Some((_, hl)) => (true, hl),
        None => (false, Vec::new()),
    }
}

fn append_backlink_if_exists(target_term: &str, from_term: &str) {
    let target_path = mydic_entry_path(target_term);
    let from_path = mydic_entry_path(from_term);
    if target_path == from_path || !target_path.exists() {
        return;
    }
    let Ok(mut content) = std::fs::read_to_string(&target_path) else {
        return;
    };
    let link_line = format!("- {}", format_wikilink(from_term));
    if content.contains(&link_line) {
        return;
    }
    if content.contains("\n## Backlinks\n") || content.ends_with("\n## Backlinks") {
        if !content.ends_with('\n') {
            content.push('\n');
        }
        content.push_str(&format!("{link_line}\n"));
    } else {
        if !content.ends_with('\n') {
            content.push('\n');
        }
        content.push_str(&format!("\n## Backlinks\n{link_line}\n"));
    }
    let _ = std::fs::write(&target_path, content);
}

#[derive(Clone, Copy)]
struct PopupAnchor {
    cursor: (i32, i32),
    monitor: (i32, i32, i32, i32),
}

impl PopupAnchor {
    fn current() -> Option<Self> {
        let (x, y, name) = crate::comp_ipc::query_cursor_pos()?;
        let monitor = crate::comp_ipc::find_monitor_rect(x, y, name.as_deref())?;
        Some(Self { cursor: (x, y), monitor })
    }

    fn place(self, w: u32, h: u32) -> (i32, i32, [i32; 4]) {
        let (mx, my, mw, mh) = self.monitor;
        let axis = |pos: i32, extent: i32, size: i32| {
            let limit = (extent - size - 12).max(0);
            let start = 12.min(limit);
            let after = pos + 18;
            let before = pos - size - 18;
            if after <= limit { after.max(start) }
            else if before >= start { before }
            else if pos < extent / 2 { limit } else { start }
        };
        let left = axis(self.cursor.0 - mx, mw, w as i32);
        let top = axis(self.cursor.1 - my, mh, h as i32);
        let (x, y) = (mx + left, my + top);
        (left, top, [x, y, x + w as i32, y + h as i32])
    }
}

pub struct TranslatePopup {
    // Drop GPU renderer/surface before wl_surface (layer_surface)
    pub renderer: Option<GlassRenderer>,
    pub layer_surface: Option<LayerSurface>,
    pub configured: bool,
    pub pending_close: bool,
    pub width: u32,
    pub height: u32,
    pub min_width: u32,
    pub min_height: u32,
    pub dirty: bool,
    pub source: String,
    pub result: String,
    pub error: String,
    pub mode: String,
    pub target_lang: String,
    pub running: bool,
    pub pending: Option<Box<Plan>>,
    pub waiting_catalog: Option<TranslateRequest>,
    pub run: Option<(Selection, Report)>,
    pub details: bool,
    pub gen_id: u64,
    anchor: Option<PopupAnchor>,
    watch_rect: Arc<std::sync::Mutex<[i32; 4]>>,
    pub scroll: f32,
    pub max_scroll: f32,
    pub language: UiLanguage,
    pub origin: &'static str,
    pub(super) cache: crate::cache::TranslationCache,
    pub(super) browser_context: Option<Box<neuzot_shell_common::services::translate_provider::BrowserContext>>,
    pub(super) source_target: Option<crate::DialTarget>,
    pub lookup_cancelled: Arc<AtomicBool>,
    pub pid: Arc<std::sync::atomic::AtomicU32>,
    pub tone: String,
    pub alt_mode: bool,
    pub font_size: f32,
    large_chrome: bool,
    pub watch_active: Arc<AtomicBool>,
    // LLM Wiki interactive state (selection, context tags/input, MyDic highlight)
    pub res_box: [f32; 4],
    pub hitboxes: Vec<(f32, f32, f32, f32, PopupHitAction)>,
    pub sel: Option<(usize, usize)>,
    pub selecting: bool,
    pub wiki_tags: Vec<usize>,
    pub context_input: String,
    pub context_editing: bool,
    pub saved_in_mydic: bool,
    pub highlights: Vec<String>,
}

impl TranslatePopup {
    pub fn new() -> Self {
        Self {
            renderer: None,
            layer_surface: None,
            configured: false,
            pending_close: false,
            width: POPUP_WIDTH,
            height: POPUP_HEIGHT,
            min_width: POPUP_WIDTH,
            min_height: POPUP_HEIGHT,
            dirty: false,
            source: String::new(),
            result: String::new(),
            error: String::new(),
            mode: "fast".to_string(),
            target_lang: "ko".to_string(),
            running: false,
            pending: None,
            waiting_catalog: None,
            run: None,
            details: false,
            gen_id: 1_000_000,
            anchor: None,
            watch_rect: Arc::default(),
            scroll: 0.0,
            max_scroll: 0.0,
            language: UiLanguage::current(),
            origin: "번역",
            cache: Default::default(),
            browser_context: None,
            source_target: None,
            lookup_cancelled: Arc::new(AtomicBool::new(false)),
            pid: Arc::new(std::sync::atomic::AtomicU32::new(0)),
            tone: "default".to_string(),
            alt_mode: false,
            font_size: 26.0,
            large_chrome: false,
            watch_active: Arc::new(AtomicBool::new(false)),
            res_box: [0.0; 4],
            hitboxes: Vec::new(),
            sel: None,
            selecting: false,
            wiki_tags: Vec::new(),
            context_input: String::new(),
            context_editing: false,
            saved_in_mydic: false,
            highlights: Vec::new(),
        }
    }

    pub fn ready_to_copy(&self) -> bool {
        !self.running
            && self.pending.is_none()
            && !self.details
            && self.error.is_empty()
            && !self.result.trim().is_empty()
    }

    pub fn is_wiki(&self) -> bool {
        self.mode == "wiki" && self.pending.is_none() && !self.details && self.error.is_empty()
    }

    pub fn presentation(&self) -> String {
        let lang = self.language;
        if self.details
            && let Some((route, report)) = &self.run
        {
            return report.details(route, lang);
        }
        if let Some(plan) = &self.pending {
            return plan.explanation(lang);
        }
        if !self.error.is_empty() {
            let partial = if self.result.is_empty() {
                String::new()
            } else {
                format!(
                    "{}\n{}\n",
                    self.result.trim(),
                    lang.pick("[미완료]", "[Incomplete]")
                )
            };
            return format!(
                "{partial}{} · {}",
                lang.pick("번역 실패", "Translation failed"),
                self.error
            );
        }
        if self.running && self.result.trim().is_empty() {
            if self.waiting_catalog.is_some() {
                return lang.pick("모델 목록 조회 중…", "Loading models…").into();
            }
            return if self.is_wiki() {
                lang.pick("용어·개념 정리 중…", "Explaining terms…")
            } else {
                lang.pick("번역 중…", "Translating…")
            }
            .into();
        }
        self.result.trim().to_string()
    }

    pub fn composed_wiki_context(&self) -> String {
        let mut parts: Vec<String> = self
            .wiki_tags
            .iter()
            .filter_map(|&idx| WIKI_PRESET_TAGS.get(idx).map(|s| (*s).to_string()))
            .collect();
        let custom = self.context_input.trim();
        if !custom.is_empty() {
            parts.push(custom.to_string());
        }
        parts.join(", ")
    }

    pub fn toggle_wiki_tag(&mut self, idx: usize) {
        if let Some(pos) = self.wiki_tags.iter().position(|&x| x == idx) {
            self.wiki_tags.remove(pos);
        } else if idx < WIKI_PRESET_TAGS.len() {
            self.wiki_tags.push(idx);
        }
        self.dirty = true;
    }

    pub fn selected_text(&self) -> Option<String> {
        let (a, b) = self.sel?;
        if a == b {
            return None;
        }
        let body = self.result.trim();
        let s = rice_input::clamp_cursor(body, a.min(b));
        let e = rice_input::clamp_cursor(body, a.max(b));
        if s < e {
            Some(body[s..e].to_string())
        } else {
            None
        }
    }

    pub fn add_selection_highlight(&mut self) -> bool {
        if let Some(sel) = self.selected_text() {
            let trimmed = sel.trim().to_string();
            if !trimmed.is_empty() && !self.highlights.contains(&trimmed) {
                self.highlights.push(trimmed);
                self.dirty = true;
                return true;
            }
        }
        false
    }

    pub fn save_to_mydic(&mut self) -> Result<PathBuf, String> {
        let _ = self.add_selection_highlight();
        let dir = mydic_dir();
        std::fs::create_dir_all(&dir).map_err(|e| format!("MyDic dir error: {e}"))?;
        let path = mydic_entry_path(&self.source);
        let ctx = self.composed_wiki_context();
        let mut body = self.result.trim().to_string();
        for hl in &self.highlights {
            let linked = format!("=={}==", format_wikilink(hl));
            if !body.contains(&linked) && body.contains(hl.as_str()) {
                body = body.replacen(hl.as_str(), &linked, 1);
            }
        }
        let mut md = format!("# {}\n\n", self.source.trim());
        if !ctx.is_empty() {
            md.push_str(&format!("- Tags: {ctx}\n"));
        }
        md.push_str(&format!(
            "- Mode: LLM Wiki ({})\n\n## Summary\n\n{body}\n",
            self.tone
        ));
        if !self.highlights.is_empty() {
            md.push_str("\n## Links & Highlights\n");
            for hl in &self.highlights {
                md.push_str(&format!("- =={}==\n", format_wikilink(hl)));
            }
        }
        std::fs::write(&path, md).map_err(|e| format!("MyDic write error: {e}"))?;
        // 기존 MyDic 파일과 상호 백링크 자동 연결 (Zettelkasten)
        for hl in &self.highlights {
            append_backlink_if_exists(hl, &self.source);
        }
        self.saved_in_mydic = true;
        self.dirty = true;
        Ok(path)
    }

    pub fn load_saved_note_into_popup(&mut self, term: &str, conn: &Connection) -> bool {
        let Some((summary, highlights)) = load_mydic_entry(term) else {
            return false;
        };
        if summary.is_empty() {
            return false;
        }
        crate::services::process::kill_pid(&self.pid);
        self.running = false;
        self.source_target = None;
        self.source = term.trim().to_string();
        self.invalidate_request();
        self.origin = "내 사전";
        self.browser_context = None;
        self.scroll = 0.0;
        self.result = summary;
        self.error.clear();
        self.sel = None;
        self.selecting = false;
        self.context_editing = false;
        self.saved_in_mydic = true;
        self.highlights = highlights;
        self.fit_to_content(conn);
        self.dirty = true;
        true
    }

    pub fn is_open(&self) -> bool {
        self.layer_surface.is_some() && !self.pending_close
    }

    /// Schedules teardown after the current Wayland event dispatch finishes,
    /// avoiding wl_surface destruction mid-callback inside libwayland-client.
    pub fn request_close(&mut self) {
        self.source_target = None;
        self.invalidate_request();
        self.watch_active.store(false, Ordering::SeqCst);
        self.running = false;
        self.dirty = false;
        if self.layer_surface.is_some() {
            self.pending_close = true;
        }
    }

    pub fn matches_surface(&self, wl_surface: &WlSurface) -> bool {
        self.layer_surface
            .as_ref()
            .is_some_and(|l| l.wl_surface().id() == wl_surface.id())
    }

    fn spawn_outside_click_watcher(&mut self, ipc_tx: CalloopSender<IpcCommand>) {
        // Nested tests must never observe input devices from the host session.
        if std::env::var_os("NEUZOT_TEST_CHILD").is_some() {
            return;
        }
        let bounds = self.watch_rect.clone();
        self.watch_active.store(false, Ordering::SeqCst);
        let flag = Arc::new(AtomicBool::new(true));
        self.watch_active = Arc::clone(&flag);

        std::thread::spawn(move || {
            #[repr(C)]
            #[derive(Clone, Copy)]
            struct InputEvent {
                tv_sec: isize,
                tv_usec: isize,
                type_: u16,
                code: u16,
                value: i32,
            }

            let mut files = Vec::new();
            if let Ok(entries) = std::fs::read_dir("/dev/input") {
                for ent in entries.flatten() {
                    let name = ent.file_name();
                    let s = name.to_string_lossy();
                    if s.starts_with("event")
                        && let Ok(f) = OpenOptions::new()
                            .read(true)
                            .custom_flags(0o4000) // O_NONBLOCK
                            .open(ent.path())
                    {
                        files.push(f);
                    }
                }
            }
            if files.is_empty() {
                return;
            }
            // Drain any stale buffered events before watching
            let mut drain_buf = [0u8; 24 * 16];
            for f in &mut files {
                while let Ok(n) = f.read(&mut drain_buf) {
                    if n == 0 {
                        break;
                    }
                }
            }

            let mut buf = [0u8; 24];
            while flag.load(Ordering::SeqCst) {
                let mut clicked = false;
                for f in &mut files {
                    while let Ok(n) = f.read(&mut buf) {
                        if n < 24 {
                            break;
                        }
                        let ev: InputEvent =
                            unsafe { std::ptr::read_unaligned(buf.as_ptr() as *const InputEvent) };
                        // EV_KEY (1), value == 1 (press), BTN_LEFT/RIGHT/MIDDLE (0x110..=0x112)
                        if ev.type_ == 1 && ev.value == 1 && (0x110..=0x112).contains(&ev.code) {
                            clicked = true;
                        }
                    }
                }
                if clicked && let Some((cx, cy, _)) = crate::comp_ipc::query_cursor_pos() {
                    let Ok(global_rect) = bounds.lock() else { return; };
                    let inside = cx >= global_rect[0]
                        && cx <= global_rect[2]
                        && cy >= global_rect[1]
                        && cy <= global_rect[3];
                    if !inside && flag.load(Ordering::SeqCst) {
                        flag.store(false, Ordering::SeqCst);
                        let _ = ipc_tx.send(IpcCommand::TranslatePopupClose);
                        return;
                    }
                }
                std::thread::sleep(Duration::from_millis(15));
            }
        });
    }

    fn estimate_line_width(line: &str, font_size: f32) -> f32 {
        line.chars()
            .map(|ch| {
                if (ch as u32) > 0x7F {
                    font_size * 1.02
                } else {
                    font_size * 0.58
                }
            })
            .sum()
    }

    /// Computes `(width, height)` fitted to current content:
    /// - Width fits content tightly up to user-configured `max_width` (`self.min_width` field holds max_width).
    /// - Height expands freely to fit all wrapped lines so translations are never clipped.
    pub fn compute_content_size(&self) -> (u32, u32) {
        let max_w = self.min_width.clamp(420, 1400);
        let min_w = 340_u32.min(max_w);
        let pad = 18.0_f32;

        let mut active_text = self.presentation();
        if active_text.is_empty() {
            active_text = self.source.trim().into();
        }

        let res_max_line_w = active_text
            .lines()
            .map(|l| Self::estimate_line_width(l, self.font_size))
            .fold(0.0_f32, f32::max);
        let src_preview: String = self.source.replace('\n', " ").chars().take(64).collect();
        let src_w = Self::estimate_line_width(&src_preview, 15.0) + pad * 2.0 + 16.0;
        let res_w = res_max_line_w + pad * 2.0 + 24.0;
        // Let short translations use the saved width budget for readable controls.
        let footer_min_w = (if self.large_chrome { 800 } else { 420 }).min(max_w) as f32;
        let pop_w = (res_w.max(src_w).max(footer_min_w).ceil() as u32).clamp(min_w, max_w);

        let inner_w = (pop_w as f32 - pad * 2.0).max(120.0);
        let mut wrapped_lines: u32 = 0;
        for line in active_text.lines() {
            let lw = Self::estimate_line_width(line, self.font_size);
            let n = (lw / inner_w).ceil().max(1.0) as u32;
            wrapped_lines += n;
        }
        wrapped_lines = wrapped_lines.max(1);

        let alt_extra = if self.alt_mode && self.result.trim().is_empty() {
            96
        } else {
            0
        };
        let line_h = (self.font_size * 1.42).ceil() as u32;
        let links_row_h = if self.is_wiki() && !self.highlights.is_empty() {
            32_u32
        } else {
            0_u32
        };
        let wiki_bar_h = if self.is_wiki() {
            76_u32 + links_row_h
        } else {
            0_u32
        };
        let fitted_w = self.anchor.map_or(pop_w, |a| pop_w.min((a.monitor.2 - 24).max(1) as u32));
        let chrome_h = 156_u32 + wiki_bar_h + ChromeMetrics::for_popup(self.large_chrome, fitted_w as f32).extra_height;
        // 최대 높이 제한 없이 번역 결과 전체가 짤리지 않도록 확장 (모니터 안전 상한만 1800px)
        let pop_h = (chrome_h + wrapped_lines * line_h + alt_extra).clamp(168 + wiki_bar_h, 1800);
        if let Some(anchor) = self.anchor {
            let (_, _, mw, mh) = anchor.monitor;
            return (pop_w.min((mw - 24).max(1) as u32), pop_h.min((mh - 24).max(1) as u32));
        }
        (pop_w, pop_h)
    }

    pub fn fit_to_content(&mut self, conn: &Connection) {
        if !self.is_open() {
            return;
        }
        let (new_w, new_h) = self.compute_content_size();
        if new_w != self.width || new_h != self.height {
            self.width = new_w;
            self.height = new_h;
            if let Some(ref layer) = self.layer_surface {
                if let Some(anchor) = self.anchor {
                    let (left, top, rect) = anchor.place(new_w, new_h);
                    layer.set_margin(top, 0, 0, left);
                    if let Ok(mut bounds) = self.watch_rect.lock() {
                        *bounds = rect;
                    }
                }
                layer.set_size(new_w, new_h);
                layer.commit();
                let _ = conn.flush();
            }
            self.dirty = true;
        }
    }

    pub fn open(
        &mut self,
        wl: &crate::wayland::WaylandHandles,
        ipc_tx: CalloopSender<IpcCommand>,
        source: String,
        (mode, target_lang): (String, String),
        cfg: &PopupTranslateConfig,
        gen_id: u64,
    ) {
        let compositor = &wl.compositor_state;
        let layer_shell = &wl.layer_shell;
        let qh = &wl.qh;
        let conn = &wl.conn;
        let same_source = self.source.trim() == source.trim();
        self.source = source;
        self.result.clear();
        self.error.clear();
        self.sel = None;
        self.selecting = false;
        self.context_editing = false;
        if !same_source {
            self.wiki_tags.clear();
            self.context_input.clear();
        }
        let (saved, loaded_hl) = load_mydic_meta(&self.source);
        self.saved_in_mydic = saved;
        self.highlights = loaded_hl;
        self.mode = mode;
        self.target_lang = target_lang;
        self.tone = cfg.tone.clone();
        self.alt_mode = cfg.alt_mode;
        self.font_size = cfg.font_size.clamp(12.0, 48.0);
        self.large_chrome = cfg.large_chrome;
        self.min_width = cfg.width.clamp(360, 1200);
        self.min_height = cfg.height.clamp(160, 800);
        self.scroll = 0.0;
        self.max_scroll = 0.0;
        if !self.is_open() {
            self.anchor = PopupAnchor::current();
        }
        let (pop_w, pop_h) = self.compute_content_size();
        self.pending_close = false;
        self.running = true;
        self.gen_id = gen_id;

        let (left, top, rect) = self.anchor.map(|a| a.place(pop_w, pop_h))
            .unwrap_or((120, 120, [120, 120, 120 + pop_w as i32, 120 + pop_h as i32]));
        self.watch_rect = Arc::new(std::sync::Mutex::new(rect));
        self.spawn_outside_click_watcher(ipc_tx);

        if let Some(ref layer) = self.layer_surface {
            layer.set_margin(top, 0, 0, left);
            layer.set_size(pop_w, pop_h);
            layer.commit();
            let _ = conn.flush();
            self.width = pop_w;
            self.height = pop_h;
            self.dirty = true;
            return;
        }

        let surface = compositor.create_surface(qh);
        let layer_surface = layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Overlay,
            Some("rice-shell-tr-popup"),
            None,
        );
        layer_surface.set_anchor(Anchor::TOP | Anchor::LEFT);
        layer_surface.set_margin(top, 0, 0, left);
        layer_surface.set_size(pop_w, pop_h);
        layer_surface.set_exclusive_zone(-1);
        layer_surface.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer_surface.commit();

        self.layer_surface = Some(layer_surface);
        self.configured = false;
        self.width = pop_w;
        self.height = pop_h;
        self.dirty = true;
        let _ = conn.flush();
    }

    pub fn handle_configure(
        &mut self,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        conn: &Connection,
        scale: i32,
        theme: &Theme,
    ) {
        let w = if configure.new_size.0 == 0 {
            self.width
        } else {
            configure.new_size.0
        };
        let h = if configure.new_size.1 == 0 {
            self.height
        } else {
            configure.new_size.1
        };
        self.width = w;
        self.height = h;
        self.configured = true;

        let s = scale.max(1) as u32;
        let phys_w = w * s;
        let phys_h = h * s;

        if self.renderer.is_none() {
            let display_ptr = conn.backend().display_ptr() as *mut c_void;
            let surface_ptr = layer.wl_surface().id().as_ptr() as *mut c_void;
            match GlassRenderer::new(display_ptr, surface_ptr, phys_w, phys_h) {
                Ok(r) => self.renderer = Some(r),
                Err(e) => {
                    eprintln!("Failed to initialize TranslatePopup GlassRenderer: {e}");
                    self.request_close();
                    return;
                }
            }
        } else if let Some(ref mut r) = self.renderer {
            r.resize(phys_w, phys_h);
        }

        layer.wl_surface().set_buffer_scale(scale.max(1));
        self.dirty = true;
        self.draw(theme, scale, "");
    }

    pub fn resize_scale(&mut self, scale: i32) {
        if let Some(layer) = &self.layer_surface {
            layer.wl_surface().set_buffer_scale(scale.max(1));
        }
        if let Some(ref mut r) = self.renderer {
            let s = scale.max(1) as u32;
            r.resize(self.width * s, self.height * s);
            self.dirty = true;
        }
    }

    pub fn invalidate_request(&mut self) {
        self.pending = None;
        self.waiting_catalog = None;
        self.run = None;
        self.details = false;
        self.hitboxes.clear();
        self.cache.cancel();
        self.lookup_cancelled.store(true, Ordering::Release);
        self.gen_id = self.gen_id.wrapping_add(1).max(1_000_000);
    }

    pub fn close(&mut self, conn: &Connection) {
        self.source_target = None;
        self.browser_context = None;
        self.invalidate_request();
        self.watch_active.store(false, Ordering::SeqCst);
        self.pending_close = false;
        crate::services::process::kill_pid(&self.pid);
        if self.layer_surface.is_none() {
            return;
        }
        self.configured = false;
        self.dirty = false;
        self.running = false;
        // Drop wgpu Surface & Device first (GlassRenderer::drop waits for GPU idle)
        self.renderer = None;
        let _ = conn.flush();
        // Then destroy wl_surface / zwlr_layer_surface_v1
        self.layer_surface = None;
        let _ = conn.flush();
    }

    fn header(&self) -> String {
        let lang = self.language;
        let is_wiki = self.is_wiki();
        let origin = match self.origin {
            "번역" => lang.pick("번역", "Translation"),
            "단어" => lang.pick("단어", "Word"),
            "선택 영역" => lang.pick("선택 영역", "Selection"),
            "내 사전" => lang.pick("내 사전", "MyDic"),
            other => other,
        };
        let alt_tag = if self.alt_mode {
            if is_wiki { lang.pick(" · 연관", " · Related") } else { lang.pick(" · 3안", " · 3 options") }
        } else {
            ""
        };
        let eng_disp = match self.mode.as_str() {
            "papago" => "Papago",
            "fast" => "Google",
            "wiki" => "Wiki",
            "deep" => "LLM",
            _ => "Auto",
        };
        let language = match self.target_lang.as_str() {
            "ko" => lang.pick("한국어", "Korean"),
            "en" => lang.pick("영어", "English"),
            "ja" => lang.pick("일본어", "Japanese"),
            other => other,
        };
        let tone = match self.tone.as_str() {
            "formal" => lang.pick(" · 정중하게", " · Formal"),
            "tech" => lang.pick(" · 기술 문서", " · Technical"),
            "casual" => lang.pick(" · 일상체", " · Casual"),
            _ => "",
        };
        if let Some((route, report)) = &self.run {
            return format!(
                "{eng_disp} · {language} · {} ⓘ",
                report.summary(route, lang)
            );
        }
        format!("{origin}  ·  {language}  ·  {eng_disp}{tone}{alt_tag}")
    }

    pub fn draw(&mut self, theme: &Theme, scale: i32, ime_preedit: &str) {
        if !self.configured || self.layer_surface.is_none() {
            return;
        }
        let Some(mut renderer) = self.renderer.take() else {
            return;
        };

        let s = scale.max(1) as f32;
        let chrome = ChromeMetrics::for_popup(self.large_chrome, self.width as f32);
        let c = s * chrome.zoom;
        let w = (self.width as f32) * s;
        let h = (self.height as f32) * s;
        let pad = 18.0 * s;
        let is_wiki = self.is_wiki();
        self.hitboxes.clear();

        let is_light = theme.is_light > 0.5;
        let pal = neuzot_ui::GlassPalette::for_mode(is_light);
        let panel_bg = pal.surface_main;
        let gold_hl = [0.96, 0.77, 0.33, 0.85];
        let rim_border = if self.saved_in_mydic && is_wiki {
            gold_hl
        } else {
            pal.border_outer
        };
        let chrome_fg = if self.large_chrome { theme.text_primary } else { theme.text_secondary };
        let footer_fs = (self.font_size * 0.48).clamp(12.0, 15.0) * c;
        let footer_h = (footer_fs * 1.65).max(26.0 * c);
        let has_links_row = is_wiki && !self.highlights.is_empty();
        let links_row_h = if has_links_row { 30.0 * c } else { 0.0 };
        let wiki_bar_h = if is_wiki { 72.0 * c + links_row_h } else { 0.0 };
        let header_extra = 18.0 * (c - s);
        let div1_y = pad + 56.0 * s + header_extra;
        let footer_y = h - pad * 0.65 - footer_h;
        let wiki_bar_y = footer_y - 6.0 * s - wiki_bar_h;

        let mut capsules = vec![
            CapsuleInstance {
                rect: [0.0, 0.0, w, h],
                params: [
                    14.0 * s,
                    if self.saved_in_mydic && is_wiki {
                        1.8 * s
                    } else {
                        1.2 * s
                    },
                    0.20,
                    0.0,
                ],
                bg_color: panel_bg,
                border_color: rim_border,
                accent_color: if self.saved_in_mydic && is_wiki {
                    gold_hl
                } else {
                    theme.accent
                },
            },
            // 원문과 결과 사이 헤어라인 구분선
            CapsuleInstance {
                rect: [pad, div1_y, w - pad * 2.0, 1.0 * s],
                params: [0.0, 0.0, 0.0, 0.0],
                bg_color: theme.hairline_border,
                border_color: [0.0; 4],
                accent_color: theme.accent,
            },
            // 하단 단축키 풋터 구분선
            CapsuleInstance {
                rect: [pad, footer_y - 4.0 * s, w - pad * 2.0, 1.0 * s],
                params: [0.0, 0.0, 0.0, 0.0],
                bg_color: theme.hairline_border,
                border_color: [0.0; 4],
                accent_color: theme.accent,
            },
        ];

        let hdr_text = self.header();
        let lang = self.language;
        let src_preview: String = self.source.replace('\n', " ").chars().take(64).collect();
        let src_disp = if self.source.chars().count() > 64 {
            format!("{src_preview}…")
        } else {
            src_preview
        };
        let res_disp = self.presentation();
        if self.run.is_some() {
            self.hitboxes.push((
                pad / s,
                pad / s,
                (w - 2.0 * pad) / s,
                22.0 * c / s,
                PopupHitAction::Details,
            ));
        }
        let res_top = div1_y + 10.0 * s;
        let res_bottom = (if is_wiki {
            wiki_bar_y - 8.0 * s
        } else {
            footer_y - 10.0 * s
        })
        .max(res_top + 28.0 * s);
        let res_w = (w - pad * 2.0).max(60.0 * s);
        self.res_box = [pad, res_top, res_w, res_bottom];
        let lines = renderer.measure_wrapped_line_count(&res_disp, res_w, self.font_size * s);
        let content_h = lines as f32 * self.font_size * s * 1.25;
        let view_h = res_bottom - res_top;
        self.max_scroll = ((content_h - view_h) / s).max(0.0);
        self.scroll = self.scroll.clamp(0.0, self.max_scroll);
        let text_top = res_top - self.scroll * s;
        if self.max_scroll > 0.0 {
            let thumb = (view_h * view_h / content_h).max(12.0 * s).min(view_h);
            let y = res_top + (view_h - thumb) * self.scroll / self.max_scroll;
            capsules.push(CapsuleInstance {
                rect: [w - 9.0 * s, y, 3.0 * s, thumb],
                params: [1.5 * s, 0.0, 0.0, 0.0],
                bg_color: [theme.accent[0], theme.accent[1], theme.accent[2], 0.65],
                border_color: [0.0; 4],
                accent_color: [0.0; 4],
            });
        }

        // 1. MyDic 저장 하이라이트 형광펜 배경
        if is_wiki && !self.highlights.is_empty() && !self.result.trim().is_empty() {
            let hl_col = [0.98, 0.80, 0.22, 0.30];
            for hl in &self.highlights {
                if let Some(pos) = res_disp.find(hl.as_str()) {
                    let rects = renderer.measure_selection_range_rects(
                        &res_disp,
                        res_w,
                        100_000.0,
                        self.font_size * s,
                        pos,
                        pos + hl.len(),
                    );
                    for [rx, ry, rw, rh] in rects {
                        let r_top = (text_top + ry).max(res_top);
                        let r_bot = (text_top + ry + rh).min(res_bottom);
                        if r_bot > r_top {
                            capsules.push(CapsuleInstance {
                                rect: [pad + rx - 2.0 * s, r_top, rw + 4.0 * s, r_bot - r_top],
                                params: [3.0 * s, 0.0, 0.0, 0.0],
                                bg_color: hl_col,
                                border_color: [0.0; 4],
                                accent_color: [0.0; 4],
                            });
                        }
                    }
                }
            }
        }

        // 2. 마우스 드래그 선택 영역 하이라이트
        if is_wiki
            && let Some((a, b)) = self.sel
            && a != b
            && !res_disp.is_empty()
        {
            let sel_s = rice_input::clamp_cursor(&res_disp, a.min(b));
            let sel_e = rice_input::clamp_cursor(&res_disp, a.max(b));
            if sel_s < sel_e {
                let sel_col = [theme.accent[0], theme.accent[1], theme.accent[2], 0.38];
                let rects = renderer.measure_selection_range_rects(
                    &res_disp,
                    res_w,
                    100_000.0,
                    self.font_size * s,
                    sel_s,
                    sel_e,
                );
                for [rx, ry, rw, rh] in rects {
                    let r_top = (text_top + ry).max(res_top);
                    let r_bot = (text_top + ry + rh).min(res_bottom);
                    if r_bot > r_top {
                        capsules.push(CapsuleInstance {
                            rect: [pad + rx - 2.0 * s, r_top, rw + 4.0 * s, r_bot - r_top],
                            params: [3.0 * s, 0.0, 0.0, 0.0],
                            bg_color: sel_col,
                            border_color: [0.0; 4],
                            accent_color: [0.0; 4],
                        });
                    }
                }
            }
        }

        let mut texts = vec![
            TextItem {
                spans: Vec::new(),
                text: hdr_text,
                left: pad,
                top: pad,
                width: w
                    - pad * 2.0
                    - if self.saved_in_mydic && is_wiki {
                        96.0 * c
                    } else {
                        0.0
                    },
                height: 22.0 * c,
                font_size: 13.0 * c,
                color: if self.large_chrome { theme.text_primary } else { theme.text_accent },
                bold: true,
                align: TextAlign::Left,
                clip_y: None,
            },
            TextItem {
                spans: Vec::new(),
                text: src_disp,
                left: pad,
                top: pad + 26.0 * s + header_extra,
                width: w - pad * 2.0,
                height: 24.0 * s,
                font_size: 15.0 * s,
                color: theme.text_secondary,
                bold: false,
                align: TextAlign::Left,
                clip_y: Some([pad + 26.0 * s + header_extra, div1_y - 2.0 * s]),
            },
            TextItem {
                spans: Vec::new(),
                text: res_disp,
                left: pad,
                top: text_top,
                width: res_w,
                height: content_h.max(view_h),
                font_size: self.font_size * s,
                color: theme.text_primary,
                bold: false,
                align: TextAlign::Left,
                clip_y: Some([res_top, res_bottom]),
            },
        ];

        // 3. MyDic 저장 배지 (우상단 골드 하이라이트)
        if is_wiki && self.saved_in_mydic {
            let bw = 82.0 * c;
            let bh = 22.0 * c;
            let bx = w - pad - bw;
            let by = pad - 1.0 * s;
            capsules.push(CapsuleInstance {
                rect: [bx, by, bw, bh],
                params: [bh * 0.5, 1.0 * s, 0.35, 0.0],
                bg_color: [0.96, 0.77, 0.33, 0.22],
                border_color: gold_hl,
                accent_color: gold_hl,
            });
            texts.push(TextItem {
                spans: Vec::new(),
                text: "★ MyDic".to_string(),
                left: bx,
                top: by + (bh - 11.0 * c * 1.25) * 0.5,
                width: bw,
                height: bh,
                font_size: 11.0 * c,
                color: glyphon::Color::rgb(0xFB, 0xD3, 0x6B),
                bold: true,
                align: TextAlign::Center,
                clip_y: None,
            });
        }

        // 4. LLM Wiki 보강 태그 칩 + MyDic 저장 버튼 + 제텔카스텐 [[링크]] 칩 + 문맥 키워드 입력바
        if is_wiki {
            let mut row1_y = wiki_bar_y;
            let chip_h = 26.0 * c;
            let chip_fs = 11.2 * c;
            let gap = 6.0 * s;

            // 4-0. 제텔카스텐 하이라이트 [[링크]] 칩 행 (클릭 시 연결 노트로 즉시 점프)
            if has_links_row {
                let mut lx = pad;
                let max_x = w - pad;
                let lk_h = 24.0 * c;
                let lk_fs = 11.0 * c;
                for (lidx, hl) in self.highlights.iter().enumerate() {
                    let exists = mydic_entry_path(hl).exists();
                    let prefix = if exists { "★" } else { "↗" };
                    let short: String = hl.chars().take(18).collect();
                    let lbl = format!("{prefix} [[{short}]]");
                    let lw = (lbl.chars().count() as f32 * lk_fs * 0.72 + 16.0 * s).min(200.0 * s);
                    if lx + lw > max_x {
                        break;
                    }
                    capsules.push(CapsuleInstance {
                        rect: [lx, row1_y, lw, lk_h],
                        params: [lk_h * 0.5, 1.0 * s, if exists { 0.3 } else { 0.0 }, 0.0],
                        bg_color: if exists {
                            [0.96, 0.77, 0.33, 0.22]
                        } else {
                            [theme.accent[0], theme.accent[1], theme.accent[2], 0.16]
                        },
                        border_color: if exists { gold_hl } else { theme.accent },
                        accent_color: if exists { gold_hl } else { theme.accent },
                    });
                    texts.push(TextItem {
                        spans: Vec::new(),
                        text: lbl,
                        left: lx,
                        top: row1_y + (lk_h - lk_fs * 1.25) * 0.5,
                        width: lw,
                        height: lk_h,
                        font_size: lk_fs,
                        color: if exists {
                            glyphon::Color::rgb(0xFB, 0xD3, 0x6B)
                        } else {
                            theme.text_accent
                        },
                        bold: exists,
                        align: TextAlign::Center,
                        clip_y: None,
                    });
                    self.hitboxes.push((
                        lx / s,
                        row1_y / s,
                        lw / s,
                        lk_h / s,
                        PopupHitAction::OpenWikiLink(lidx),
                    ));
                    lx += lw + gap;
                }
                row1_y += links_row_h;
            }

            let has_sel = self.selected_text().is_some();
            let save_lbl = if has_sel {
                lang.pick("★ 하이라이트 저장", "★ Save highlight")
            } else if self.saved_in_mydic {
                lang.pick("★ MyDic 저장됨", "★ Saved")
            } else {
                lang.pick("☆ MyDic 저장", "☆ Save to MyDic")
            };
            let save_w = if has_sel { 126.0 * c } else { 112.0 * c };
            let save_x = w - pad - save_w;
            let save_bg = if self.saved_in_mydic || has_sel {
                [0.96, 0.77, 0.33, 0.22]
            } else {
                theme.bg_elevated
            };
            let save_border = if self.saved_in_mydic || has_sel {
                gold_hl
            } else {
                theme.hairline_border
            };
            let save_fg = if self.saved_in_mydic || has_sel {
                glyphon::Color::rgb(0xFB, 0xD3, 0x6B)
            } else {
                theme.text_primary
            };
            capsules.push(CapsuleInstance {
                rect: [save_x, row1_y, save_w, chip_h],
                params: [chip_h * 0.5, 1.0 * s, 0.0, 0.0],
                bg_color: save_bg,
                border_color: save_border,
                accent_color: gold_hl,
            });
            texts.push(TextItem {
                spans: Vec::new(),
                text: save_lbl.to_string(),
                left: save_x,
                top: row1_y + (chip_h - chip_fs * 1.25) * 0.5,
                width: save_w,
                height: chip_h,
                font_size: chip_fs,
                color: save_fg,
                bold: true,
                align: TextAlign::Center,
                clip_y: None,
            });
            self.hitboxes.push((
                save_x / s,
                row1_y / s,
                save_w / s,
                chip_h / s,
                PopupHitAction::SaveMyDic,
            ));

            let mut cx = pad;
            let tags_limit = save_x - 8.0 * s;
            for (idx, &tag) in WIKI_PRESET_TAGS.iter().enumerate() {
                // Preserve the canonical tag in requests, regardless of display language.
                let tag = if tag == "경제" { lang.pick("경제", "Economy") } else { tag };
                let tw = (tag.chars().count() as f32 * chip_fs * 0.72 + 18.0 * s).max(48.0 * s);
                if cx + tw > tags_limit {
                    break;
                }
                let active = self.wiki_tags.contains(&idx);
                capsules.push(CapsuleInstance {
                    rect: [cx, row1_y, tw, chip_h],
                    params: [chip_h * 0.5, 1.0 * s, if active { 0.4 } else { 0.0 }, 0.0],
                    bg_color: if active {
                        [theme.accent[0], theme.accent[1], theme.accent[2], 0.24]
                    } else {
                        theme.bg_elevated
                    },
                    border_color: if active {
                        theme.accent
                    } else {
                        theme.hairline_border
                    },
                    accent_color: theme.accent,
                });
                texts.push(TextItem {
                    spans: Vec::new(),
                    text: tag.to_string(),
                    left: cx,
                    top: row1_y + (chip_h - chip_fs * 1.25) * 0.5,
                    width: tw,
                    height: chip_h,
                    font_size: chip_fs,
                    color: if active {
                        theme.text_accent
                    } else {
                        chrome_fg
                    },
                    bold: active || self.large_chrome,
                    align: TextAlign::Center,
                    clip_y: None,
                });
                self.hitboxes.push((
                    cx / s,
                    row1_y / s,
                    tw / s,
                    chip_h / s,
                    PopupHitAction::ToggleTag(idx),
                ));
                cx += tw + gap;
            }

            // 2행: 커스텀 문맥/키워드 입력바
            let row2_y = row1_y + chip_h + 8.0 * s;
            let inp_h = 30.0 * c;
            let inp_w = w - pad * 2.0;
            capsules.push(CapsuleInstance {
                rect: [pad, row2_y, inp_w, inp_h],
                params: [
                    8.0 * s,
                    1.0 * s,
                    if self.context_editing { 0.45 } else { 0.0 },
                    0.0,
                ],
                bg_color: theme.bg_elevated,
                border_color: if self.context_editing {
                    theme.accent
                } else {
                    theme.hairline_border
                },
                accent_color: theme.accent,
            });
            let (inp_text, inp_col) = if self.context_input.is_empty() && ime_preedit.is_empty() {
                (
                    if self.context_editing {
                        lang.pick("| 문맥·분야 키워드 입력 후 Enter로 재질문...", "| Add context and press Enter…").to_string()
                    } else {
                        lang.pick("+ 문맥·분야 키워드 추가 (/ 또는 클릭) 후 Enter로 재질문", "+ Add context (click or /), then press Enter").to_string()
                    },
                    chrome_fg,
                )
            } else {
                let mut disp = self.context_input.clone();
                if self.context_editing {
                    disp.push_str(ime_preedit);
                    disp.push('|');
                }
                (disp, theme.text_primary)
            };
            let inp_fs = 12.2 * c;
            texts.push(TextItem {
                spans: Vec::new(),
                text: inp_text,
                left: pad + 10.0 * s,
                top: row2_y + (inp_h - inp_fs * 1.25) * 0.5,
                width: inp_w - 20.0 * s,
                height: inp_h,
                font_size: inp_fs,
                color: inp_col,
                bold: false,
                align: TextAlign::Left,
                clip_y: Some([row2_y, row2_y + inp_h]),
            });
            self.hitboxes.push((
                pad / s,
                row2_y / s,
                inp_w / s,
                inp_h / s,
                PopupHitAction::FocusContextInput,
            ));
        }

        let compact = w - pad * 2.0 < footer_fs * 40.0;
        let footer_text = if let Some(plan) = &self.pending {
            let save = plan.can_save();
            let action_w = (w - 2.0 * pad) / if save { 3.0 } else { 2.0 };
            for (i, (label, action)) in [
                Some((
                    lang.pick("1 이번만", "1 Once"),
                    PopupHitAction::Confirm(false),
                )),
                save.then_some((
                    lang.pick("2 저장·전송", "2 Save & send"),
                    PopupHitAction::Confirm(true),
                )),
                Some((lang.pick("Esc 취소", "Esc Cancel"), PopupHitAction::Cancel)),
            ]
            .into_iter()
            .flatten()
            .enumerate()
            {
                let x = pad + i as f32 * action_w;
                let fs = footer_fs.min(action_w / 8.6);
                capsules.push(CapsuleInstance {
                    rect: [x + 2.0 * s, footer_y, action_w - 4.0 * s, footer_h],
                    params: [6.0 * s, 0.0, 0.0, 0.0],
                    bg_color: [theme.accent[0], theme.accent[1], theme.accent[2], 0.14],
                    border_color: [0.; 4],
                    accent_color: theme.accent,
                });
                texts.push(TextItem {
                    spans: vec![],
                    text: label.into(),
                    left: x,
                    top: footer_y + (footer_h - fs * 1.25) * 0.5,
                    width: action_w,
                    height: footer_h,
                    font_size: fs,
                    color: theme.text_primary,
                    bold: true,
                    align: TextAlign::Center,
                    clip_y: None,
                });
                self.hitboxes
                    .push((x / s, footer_y / s, action_w / s, footer_h / s, action));
            }
            ""
        } else if self.details {
            self.hitboxes.push((
                pad / s,
                footer_y / s,
                (w - 2.0 * pad) / s,
                footer_h / s,
                PopupHitAction::Details,
            ));
            lang.pick("I 결과로 돌아가기", "I Back to result")
        } else if !self.error.is_empty() {
            self.hitboxes.push((
                pad / s,
                footer_y / s,
                (w - 2.0 * pad) / s,
                footer_h / s,
                PopupHitAction::Retry,
            ));
            lang.pick(
                "R 다시 시도  ·  M 모드 변경  ·  Esc 닫기",
                "R Retry  ·  M mode  ·  Esc close",
            )
        } else if self.running {
            lang.pick("완료 후 복사 가능   ·   Esc 닫기", "Copy when ready   ·   Esc close")
        } else if !self.ready_to_copy() {
            lang.pick("M 모드 변경   ·   Esc 닫기", "M mode   ·   Esc close")
        } else if is_wiki && !compact {
            lang.pick("Ctrl+C 복사   ·   / 문맥   ·   H 강조   ·   S 저장   ·   Esc 닫기", "Ctrl+C copy  ·  / context  ·  H highlight  ·  S save  ·  Esc close")
        } else if is_wiki {
            lang.pick("Ctrl+C 복사   ·   / 문맥   ·   Esc 닫기", "Ctrl+C copy   ·   / context   ·   Esc close")
        } else if compact {
            lang.pick("클릭 또는 Enter로 복사   ·   Esc 닫기", "Click or Enter to copy   ·   Esc close")
        } else {
            lang.pick("클릭 또는 Enter로 복사   ·   M 모드   ·   L 언어   ·   T 말투   ·   A 3안   ·   Esc 닫기", "Enter copy  ·  M mode  ·  L language  ·  T tone  ·  A options  ·  Esc close")
        };
        texts.push(TextItem {
            spans: Vec::new(),
            text: footer_text.to_string(),
            left: pad,
            top: footer_y + (footer_h - footer_fs * 1.25) * 0.5,
            width: w - pad * 2.0,
            height: footer_h,
            font_size: footer_fs,
            color: chrome_fg,
            bold: self.large_chrome,
            align: TextAlign::Left,
            clip_y: Some([footer_y, footer_y + footer_h]),
        });

        match renderer.render(theme, &capsules, &[], &texts) {
            Ok(true) => self.dirty = false,
            Ok(false) => {}
            Err(e) => {
                eprintln!("TranslatePopup render error: {e}");
                self.dirty = false;
            }
        }
        self.renderer = Some(renderer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_dial_request_cannot_follow_a_new_lookup() {
        let mut popup = TranslatePopup::new();
        let target = crate::DialTarget {
            lookup: 7,
            scope: crate::lookup::Scope::Word,
            window: 42,
        };
        popup.source_target = Some(target);
        popup.invalidate_request();
        assert_eq!(popup.source_target, Some(target));
        assert!(!target.is_current(8));
        popup.request_close();
        assert!(popup.source_target.is_none());
    }

    #[test]
    fn large_chrome_reserves_room_without_affecting_result_size() {
        let small = ChromeMetrics::for_popup(true, 480.0);
        let wide = ChromeMetrics::for_popup(true, 800.0);
        assert_eq!(small.zoom, 1.0);
        assert!((1.35..1.45).contains(&wide.zoom));
        // At most three wiki rows, a footer, and extra heading clearance.
        assert!(wide.extra_height as f32 >= (30.0 + 72.0 + 26.0 + 18.0) * (wide.zoom - 1.0));
        let mut popup = TranslatePopup::new();
        let old_result = popup.font_size;
        popup.min_width = 800;
        popup.result = "Test".into();
        assert_eq!(popup.compute_content_size().0, 420);
        popup.large_chrome = true;
        assert_eq!(popup.font_size, old_result);
        assert_eq!(popup.compute_content_size().0, 800);
        popup.anchor = Some(PopupAnchor {
            monitor: (100, 200, 480, 360),
            cursor: (324, 350),
        });
        let (w, h) = popup.compute_content_size();
        assert!(w <= 456 && h <= 336);
        assert_eq!(ChromeMetrics::for_popup(true, w as f32).zoom, 1.0);
    }

    #[test]
    fn popup_flips_and_stays_inside_small_offset_monitors() {
        let anchor = PopupAnchor {cursor: (-12, 690), monitor: (-900, 100, 900, 600)};
        let (x,y,rect) = anchor.place(420, 220);
        assert!(x >= 12 && y >= 12 && rect[2] < -12 && rect[3] < 690);
        let mut p = TranslatePopup::new();
        p.anchor = Some(anchor);
        p.result = "긴 번역문\n".repeat(90);
        assert_eq!(p.compute_content_size().1, 576);
        assert_eq!(anchor.place(900, 600).0, 0);
    }

    #[test]
    fn close_invalidates_pending_ocr_and_translation() {
        let mut popup = TranslatePopup::new();
        let generation = popup.gen_id;
        let flag = popup.lookup_cancelled.clone();
        popup.request_close();
        assert!(flag.load(Ordering::Acquire));
        assert_ne!(generation, popup.gen_id);
    }

    #[test]
    fn popup_copy_requires_completed_nonempty_result() {
        let mut p = TranslatePopup::new();
        assert!(!p.ready_to_copy());
        p.running = true;
        p.result = "일부".into();
        assert!(!p.ready_to_copy());
        p.running = false;
        assert!(p.ready_to_copy());
        p.error = "timeout".into();
        assert!(!p.ready_to_copy());
    }

    #[test]
    fn content_size_fits_up_to_max_width_and_expands_height_unclipped() {
        let mut p = TranslatePopup::new();
        p.min_width = 800; // max_width setting
        p.font_size = 24.0;

        // 1. 짧은 텍스트는 800보다 콤팩트하게 맞춤
        p.source = "hello".into();
        p.result = "안녕".into();
        let (sw, sh) = p.compute_content_size();
        assert!(sw < 600);
        assert!(sh < 240);

        // 2. 매우 긴 한 줄은 설정한 max_width(800)에서 멈추고 세로로 줄바꿈 확장
        p.result = "이 문장은 매우 길어서 설정된 최대 넓이를 넘어가므로 가로 폭은 최대 넓이로 고정되고 세로 높이가 자동으로 늘어나야 합니다. ".repeat(3);
        let (lw, lh) = p.compute_content_size();
        assert_eq!(lw, 800);
        assert!(lh > 300);

        // 3. 매우 긴 다중 줄 번역도 820px 같은 인위적 상한에 잘리지 않고 끝까지 확장
        p.result = (0..25)
            .map(|i| format!("라인 {i}: 번역 결과가 짤리지 않고 전체 표시되어야 합니다."))
            .collect::<Vec<_>>()
            .join("\n");
        let (_, tall_h) = p.compute_content_size();
        assert!(tall_h > 900);
    }

    #[test]
    fn display_language_only_changes_the_popup_chrome() {
        let mut popup = TranslatePopup::new();
        popup.origin = "선택 영역";
        popup.tone = "formal".into();
        popup.target_lang = "ja".into();
        popup.wiki_tags = vec![5];
        popup.context_input = "문맥".into();
        popup.result = "こんにちは".into();
        popup.language = UiLanguage::Ko;
        assert_eq!(popup.header(), "선택 영역  ·  일본어  ·  Google · 정중하게");
        let context = popup.composed_wiki_context();
        popup.language = UiLanguage::En;
        assert_eq!(popup.header(), "Selection  ·  Japanese  ·  Google · Formal");
        assert_eq!(popup.composed_wiki_context(), context);
        assert_eq!(popup.target_lang, "ja");
        assert_eq!(popup.result, "こんにちは");
    }

    #[test]
    fn popup_confirmation_failure_and_details_cannot_be_copied_as_a_result() {
        use neuzot_shell_common::translate_state::routing::{Setup, prepare};
        let mut p = TranslatePopup::new();
        p.language = UiLanguage::Ko;
        let setup = Setup {
            backend: "claude".into(),
            ..Default::default()
        };
        let req = TranslateRequest {
            mode: "auto".into(),
            source_text: "hello".into(),
            target_lang: "ja".into(),
            tone: "default".into(),
            alt_mode: false,
            cli_backend: "".into(),
            wiki_mode: false,
            wiki_context: String::new(),
            browser_context: None,
            glossary: vec![],
        };
        let plan = prepare(req.clone(), &setup, &[]).unwrap();
        let route = plan.selection.clone();
        p.pending = Some(Box::new(plan));
        p.result = "이전 결과".into();
        assert!(p.presentation().contains("Google"));
        assert!(p.presentation().contains("Claude"));
        assert!(!p.ready_to_copy());
        p.waiting_catalog = Some(req);
        p.invalidate_request();
        assert!(p.pending.is_none() && p.waiting_catalog.is_none());
        p.result = "부분 번역".into();
        p.error = "timeout".into();
        assert!(p.presentation().contains("부분 번역"));
        assert!(p.presentation().contains("미완료"));
        assert!(!p.ready_to_copy());
        p.run = Some((
            route,
            Report {
                local_cache: true,
                ..Default::default()
            },
        ));
        p.details = true;
        p.error.clear();
        assert!(p.presentation().contains("로컬 적중"));
        assert!(!p.ready_to_copy());
        p.invalidate_request();
        assert!(!p.details && p.run.is_none());
    }

    #[test]
    fn wiki_tags_context_and_selection_highlight_work() {
        let mut p = TranslatePopup::new();
        p.mode = "deep".into();
        assert!(!p.is_wiki());
        assert!(!p.header().contains("Wiki"));
        p.mode = "wiki".into();
        assert!(p.is_wiki());
        p.toggle_wiki_tag(0); // OS/Linux
        p.toggle_wiki_tag(2); // Wayland
        p.context_input = "커널 메모리".into();
        assert_eq!(p.composed_wiki_context(), "OS/Linux, Wayland, 커널 메모리");

        p.result = "DMA-BUF는 제로카피 버퍼 공유 메커니즘입니다.".into();
        let start = p.result.find("제로카피").unwrap();
        let end = start + "제로카피".len();
        p.sel = Some((start, end));
        assert_eq!(p.selected_text().as_deref(), Some("제로카피"));
        assert!(p.add_selection_highlight());
        assert_eq!(p.highlights, vec!["제로카피".to_string()]);
        assert_eq!(
            sanitize_dic_filename("DMA-BUF / Wayland"),
            "DMA-BUF___Wayland"
        );
        assert_eq!(format_wikilink("DMA-BUF"), "[[DMA-BUF]]");
        assert_eq!(
            format_wikilink("DMA-BUF / Wayland"),
            "[[DMA-BUF___Wayland|DMA-BUF / Wayland]]"
        );
        assert_eq!(
            parse_highlight_label("==[[DMA-BUF___Wayland|DMA-BUF / Wayland]]=="),
            "DMA-BUF / Wayland"
        );
    }
}
