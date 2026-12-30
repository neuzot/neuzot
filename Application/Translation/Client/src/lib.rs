//! Bind the provider's value types to Translation1. Native editing and
//! review presentation are available only to shell UI consumers.
pub use neuzot_translation_protocol as ipc;
pub mod policy;
pub mod preferences;
#[cfg(feature = "ui")]
pub mod remote;
pub mod routing;
#[cfg(feature = "ui")]
mod workflow;

use neuzot_llm::Report;
use routing::{Plan, Setup};

pub type Draft = ipc::stream::Draft<Setup>;
pub type Frame = ipc::stream::Frame<Plan, Setup, Report>;
pub type Event = ipc::Event<Setup, Plan, Report>;

#[cfg(feature = "ui")]
use neuzot_translation::{
    TranslateMode, document::Document,
    library::{self, Edit, Glossary, History, HistoryPage, Updated},
};
#[cfg(feature = "ui")]
use {neuzot_llm::AvailableModel, policy::Selection};
#[cfg(feature = "ui")]
pub use workflow::Completion;

#[cfg(feature = "ui")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Settings,
    History,
    Glossary,
}

#[cfg(feature = "ui")]
/// A one-shot mode can differ from both the drawer preference and the
/// resolved provider. Keep one original draft in the state for this job.
pub struct Review {
    pub plan: routing::Plan,
    generation: u64,
    mode: TranslateMode,
}

#[cfg(feature = "ui")]
impl Review {
    fn new(state: &TranslateState, plan: Box<routing::Plan>) -> Box<Self> {
        Box::new(Self {
            plan: *plan,
            generation: state.document.generation(),
            mode: state.document.force_mode,
        })
    }

    fn current(&self, state: &TranslateState) -> bool {
        let Some(draft) = &state.pending_draft else { return false };
        let doc = &state.document;
        doc.matches_review(self.generation, &draft.source)
            && doc.force_mode == self.mode
            && draft.source == self.plan.req.source_text
            && draft.source == state.input.text.trim()
            && draft.setup == state.setup
            && draft.target == doc.force_target.as_str()
            && draft.tone == doc.tone.as_str()
            && draft.alt == doc.alt_mode
    }
}

#[cfg(feature = "ui")]
pub struct TranslateState {
    document: Document,
    setup: routing::Setup,
    catalog: Vec<AvailableModel>,
    catalog_load: preferences::CatalogLoad,
    last_run: Option<(Selection, Report)>,
    selection: Option<Selection>,
    pending_draft: Option<Box<remote::Draft>>,
    job: remote::Job,
    writes: preferences::Writes,
    pub scroll: usize,
    pub input_scroll: f32,
    pub input_scroll_max: f32,
    pub manual_scroll: bool,
    pub last_cursor: Option<(usize, usize, usize)>,
    /// Visible settings/history bounds in logical coordinates (x, y, width, height).
    pub panel_rect: Option<[f32; 4]>,
    input: rice_input::InputBuffer,
    history: History,
    history_page: usize,
    glossary: Glossary,
    pub history_open: bool,
    pub settings_open: bool,
    pub glossary_open: bool,
    glossary_offset: usize,
}

