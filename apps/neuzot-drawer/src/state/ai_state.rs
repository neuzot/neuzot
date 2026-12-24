use std::sync::{Arc, atomic::AtomicU32};
use std::time::Instant;

use crate::services::ai_backend::{
    AgyModel, AiCatalog, AiEffort, ChatMessage, context::MessageMeta, execution::Report,
    policy::ModelProfile,
};
use crate::services::ai_history::{AiSessionRecord, upsert_session};
use crate::ui::ClickAction;
use crate::ui::markdown::{MdBlock, parse_markdown};

/// diffs.com/words 스타일 토큰 페이드인 지속 시간 (ms)
pub const STREAM_FADE_MS: f32 = 180.0;

#[derive(Debug, Clone, Copy)]
pub struct StreamChunkMark {
    pub bytes: usize,
    pub arrived_at: Instant,
}

pub use crate::services::ai_backend::context::{AiAttachment, AttachmentKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthPromptStatus {
    WaitingCode,
    CodeSent,
    ProcessExited,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiAuthPrompt {
    pub url: Option<String>,
    pub hint: String,
    pub status: AuthPromptStatus,
}

fn strip_ansi_escapes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(ch);
    }
    out
}

fn extract_oauth_url(clean: &str) -> Option<String> {
    for raw_tok in clean.split_whitespace() {
        let trimmed = raw_tok.trim_matches(|c: char| {
            matches!(
                c,
                '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | ',' | '.' | ';' | ':'
            )
        });
        let start = trimmed
            .find("https://")
            .or_else(|| trimmed.find("http://localhost"))
            .or_else(|| trimmed.find("http://127.0.0.1"));
        let Some(idx) = start else {
            continue;
        };
        let url = trimmed[idx..].trim_end_matches(|c: char| {
            matches!(c, ')' | ']' | '>' | '"' | '\'' | ',' | '.' | ';')
        });
        let lower = url.to_ascii_lowercase();
        if lower.contains("accounts.google.com")
            || lower.contains("oauth")
            || lower.contains("/auth")
            || lower.contains("auth.")
            || lower.contains("authorize")
            || lower.contains("login")
            || lower.contains("signin")
            || lower.contains("device")
            || lower.contains("consent")
            || lower.contains("sso")
        {
            return Some(url.to_string());
        }
    }
    None
}

/// Detects OAuth URLs or interactive authentication code prompts from CLI stdout/stderr.
pub fn detect_auth_prompt(raw: &str) -> Option<(Option<String>, String)> {
    let clean = strip_ansi_escapes(raw);
    let url = extract_oauth_url(&clean);
    let lower = clean.to_ascii_lowercase();
    let has_keyword = [
        "authorization code",
        "verification code",
        "enter code",
        "enter the code",
        "paste the code",
        "paste code",
        "paste the authorization",
        "auth client",
        "oauth",
        "please visit",
        "open the following url",
        "open this url",
        "visit the following",
        "authenticate",
        "authentication required",
        "not authenticated",
        "login required",
        "please log in",
        "please login",
        "sign in",
    ]
    .iter()
    .any(|kw| lower.contains(kw));

    if url.is_none() && !has_keyword {
        return None;
    }

    let hint = if url.is_some() {
        "로그인 후 인증 코드를 복사해 주입하거나 입력창에 붙여넣으세요".to_string()
    } else {
        "인증 코드를 복사해 주입하거나 입력창에 붙여넣고 Enter를 누르세요".to_string()
    };
    Some((url, hint))
}

pub const AI_SLASH_COMMANDS: [(&str, &str, &str); 4] = [
    ("󰍉", "Summary", "/summary"),
    ("󰆍", "Review", "/review"),
    ("󰌌", "Keymap", "/keymap"),
    ("✦", "Improve", "/improve"),
];

