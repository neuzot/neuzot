pub mod routing;
use std::sync::{Arc, atomic::AtomicU32};

use crate::services::translate_provider::{detect_target_lang, should_use_deep_translate};
use crate::popup_config::PopupTranslateConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranslateMode {
    Auto,
    Fast,
    Papago,
    Deep,
    Wiki,
}

impl TranslateMode {
    pub fn parse_or_default(s: &str) -> Self {
        match s {
            "fast" => Self::Fast,
            "papago" => Self::Papago,
            "deep" => Self::Deep,
            "wiki" => Self::Wiki,
            _ => Self::Auto,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Fast => "fast",
            Self::Papago => "papago",
            Self::Deep => "deep",
            Self::Wiki => "wiki",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::Fast,
            Self::Fast => Self::Papago,
            Self::Papago => Self::Deep,
            Self::Deep => Self::Wiki,
            Self::Wiki => Self::Auto,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Fast => "Google",
            Self::Papago => "Papago",
            Self::Deep => "LLM",
            Self::Wiki => "Wiki",
        }
    }

    pub fn drawer_label(self) -> &'static str {
        match self {
            Self::Auto => "엔진: Auto",
            Self::Fast => "엔진: Google",
            Self::Papago => "엔진: Papago",
            Self::Deep => "엔진: LLM",
            Self::Wiki => "Wiki",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetLang {
    Auto,
    En,
    Ko,
    Ja,
}

impl TargetLang {
    pub fn parse_or_default(s: &str) -> Self {
        match s {
            "en" => Self::En,
            "ko" => Self::Ko,
            "ja" => Self::Ja,
            _ => Self::Auto,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::En => "en",
            Self::Ko => "ko",
            Self::Ja => "ja",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::En,
            Self::En => Self::Ko,
            Self::Ko => Self::Ja,
            Self::Ja => Self::Auto,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::En => "EN",
            Self::Ko => "KO",
            Self::Ja => "JA",
        }
    }

    pub fn drawer_label(self) -> &'static str {
        match self {
            Self::Auto => "자동",
            Self::En => "영어",
            Self::Ko => "한국어",
            Self::Ja => "일본어",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranslateTone {
    Default,
    Formal,
    Tech,
    Casual,
}

impl TranslateTone {
    pub fn english_label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Formal => "Formal",
            Self::Tech => "Technical",
            Self::Casual => "Concise",
        }
    }

    pub fn parse_or_default(s: &str) -> Self {
        match s {
            "formal" => Self::Formal,
            "tech" => Self::Tech,
            "casual" => Self::Casual,
            _ => Self::Default,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Formal => "formal",
            Self::Tech => "tech",
            Self::Casual => "casual",
        }
    }

    pub fn cycle(self) -> Self {
        match self {
            Self::Default => Self::Formal,
            Self::Formal => Self::Tech,
            Self::Tech => Self::Casual,
            Self::Casual => Self::Default,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Default => "기본",
            Self::Formal => "격식",
            Self::Tech => "개발",
            Self::Casual => "간결",
        }
    }

    pub fn drawer_label(self) -> &'static str {
        match self {
            Self::Default => "말투: 기본",
            Self::Formal => "말투: 격식",
            Self::Tech => "말투: 개발",
            Self::Casual => "말투: 간결",
        }
    }
}

/// Unified translation target & engine-mode policy shared by drawer and popup.
pub struct TranslatePolicy;

impl TranslatePolicy {
    pub fn resolve_target(force: TargetLang, text: &str) -> String {
        match force {
            TargetLang::Auto => detect_target_lang(text).to_string(),
            other => other.as_str().to_string(),
        }
    }

    pub fn resolve_mode(
        requested: TranslateMode,
        alt_mode: bool,
        has_glossary: bool,
        tone: TranslateTone,
        _target: &str,
        text: &str,
    ) -> String {
        match requested {
            TranslateMode::Fast => "fast".to_string(),
            TranslateMode::Papago => "papago".to_string(),
            TranslateMode::Deep => "deep".to_string(),
            TranslateMode::Wiki => "wiki".to_string(),
            _ => {
                if alt_mode
                    || has_glossary
                    || tone != TranslateTone::Default
                    || should_use_deep_translate(text)
                {
                    "deep".to_string()
                } else {
                    "fast".to_string()
                }
            }
        }
    }
}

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
    pub popup_cfg: PopupTranslateConfig,
}

impl TranslateState {
    pub fn new(
        history: Vec<(String, String, String)>,
        glossary: Vec<(String, String)>,
        popup_cfg: PopupTranslateConfig,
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
            popup_cfg,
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
        self.history.truncate(50);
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

    pub fn cycle_popup_mode(&mut self) {
        self.popup_cfg.mode = TranslateMode::parse_or_default(&self.popup_cfg.mode)
            .cycle()
            .as_str()
            .to_string();
    }

    pub fn cycle_popup_target(&mut self) {
        self.popup_cfg.target = TargetLang::parse_or_default(&self.popup_cfg.target)
            .cycle()
            .as_str()
            .to_string();
    }

    pub fn cycle_popup_tone(&mut self) {
        self.popup_cfg.tone = TranslateTone::parse_or_default(&self.popup_cfg.tone)
            .cycle()
            .as_str()
            .to_string();
    }

    pub fn cycle_popup_size(&mut self) {
        let nw = match self.popup_cfg.width {
            w if w < 640 => 640,
            w if w < 800 => 800,
            w if w < 1000 => 1000,
            _ => 480,
        };
        self.popup_cfg.width = nw;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translate_policy_auto_upgrades_to_deep_when_needed() {
        assert_eq!(
            TranslatePolicy::resolve_mode(
                TranslateMode::Auto,
                false,
                false,
                TranslateTone::Default,
                "ko",
                "hello world"
            ),
            "fast"
        );
        assert_eq!(
            TranslatePolicy::resolve_mode(
                TranslateMode::Auto,
                true,
                false,
                TranslateTone::Default,
                "ko",
                "hello"
            ),
            "deep"
        );
        assert_eq!(
            TranslatePolicy::resolve_mode(
                TranslateMode::Auto,
                false,
                true,
                TranslateTone::Default,
                "ko",
                "hello"
            ),
            "deep"
        );
        assert_eq!(
            TranslatePolicy::resolve_mode(
                TranslateMode::Auto,
                false,
                false,
                TranslateTone::Tech,
                "ko",
                "hello"
            ),
            "deep"
        );
        assert_eq!(
            TranslatePolicy::resolve_mode(
                TranslateMode::Papago,
                true,
                true,
                TranslateTone::Formal,
                "ko",
                "hello"
            ),
            "papago"
        );
    }

    #[test]
    fn history_dedup_and_glossary_crud() {
        let mut st = TranslateState::new(vec![], vec![], PopupTranslateConfig::default());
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