#[cfg(feature = "ui")]
impl TranslateState {
    pub fn new(history: History, glossary: Glossary) -> Self {
        Self {
            setup: routing::Setup {
                backend: neuzot_llm::DEFAULT_BACKEND_ID.into(),
                ..Default::default()
            },
            catalog: Vec::new(),
            catalog_load: Default::default(),
            selection: None,
            last_run: None,
            document: Document::default(),
            pending_draft: None,
            job: remote::Job::default(),
            writes: Default::default(),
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

    pub fn document(&self) -> &Document { &self.document }
    pub fn setup(&self) -> &routing::Setup { &self.setup }
    pub fn last_run(&self) -> Option<&(Selection, Report)> { self.last_run.as_ref() }
    pub fn input(&self) -> &rice_input::InputBuffer { &self.input }
    pub fn editor(&mut self) -> &mut rice_input::InputBuffer { &mut self.input }
    pub fn history_page(&self) -> usize { self.history_page }
    pub fn glossary_len(&self) -> usize { self.glossary.len() }

    pub fn replace_input(&mut self, source: String) {
        // Undo, selection and preedit belong to the preceding document.
        self.input = rice_input::InputBuffer::new();
        self.input.cursor = source.len();
        self.input.text = source;
        self.input_scroll = 0.0;
        self.manual_scroll = false;
        self.last_cursor = None;
    }

    pub fn clear(&mut self) {
        self.invalidate_request();
        self.replace_input(String::new());
        self.document.clear();
        self.scroll = 0;
    }

    pub fn swap(&mut self) -> bool {
        let Some(source) = self.document.swap() else { return false };
        self.replace_input(source);
        true
    }

    /// Glossary overlays settings. Back returns to the panel beneath it.
    pub fn panel(&self) -> Option<Panel> {
        if self.glossary_open {
            Some(Panel::Glossary)
        } else if self.settings_open {
            Some(Panel::Settings)
        } else if self.history_open && !self.history.is_empty() {
            Some(Panel::History)
        } else {
            None
        }
    }

    pub fn toggle_panel(&mut self, panel: Panel) -> bool {
        match panel {
            Panel::History => {
                self.history_open = !self.history_open && !self.history.is_empty();
                self.settings_open = false;
            }
            Panel::Settings => {
                self.settings_open = !self.settings_open;
                self.history_open = false;
            }
            Panel::Glossary => self.glossary_open = !self.glossary_open,
        }
        self.panel() == Some(panel)
    }

    pub fn scroll_by(&mut self, delta: isize) -> bool {
        match self.panel() {
            Some(Panel::Glossary) => {
                self.glossary_offset = self.glossary_offset.saturating_add_signed(delta);
            }
            Some(Panel::Settings) => return false,
            Some(Panel::History) => self.history_page = self.history_view().step(delta.signum()),
            None => self.scroll = self.scroll.saturating_add_signed(2 * delta.signum()),
        }
        true
    }

    pub fn apply_library(&mut self, update: Updated) {
        match update {
            Updated::History(items) => {
                self.history = items;
                self.set_history_page(self.history_page);
                if self.history.is_empty() { self.history_open = false; }
            }
            Updated::Glossary(items) => {
                self.glossary = items;
                self.glossary_offset = self.glossary_offset.min(self.glossary.len().saturating_sub(1));
            }
        }
    }

    pub fn history_view(&self) -> HistoryPage<'_> {
        HistoryPage::new(&self.history, self.history_page)
    }

    pub fn set_history_page(&mut self, page: usize) {
        self.history_page = HistoryPage::new(&self.history, page).current;
    }

    pub fn pick_history(&mut self, index: usize) -> bool {
        let Some((source, result, language)) = self.history.get(index).cloned() else { return false };
        self.invalidate_request();
        self.history_open = false;
        self.document.use_history(&source, result, language);
        self.replace_input(source);
        self.scroll = 0;
        true
    }

    pub fn glossary_rows(&mut self, capacity: usize) -> impl Iterator<Item = (usize, &str, &str)> {
        let rows = library::glossary_rows(&self.glossary, self.glossary_offset, capacity);
        self.glossary_offset = rows.start;
        let items = &self.glossary;
        rows.map(move |index| {
            let (source, translation) = &items[index];
            (index, source.as_str(), translation.as_str())
        })
    }

    pub fn remove_term(&self, index: usize) -> Option<Edit> {
        Edit::remove(&self.glossary, index)
    }

    pub fn glossary_edit(&self) -> Option<Edit> {
        self.document.glossary_edit(&self.input.text, &self.glossary)
    }
}