struct Draft {
    input: rice_input::InputBuffer,
    files: Vec<AiAttachment>,
    scroll: f32,
    conversation_scroll: usize,
    retry: Option<(String, Vec<AiAttachment>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiSelector {
    Provider,
    Model,
    Permission,
    Plugins,
}

pub(crate) struct PendingTerminalCopy {
    pub id: u64,
    pub generation: u64,
    pub session: Option<String>,
}

pub struct AiState {
    // Unsent files never enter the persisted conversation history.
    drafts: std::collections::HashMap<Option<String>, Draft>,
    pub cli_backend: String,
    pub sandbox: crate::services::ai_backend::CodexSandbox,
    pub codex_models: Vec<AgyModel>,
    pub profile: ModelProfile,
    pub panel: Option<super::request::Panel>,
    pub component: Option<String>,
    pub selected_item: Option<String>,
    pub retry: Option<(String, Vec<AiAttachment>)>,
    pub selector_row: Option<usize>,
    pub catalog: AiCatalog,
    pub catalog_loading: bool,
    catalog_request: u64,
    pub plugins_page: usize,
    pub conversation_model: Option<String>,
    pub agy_models: Vec<AgyModel>,
    pub agy_loading: bool,
    pub selector: Option<AiSelector>,
    pub effort_menu_open: bool,
    pub messages: Vec<ChatMessage>,
    pub md_cache: Vec<Option<Vec<MdBlock>>>,
    pub streaming: String,
    pub stream_marks: Vec<StreamChunkMark>,
    pub last_msg_marks: Vec<StreamChunkMark>,
    pub error: String,
    pub generating: bool,
    pub gen_id: u64,
    pub(crate) terminal_copy_serial: u64,
    pub(crate) pending_terminal_copy: Option<PendingTerminalCopy>,
    pub pid: Arc<AtomicU32>,
    pub auth_prompt: Option<AiAuthPrompt>,
    pub scroll: usize,
    pub input_scroll: f32,
    pub input_scroll_max: f32,
    pub manual_scroll_at: Option<(usize, usize, usize)>,
    pub input: rice_input::InputBuffer,
    pub cmd_palette_open: bool,
    dismissed_slash: Option<String>,
    palette_query: String,
    pub cmd_palette_selected: usize,
    pub attachments: Vec<AiAttachment>,
    pub sessions: Vec<AiSessionRecord>,
    pub active_session_id: Option<String>,
    pub history_open: bool,
    pub dashboard_return: Option<(super::TabId, bool, bool)>,
    history_index: usize,
    history_offset: usize,
}

impl AiState {
    pub const AI_PAGE_SIZE: usize = 7;

    pub fn begin_catalog_load(&mut self) -> Option<u64> {
        if self.catalog_loading {
            return None;
        }
        self.catalog_loading = true;
        self.catalog_request = self.catalog_request.wrapping_add(1);
        Some(self.catalog_request)
    }

    pub fn invalidate_catalog(&mut self) {
        self.catalog = AiCatalog::default();
        self.catalog_loading = false;
        self.plugins_page = 0;
        self.cmd_palette_selected = 0;
    }

    pub fn finish_catalog_load(&mut self, request: u64, catalog: AiCatalog) -> bool {
        if !self.catalog_loading || request != self.catalog_request {
            return false;
        }
        self.catalog_loading = false;
        if self.catalog != catalog {
            self.catalog = catalog;
            self.plugins_page = 0;
            self.cmd_palette_selected = 0;
            if self.selector == Some(AiSelector::Plugins) {
                self.selector_row = None;
            }
        }
        true
    }

    pub fn from_config() -> Self {
        let config = crate::config::load_app_config().ai;
        let mut ai = Self::new(config.backend.clone());
        ai.profile = config.profiles().chat;
        ai.codex_models = crate::services::ai_backend::codex_catalog();
        ai
    }

    pub fn new(cli_backend: String) -> Self {
        Self {
            drafts: Default::default(),
            cli_backend,
            sandbox: Default::default(),
            codex_models: Vec::new(),
            profile: Default::default(),
            panel: None,
            component: None,
            selected_item: None,
            retry: None,
            selector_row: None,
            catalog: AiCatalog::default(),
            catalog_loading: false,
            catalog_request: 0,
            plugins_page: 0,
            conversation_model: None,
            agy_models: Vec::new(),
            agy_loading: false,
            selector: None,
            effort_menu_open: false,
            messages: Vec::new(),
            md_cache: Vec::new(),
            streaming: String::new(),
            stream_marks: Vec::new(),
            last_msg_marks: Vec::new(),
            error: String::new(),
            generating: false,
            gen_id: 0,
            terminal_copy_serial: 0,
            pending_terminal_copy: None,
            pid: Arc::new(AtomicU32::new(0)),
            auth_prompt: None,
            scroll: 0,
            input_scroll: 0.0,
            input_scroll_max: 0.0,
            manual_scroll_at: None,
            input: rice_input::InputBuffer::new(),
            cmd_palette_open: false,
            dismissed_slash: None,
            palette_query: String::new(),
            cmd_palette_selected: 0,
            attachments: Vec::new(),
            sessions: Vec::new(),
            active_session_id: None,
            history_open: false,
            dashboard_return: None,
            history_index: 0,
            history_offset: 0,
        }
    }

    pub fn with_sessions(mut self, sessions: Vec<AiSessionRecord>) -> Self {
        self.sessions = sessions;
        self
    }

    pub fn toggle_history(&mut self) {
        self.history_open = !self.history_open;
        if self.history_open {
            self.history_index = self
                .sessions
                .iter()
                .position(|r| Some(&r.id) == self.active_session_id.as_ref())
                .unwrap_or(0);
        }
    }

    pub fn move_history(&mut self, delta: isize) {
        self.history_index = self
            .history_index
            .saturating_add_signed(delta)
            .min(self.sessions.len().saturating_sub(1));
    }

    pub fn history_selection(&self) -> Option<usize> {
        (self.history_open && self.history_index < self.sessions.len())
            .then_some(self.history_index)
    }

    pub fn seek_history(&mut self, offset: usize, rows: usize) {
        let rows = rows.max(1);
        self.history_offset = offset.min(self.sessions.len().saturating_sub(rows));
        let end = (self.history_offset + rows).min(self.sessions.len());
        self.history_index = self.history_index.clamp(self.history_offset, end.saturating_sub(1));
    }

    pub fn history_viewport(&mut self, rows: usize) -> usize {
        self.move_history(0);
        let count = rows.max(1);
        self.history_offset = self
            .history_offset
            .min(self.history_index)
            .max((self.history_index + 1).saturating_sub(count))
            .min(self.sessions.len().saturating_sub(count));
        self.history_offset
    }

    pub fn archive_current_session(&mut self) -> bool {
        // A response can finish while the user is browsing older conversations.
        // Preserve their selection by ID when the archive moves the updated row.
        let selected = self
            .history_selection()
            .map(|idx| self.sessions[idx].id.clone());
        let model_name = self.conversation_model.clone().unwrap_or_else(|| self.model_label().into());
        let archived = upsert_session(
            &mut self.sessions,
            &mut self.active_session_id,
            &model_name,
            &self.messages,
        );
        if let Some(idx) = selected.and_then(|id| self.sessions.iter().position(|r| r.id == id)) {
            self.history_index = idx;
        }
        archived
    }

    pub fn load_session(&mut self, idx: usize) -> bool {
        let Some(rec) = self.sessions.get(idx).cloned() else {
            return false;
        };
        self.interrupt_before_reset();
        if !self.messages.is_empty() && self.active_session_id.as_deref() != Some(rec.id.as_str()) {
            self.archive_current_session();
        }
        self.park_draft();
        self.clear_conversation();
        self.conversation_model = Some(rec.model);
        self.messages = rec.messages;
        self.active_session_id = Some(rec.id);
        self.restore_draft();
        self.sync_md_cache();
        true
    }

    pub fn delete_session(&mut self, idx: usize) -> bool {
        if idx >= self.sessions.len() {
            return false;
        }
        let removed = self.sessions.remove(idx);
        if idx < self.history_index {
            self.history_index -= 1;
        }
        self.move_history(0);
        self.drafts.remove(&Some(removed.id.clone()));
        if self.active_session_id.as_deref() == Some(removed.id.as_str()) {
            self.clear_conversation();
            self.history_open = !self.sessions.is_empty();
        }
        true
    }

    pub fn models(&self, provider: &str) -> &[AgyModel] {
        match provider {
            "agy" => &self.agy_models,
            "codex" => &self.codex_models,
            _ => &[],
        }
    }

    pub fn effort_choices(&self, provider: &str, profile: &ModelProfile) -> Vec<(usize, AiEffort)> {
        let catalog = self.models(provider);
        AiEffort::ALL
            .into_iter()
            .enumerate()
            .filter(|(_, effort)| {
                catalog.iter().any(|m| {
                    let eligible = profile.model(provider).map_or_else(
                        || {
                            provider != "agy"
                                || m.variants.iter().any(|(_, id)| id.starts_with("gemini-"))
                        },
                        |id| m.contains(id),
                    );
                    eligible && m.supports(*effort)
                })
            })
            .collect()
    }

    pub fn select_agy_model(&mut self, idx: usize) {
        if let Some(model) = self.agy_models.get(idx) {
            self.profile.set_model("agy", Some(model));
        } else if idx == self.agy_models.len() {
            self.profile.set_model("agy", None);
        }
    }

    pub fn effort_label(&self, lang: crate::config::UiLanguage) -> &'static str {
        self.profile
            .effort(&self.cli_backend)
            .map_or(lang.pick("자동", "Auto"), |e| e.display_name())
    }

    pub fn model_label(&self) -> &str {
        if self.cli_backend == "codex" && self.profile.codex_model.is_none() {
            return "Codex";
        }
        self.localized_model_label(crate::config::UiLanguage::Ko)
    }

    pub fn localized_model_label(&self, lang: crate::config::UiLanguage) -> &str {
        match self.cli_backend.as_str() {
            "codex" => self
                .profile
                .codex_model
                .as_deref()
                .unwrap_or(lang.pick("자동", "Auto")),
            "agy" if self.agy_loading => lang.pick("조회 중…", "Loading…"),
            "agy" if self.agy_models.is_empty() => lang.pick("다시 조회", "Retry"),
            "agy" if self.profile.agy_id.is_empty() => lang.pick("자동", "Auto"),
            "agy" => self
                .agy_models
                .iter()
                .find(|m| m.contains(&self.profile.agy_id))
                .map_or(self.profile.agy_id.as_str(), |model| model.name.as_str()),
            id => crate::services::ai_backend::backend_display_name(id),
        }
    }

    #[cfg(test)]
    pub fn resolved_model_id(&self) -> Option<String> {
        if self.profile.model(&self.cli_backend).is_none() {
            return None;
        }
        crate::services::ai_backend::policy::select(
            &self.cli_backend,
            crate::services::ai_backend::policy::Task::Review,
            &self.profile,
            self.models(&self.cli_backend),
        )
        .ok()?
        .model
    }

    pub fn close_popups(&mut self) {
        self.selector = None;
        self.effort_menu_open = false;
        self.cmd_palette_open = false;
        self.cmd_palette_selected = 0;
    }

    pub fn is_waiting_auth_code(&self) -> bool {
        self.generating
            && matches!(
                self.auth_prompt.as_ref().map(|p| p.status),
                Some(AuthPromptStatus::WaitingCode)
            )
    }

    pub fn inspect_auth_output(&mut self, text: &str) -> bool {
        let Some((detected_url, hint)) = detect_auth_prompt(text) else {
            return false;
        };
        if let Some(ref mut existing) = self.auth_prompt {
            if let Some(u) = detected_url {
                existing.url = Some(u);
                existing.hint = hint;
            }
            if existing.status == AuthPromptStatus::CodeSent {
                existing.status = AuthPromptStatus::WaitingCode;
            }
        } else {
            self.auth_prompt = Some(AiAuthPrompt {
                url: detected_url,
                hint,
                status: if self.generating {
                    AuthPromptStatus::WaitingCode
                } else {
                    AuthPromptStatus::ProcessExited
                },
            });
        }
        true
    }

    pub fn mark_auth_code_sent(&mut self) {
        if let Some(ref mut prompt) = self.auth_prompt {
            prompt.status = AuthPromptStatus::CodeSent;
            prompt.hint = "인증 코드 전송됨 · 응답 대기 중...".to_string();
        }
    }

    pub fn mark_auth_process_exited(&mut self) {
        if let Some(ref mut prompt) = self.auth_prompt {
            prompt.status = AuthPromptStatus::ProcessExited;
            prompt.hint = "프로세스가 종료됨 · 터미널에서 로그인을 완료하세요".to_string();
        }
    }

    pub fn dismiss_auth_prompt(&mut self) {
        self.auth_prompt = None;
    }

    pub fn push_stderr(&mut self, gen_id: u64, text: &str) -> bool {
        if gen_id != self.gen_id || !self.generating {
            return false;
        }
        self.inspect_auth_output(text)
    }

    pub fn sync_md_cache(&mut self) {
        if self.md_cache.len() > self.messages.len() {
            self.md_cache.truncate(self.messages.len());
        }
        while self.md_cache.len() < self.messages.len() {
            let idx = self.md_cache.len();
            let parsed = if self.messages[idx].is_user {
                None
            } else {
                Some(parse_markdown(&self.messages[idx].content))
            };
            self.md_cache.push(parsed);
        }
    }

    pub fn has_active_stream_fade(&self) -> bool {
        let now = Instant::now();
        let active = |marks: &[StreamChunkMark]| {
            marks.last().is_some_and(|m| {
                now.duration_since(m.arrived_at).as_secs_f32() * 1000.0 < STREAM_FADE_MS + 20.0
            })
        };
        active(&self.stream_marks) || active(&self.last_msg_marks)
    }

    fn prune_expired_marks(marks: &mut Vec<StreamChunkMark>, now: Instant) {
        // 만료된 오래된 마크는 정리해 메모리 유지
        marks.retain(|m| {
            now.duration_since(m.arrived_at).as_secs_f32() * 1000.0 < STREAM_FADE_MS + 60.0
        });
    }

    fn slash_query(&self) -> bool {
        self.input.text.starts_with('/') && !self.input.text.contains(char::is_whitespace)
    }

    pub fn is_cmd_palette_visible(&self) -> bool {
        self.dashboard_return.is_none() && !self.history_open && self.selector.is_none() && !self.effort_menu_open
            && (self.cmd_palette_open
                || (self.slash_query() && self.dismissed_slash.as_ref() != Some(&self.input.text)
                    && self.palette_actions().next().is_some()))
    }

    pub fn toggle_cmd_palette(&mut self) {
        let visible = self.is_cmd_palette_visible();
        self.close_popups();
        self.cmd_palette_open = !visible;
        // Escape must hide automatic suggestions without modifying the draft.
        self.dismissed_slash = (visible && self.slash_query()).then(|| self.input.text.clone());
    }

    pub fn refresh_slash_query(&mut self) {
        let query = if self.slash_query() { self.input.text.as_str() } else { "" };
        if self.palette_query != query {
            self.palette_query.clear();
            self.palette_query.push_str(query);
            self.cmd_palette_selected = 0;
        }
        if self.dismissed_slash.as_ref().is_some_and(|q| q != &self.input.text) {
            self.dismissed_slash = None;
        }
    }

    /// Both the keyboard and the popup resolve the same filtered list.
    pub fn palette_actions(&self) -> impl Iterator<Item = ClickAction> + '_ {
        use crate::config::UiLanguage::{En, Ko};
        use crate::ui::ai_tab::quick_action;
        let query = if self.slash_query() {
            self.input.text[1..].to_lowercase()
        } else {
            String::new()
        };
        let q = query.clone();
        let commands = AI_SLASH_COMMANDS
            .iter()
            .enumerate()
            .filter(move |(_, (_, label, prefix))| {
                q.is_empty()
                    || prefix[1..].starts_with(&q)
                    || label.to_lowercase().contains(&q)
                    || quick_action(prefix, Ko).1.contains(&q)
                    || quick_action(prefix, En).1.to_lowercase().contains(&q)
            })
            .map(|(i, _)| ClickAction::AiQuickPrompt(i));
        let skills = self.catalog.skills.iter().enumerate()
            .filter(move |(_, name)| query.is_empty() || name.to_lowercase().contains(&query))
            .map(|(i, _)| ClickAction::AiInsertSkill(i));
        commands.chain(skills)
    }

