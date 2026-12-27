pub mod routing;
use std::sync::{Arc, atomic::AtomicU32};

use neuzot_translation::{TargetLang, TranslateMode, TranslateTone, store::MAX_TRANSLATE_HISTORY};

pub struct TranslateState {
    pub setup: routing::Setup,
    pub last_run: Option<(
        crate::services::ai_backend::policy::Selection,
        crate::services::ai_backend::execution::Report,
    )>,
    pub selection: Option<crate::services::ai_backend::policy::Selection>,
    pub result: String,
    pub error: String,
    pub force_mode: TranslateMode,
    pub active_mode: String,
    pub target_lang: String,
    pub force_target: TargetLang,
    pub tone: TranslateTone,
    pub alt_mode: bool,
    pub running: bool,
    pub pending_source: Option<String>,
    pub gen_id: u64,
    pub pid: Arc<AtomicU32>,
    pub scroll: usize,
    pub input_scroll: f32,
    pub input_scroll_max: f32,
    pub manual_scroll: bool,
    pub last_cursor: Option<(usize, usize, usize)>,
    /// Visible settings/history bounds in logical coordinates (x, y, width, height).
    pub panel_rect: Option<[f32; 4]>,
    pub input: rice_input::InputBuffer,
    pub history: Vec<(String, String, String)>,
    pub history_page: usize,
    pub glossary: Vec<(String, String)>,
    pub history_open: bool,
    pub settings_open: bool,
    pub glossary_open: bool,
    pub glossary_offset: usize,
}

impl TranslateState {
    pub fn new(
        history: Vec<(String, String, String)>,
        glossary: Vec<(String, String)>,
    ) -> Self {
        Self {
            setup: routing::Setup {
                backend: crate::services::ai_backend::DEFAULT_BACKEND_ID.into(),
                ..Default::default()
            },
            selection: None,
            last_run: None,
            result: String::new(),
            error: String::new(),
            force_mode: TranslateMode::Auto,
            active_mode: "fast".to_string(),
            target_lang: "ko".to_string(),
            force_target: TargetLang::Auto,
            tone: TranslateTone::Default,
            alt_mode: false,
            running: false,
            pending_source: None,
            gen_id: 0,
            pid: Arc::new(AtomicU32::new(0)),
            scroll: 0,
            input_scroll: 0.0,
            input_scroll_max: 0.0,
            manual_scroll: false,
            last_cursor: None,
            panel_rect: None,
            input: rice_input::InputBuffer::new(),
            history,
            history_page: 0,
            glossary,
            history_open: false,
            settings_open: false,
            glossary_open: false,
            glossary_offset: 0,
        }
    }

    pub fn with_preferences(mut self) -> Self {
        self.setup = routing::Setup::load();
        self.force_mode = TranslateMode::parse_or_default(
            &crate::config::load_app_config()
                .translate
                .drawer_mode
                .unwrap_or_default(),
        );
        self
    }

    pub fn invalidate_request(&mut self) {
        self.selection = None;
        self.last_run = None;
        self.running = false;
        self.pending_source = None;
        self.gen_id = self.gen_id.wrapping_add(1);
    }

    pub fn record_history(&mut self, src: &str, res: &str, lang: &str) -> bool {
        let hsrc = src.trim().to_string();
        let hres = res.trim().to_string();
        if hsrc.is_empty() || hres.is_empty() {
            return false;
        }
        let hlang = lang.to_string();
        self.history.retain(|(s, _, l)| !(s == &hsrc && l == &hlang));
        self.history.insert(0, (hsrc, hres, hlang));
        self.history.truncate(MAX_TRANSLATE_HISTORY);
        self.history_page = 0;
        true
    }

    pub fn set_history_page(&mut self, page: usize) {
        let total_pages = self.history.len().div_ceil(5);
        self.history_page = page.min(total_pages.saturating_sub(1));
    }

    pub fn add_glossary_current(&mut self) -> bool {
        if self.running || !self.error.is_empty() {
            return false;
        }
        let gsrc = self.input.text.trim().to_string();
        let gdst = self.result.trim().to_string();
        if gsrc.is_empty() || gdst.is_empty() {
            return false;
        }
        self.glossary.retain(|(s, _)| s != &gsrc);
        self.glossary.insert(0, (gsrc, gdst));
        true
    }

    pub fn remove_glossary(&mut self, idx: usize) -> bool {
        if idx < self.glossary.len() {
            self.glossary.remove(idx);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_dedup_and_glossary_crud() {
        let mut st = TranslateState::new(vec![], vec![]);
        assert!(st.record_history("hello", "안녕", "ko"));
        assert!(st.record_history("world", "세계", "ko"));
        assert!(st.record_history("hello", "안녕하세요", "ko"));
        assert_eq!(st.history.len(), 2);
        assert_eq!(st.history[0], ("hello".into(), "안녕하세요".into(), "ko".into()));

        st.input.text = "drawer".into();
        st.result = "드로어".into();
        assert!(st.add_glossary_current());
        assert_eq!(st.glossary.len(), 1);
        assert!(st.remove_glossary(0));
        assert!(st.glossary.is_empty());
    }
}