    pub fn selected_palette_action(&self) -> Option<ClickAction> {
        self.palette_actions().take(self.cmd_palette_selected + 1).last()
    }

    pub fn move_in_palette(&mut self, delta: isize) {
        let len = self.palette_actions().count();
        if len != 0 {
            let current = self.cmd_palette_selected.min(len - 1);
            self.cmd_palette_selected = (current as isize + delta).rem_euclid(len as isize) as usize;
        }
    }

    pub fn page_palette(&mut self, delta: isize) {
        let last = self.palette_actions().count().saturating_sub(1) / Self::AI_PAGE_SIZE;
        let page = (self.cmd_palette_selected / Self::AI_PAGE_SIZE).min(last);
        let next = page.saturating_add_signed(delta).min(last);
        if next != page {
            self.cmd_palette_selected = next * Self::AI_PAGE_SIZE;
        }
    }

    pub fn insert_skill(&mut self, idx: usize, lang: crate::config::UiLanguage) {
        let Some(name) = self.catalog.skills.get(idx) else { return };
        let token = match self.cli_backend.as_str() {
            "codex" => format!("${name} "),
            "claude" | "agy" if !AI_SLASH_COMMANDS.iter().any(|cmd| &cmd.2[1..] == name) => {
                format!("/{name} ")
            }
            _ => match lang {
                crate::config::UiLanguage::Ko => format!("{name} 스킬을 사용해 주세요. "),
                crate::config::UiLanguage::En => format!("Use the {name} skill. "),
            }
        };
        // Preserve an existing quick command at the start so it still expands on send.
        let text = &self.input.text;
        let offset = text.split_once(' ').filter(|(prefix, _)| {
            AI_SLASH_COMMANDS.iter().any(|cmd| cmd.2 == *prefix)
        }).map_or(0, |(first, _)| first.len() + 1);
        let end = if self.slash_query() && self.palette_actions().any(|a| a == ClickAction::AiInsertSkill(idx)) {
            text.len()
        } else {
            offset
        };
        self.replace_prompt_range(offset..end, &token);
    }

    fn replace_prompt_range(&mut self, range: std::ops::Range<usize>, token: &str) {
        self.input.push_undo();
        self.input.text.replace_range(range, token);
        self.input.cursor = self.input.text.len();
        self.input.sel_anchor = None;
        self.manual_scroll_at = None;
        self.dismissed_slash = None;
        self.close_popups();
    }

    pub fn can_add_attachment(&self) -> bool {
        self.attachments.len() < 4
    }

    pub fn push_attachment(&mut self, att: AiAttachment) -> bool {
        if !self.can_add_attachment() {
            return false;
        }
        self.attachments.push(att);
        true
    }

    fn park_draft(&mut self) {
        self.drafts.retain(|id, _| {
            id.as_ref()
                .is_none_or(|id| self.sessions.iter().any(|r| &r.id == id))
        });
        if self.is_waiting_auth_code() {
            return;
        }
        if self.retry.is_some()
            || self.scroll > 0
            || !self.input.text.is_empty()
            || !self.attachments.is_empty()
        {
            self.drafts.insert(
                self.active_session_id.clone(),
                Draft {
                    input: std::mem::replace(&mut self.input, rice_input::InputBuffer::new()),
                    files: std::mem::take(&mut self.attachments),
                    scroll: self.input_scroll,
                    conversation_scroll: self.scroll,
                    retry: self.retry.take(),
                },
            );
        }
    }

    fn restore_draft(&mut self) {
        if let Some(draft) = self.drafts.remove(&self.active_session_id) {
            self.input = draft.input;
            self.attachments = draft.files;
            self.input_scroll = draft.scroll;
            self.scroll = draft.conversation_scroll;
            self.retry = draft.retry;
        }
    }

    pub fn new_conversation(&mut self) {
        self.park_draft();
        self.clear_conversation();
        self.restore_draft();
    }

    pub fn clear_conversation(&mut self) {
        self.panel = None;
        self.retry = None;
        self.pending_terminal_copy = None;
        self.input = rice_input::InputBuffer::new();
        self.dismissed_slash = None;
        self.input_scroll = 0.0;
        self.manual_scroll_at = None;
        self.generating = false;
        self.gen_id = self.gen_id.wrapping_add(1);
        self.conversation_model = None;
        self.messages.clear();
        self.md_cache.clear();
        self.streaming.clear();
        self.stream_marks.clear();
        self.last_msg_marks.clear();
        self.error.clear();
        self.auth_prompt = None;
        self.scroll = 0;
        self.active_session_id = None;
        self.history_open = false;
        self.attachments.clear();
        self.close_popups();
    }

    pub fn apply_quick_prompt(&mut self, idx: usize) {
        let Some(&(_, _, prefix)) = AI_SLASH_COMMANDS.get(idx) else {
            return;
        };
        let text = &self.input.text;
        // Complete a partial command, or replace only a known command prefix.
        let end = if self.slash_query() && self.palette_actions().any(|a| a == ClickAction::AiQuickPrompt(idx)) {
            text.len()
        } else if let Some((first, _)) = text.split_once(' ')
            && AI_SLASH_COMMANDS.iter().any(|cmd| cmd.2 == first)
        {
            first.len() + 1
        } else {
            0
        };
        self.replace_prompt_range(0..end, &format!("{prefix} "));
    }

    pub fn cancel_streaming(&mut self) {
        self.gen_id = self.gen_id.wrapping_add(1);
        self.interrupt_before_reset();
    }

    // Switching conversations invalidates gen_id in clear_conversation.
    // Save partial text before archiving the previous conversation.
    pub fn interrupt_before_reset(&mut self) {
        if !self.generating {
            return;
        }
        if let Some(meta) = self
            .messages
            .last_mut()
            .filter(|m| m.is_user)
            .and_then(|m| m.meta.as_mut())
        {
            meta.incomplete = true;
        }
        self.generating = false;
        self.auth_prompt = None;
        let partial = self.streaming.trim().to_string();
        if !partial.is_empty() {
            self.messages.push(ChatMessage {
                meta: self.reply_meta(true, None),
                model: self.conversation_model.clone(),
                is_user: false,
                content: format!("{partial}\n[중단됨]"),
            });
            self.sync_md_cache();
        }
        self.streaming.clear();
        self.stream_marks.clear();
        self.last_msg_marks.clear();
    }

    pub fn push_chunk(&mut self, gen_id: u64, text: &str) -> bool {
        if gen_id != self.gen_id || !self.generating {
            return false;
        }
        let detected_auth = self.inspect_auth_output(text);
        if !detected_auth
            && !text.trim().is_empty()
            && matches!(
                self.auth_prompt.as_ref().map(|p| p.status),
                Some(AuthPromptStatus::CodeSent)
            )
        {
            self.auth_prompt = None;
        }
        self.streaming.push_str(text);
        if !text.is_empty() {
            let now = Instant::now();
            Self::prune_expired_marks(&mut self.stream_marks, now);
            self.stream_marks.push(StreamChunkMark {
                bytes: text.len(),
                arrived_at: now,
            });
        }
        true
    }

    fn reply_meta(&self, incomplete: bool, report: Option<Report>) -> Option<Box<MessageMeta>> {
        let route = self.messages.last()?.meta.as_ref()?.route.clone();
        Some(Box::new(MessageMeta {
            route,
            files: vec![],
            incomplete,
            report,
        }))
    }

    #[cfg(test)]
    pub fn finish_stream(&mut self, gen_id: u64, ok: bool, err: Option<String>) -> bool {
        self.complete(gen_id, ok, err, Report::default())
    }

    pub fn complete(&mut self, gen_id: u64, ok: bool, err: Option<String>, report: Report) -> bool {
        if gen_id != self.gen_id || !self.generating {
            return false;
        }
        self.generating = false;
        let out = self.streaming.trim().to_string();
        self.streaming.clear();
        self.last_msg_marks = std::mem::take(&mut self.stream_marks);
        if ok {
            self.auth_prompt = None;
        } else {
            if let Some(ref e) = err {
                self.inspect_auth_output(e);
            }
            self.mark_auth_process_exited();
        }
        let lang = crate::config::UiLanguage::current();
        if !ok {
            if let Some(last) = self.messages.last_mut().filter(|m| m.is_user)
                && let Some(meta) = last.meta.as_mut()
            {
                meta.incomplete = true;
                if out.is_empty() {
                    meta.report = Some(report.clone());
                }
                let draft = (last.content.clone(), meta.files.clone());
                if self.input.text.is_empty() && self.attachments.is_empty() {
                    self.input.text = draft.0;
                    self.input.cursor = self.input.text.len();
                    self.attachments = draft.1;
                } else {
                    self.retry = Some(draft);
                }
            }
            let reason = err.unwrap_or_else(|| lang.pick("응답 실패", "Request failed").into());
            self.error = format!(
                "{reason}\n{}",
                lang.pick(
                    "입력과 첨부를 확인한 뒤 다시 전송하세요.",
                    "Review the draft and attachments before resending."
                )
            );
            self.last_msg_marks.clear();
        }
        if !out.is_empty() {
            self.messages.push(ChatMessage {
                meta: self.reply_meta(!ok, Some(report)),
                model: self.conversation_model.clone(),
                is_user: false,
                content: if ok {
                    out
                } else {
                    format!("{out}\n{}", lang.pick("[미완료]", "[Incomplete]"))
                },
            });
            self.sync_md_cache();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ai_stream_lifecycle_and_stale_gen_ignored() {
        let mut ai = AiState::new("gemini".to_string());
        ai.gen_id = 2;
        ai.generating = true;

        assert!(!ai.push_chunk(1, "stale"));
        assert!(ai.push_chunk(2, "hello "));
        assert!(ai.push_chunk(2, "world"));
        assert!(ai.finish_stream(2, true, None));
        assert!(!ai.generating);
        assert_eq!(ai.messages.len(), 1);
        assert_eq!(ai.messages[0].content, "hello world");

        ai.agy_models = crate::services::ai_backend::parse_agy_models("foo-high\tFoo (High)");
        ai.select_agy_model(0);
        assert_eq!(ai.resolved_model_id(), None);
        ai.cli_backend = "agy".into();
        assert_eq!(ai.resolved_model_id().as_deref(), Some("foo-high"));
        ai.agy_models.clear();
        assert_eq!(ai.resolved_model_id(), None);
        ai.clear_conversation();
        assert!(ai.messages.is_empty());
    }

    #[test]
    fn switching_conversations_isolates_files_and_rejects_old_chunks() {
        let mut ai = AiState::new("agy".into());
        ai.messages.push(ChatMessage {
            meta: None,
            model: None,
            is_user: true,
            content: "history".into(),
        });
        assert!(ai.archive_current_session());
        ai.new_conversation();
        ai.input.text = "unsent".into();
        ai.push_attachment(AiAttachment {
            kind: AttachmentKind::FullText,
            label: "a".into(),
            content: "private".into(),
        });
        ai.new_conversation();
        assert_eq!(ai.input.text, "unsent");
        let old = ai.gen_id;
        assert!(ai.load_session(0));
        assert!(!ai.push_chunk(old, "late"));
        assert!(ai.input.text.is_empty());
        assert!(ai.attachments.is_empty());
        ai.input.text = "second".into();
        ai.new_conversation();
        assert_eq!(ai.input.text, "unsent");
        assert_eq!(ai.attachments.len(), 1);
        assert!(ai.load_session(0));
        assert_eq!(ai.input.text, "second");
        assert!(ai.attachments.is_empty());
    }

    #[test]
    fn late_reply_keeps_the_highlight_on_the_same_history_item() {
        let mut ai = AiState::new("codex".into());
        for title in ["first", "second"] {
            ai.new_conversation();
            ai.messages.push(ChatMessage {
                meta: None,
                model: None,
                is_user: true,
                content: title.into(),
            });
            assert!(ai.archive_current_session());
        }
        ai.new_conversation();
        ai.toggle_history();
        ai.move_history(1);
        ai.messages.push(ChatMessage {
            meta: None,
            model: None,
            is_user: false,
            content: "late reply".into(),
        });
        assert!(ai.archive_current_session());
        assert_eq!(ai.sessions[ai.history_selection().unwrap()].title, "first");
        assert_eq!(ai.sessions[0].model, "Codex");
    }

    #[test]
    fn history_selection_stays_visible_without_scrolling_the_conversation() {
        let mut ai = AiState::new("agy".into());
        ai.sessions = (0..10)
            .map(|n| AiSessionRecord {
                id: n.to_string(),
                title: n.to_string(),
                model: "test".into(),
                updated_at: 0,
                messages: vec![],
            })
            .collect();
        ai.active_session_id = Some("8".into());
        ai.scroll = 13;
        ai.toggle_history();
        assert_eq!(ai.history_selection(), Some(8));
        assert_eq!(ai.history_viewport(3), 6);
        ai.move_history(1);
        assert_eq!(ai.history_viewport(3), 7);
        ai.delete_session(9);
        assert_eq!(ai.history_selection(), Some(8));
        assert_eq!(ai.history_viewport(3), 6);
        ai.move_history(-100);
        assert_eq!(ai.history_viewport(3), 0);
        ai.seek_history(6, 3);
        assert_eq!(ai.history_viewport(3), 6);
        assert_eq!(ai.history_selection(), Some(6));
        ai.seek_history(5, 3);
        assert_eq!(ai.history_selection(), Some(6));
        ai.seek_history(0, 3);
        assert_eq!(ai.history_selection(), Some(2));
        assert_eq!(ai.active_session_id.as_deref(), Some("8"));
        ai.toggle_history();
        assert_eq!(ai.history_selection(), None);
        assert_eq!(ai.scroll, 13);
        assert!(ai.load_session(0));
        assert_eq!(ai.scroll, 0);
        assert!(ai.load_session(8));
        assert_eq!(ai.scroll, 13);
    }

    #[test]
    fn push_attachment_enforces_limit_and_preserves_snapshots() {
        let mut ai = AiState::new("agy".into());
        for i in 0..4 {
            assert!(ai.can_add_attachment());
            assert!(ai.push_attachment(AiAttachment {
                kind: AttachmentKind::FullText,
                label: format!("f{i}.txt"),
                content: format!("body-{i}"),
            }));
        }
        assert!(!ai.can_add_attachment());
        assert!(!ai.push_attachment(AiAttachment {
            kind: AttachmentKind::FullText,
            label: "f4.txt".into(),
            content: "overflow".into(),
        }));
        assert_eq!(ai.attachments.len(), 4);

        let msg = ChatMessage {
            is_user: true,
            model: None,
            content: "코드 리뷰해줘".into(),
            meta: Some(Box::new(MessageMeta {
                route: crate::services::ai_backend::policy::Selection::default_for(
                    "agy",
                    crate::services::ai_backend::policy::Task::Review,
                ),
                files: std::mem::take(&mut ai.attachments),
                incomplete: false,
                report: None,
            })),
        };
        let expanded = msg.body();
        assert!(expanded.starts_with("코드 리뷰해줘\n\n[Attached: f0.txt]\nbody-0"));
        assert!(expanded.contains("[Attached: f3.txt]\nbody-3"));
        assert!(!expanded.contains("f4.txt"));
        assert!(ai.attachments.is_empty());
    }

    #[test]
    fn detects_oauth_url_and_code_prompt_with_ansi_escapes() {
        let raw = "\x1b[33mPlease visit:\x1b[0m https://accounts.google.com/o/oauth2/v2/auth?client_id=abc&scope=openid\nEnter authorization code: ";
        let detected = detect_auth_prompt(raw).expect("should detect oauth prompt");
        assert_eq!(
            detected.0.as_deref(),
            Some("https://accounts.google.com/o/oauth2/v2/auth?client_id=abc&scope=openid")
        );

        let code_only = "Paste the verification code here:";
        let detected2 = detect_auth_prompt(code_only).expect("should detect keyword");
        assert_eq!(detected2.0, None);

        assert!(detect_auth_prompt("Normal assistant response about Rust ownership.").is_none());
    }

    #[test]
    fn auth_prompt_lifecycle_across_stderr_stdin_and_completion() {
        let mut ai = AiState::new("agy".to_string());
        ai.gen_id = 5;
        ai.generating = true;

        assert!(ai.push_stderr(
            5,
            "Open this URL: https://accounts.google.com/o/oauth2/auth?code=1\nEnter code: "
        ));
        assert!(ai.is_waiting_auth_code());
        assert_eq!(
            ai.auth_prompt.as_ref().and_then(|p| p.url.as_deref()),
            Some("https://accounts.google.com/o/oauth2/auth?code=1")
        );

        ai.mark_auth_code_sent();
        assert!(!ai.is_waiting_auth_code());
        assert_eq!(
            ai.auth_prompt.as_ref().map(|p| p.status),
            Some(AuthPromptStatus::CodeSent)
        );

        // Real assistant output dismisses the CodeSent banner
        assert!(ai.push_chunk(5, "안녕하세요! 인증이 완료되었습니다."));
        assert!(ai.auth_prompt.is_none());

        // Non-ok finish with auth error keeps fallback banner in ProcessExited state
        ai.gen_id = 6;
        ai.generating = true;
        assert!(ai.finish_stream(
            6,
            false,
            Some("Authentication required: https://auth.example.com/oauth/login".into())
        ));
        let prompt = ai
            .auth_prompt
            .as_ref()
            .expect("fallback auth prompt expected");
        assert_eq!(prompt.status, AuthPromptStatus::ProcessExited);
        assert_eq!(
            prompt.url.as_deref(),
            Some("https://auth.example.com/oauth/login")
        );
    }
}
