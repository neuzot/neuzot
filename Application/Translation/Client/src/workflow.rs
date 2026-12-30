//! Bind the native editor to one Translation1 job. Approval stays on that
//! job's private stream. A generic hosted view cannot reach this API.
use super::{Review, TranslateState, preferences, remote, routing};
use super::remote::TranslationEvent;
use neuzot_config::language::UiLanguage;
use neuzot_llm::Report;
use neuzot_translation::{TranslateMode, document::{MAX_RESULT, MAX_SOURCE}, library::Edit};
use smithay_client_toolkit::reexports::calloop::channel::Sender;

pub struct Completion {
    pub record: Option<Edit>,
}

impl TranslateState {
    pub fn invalidate_request(&mut self) {
        self.job.cancel();
        self.selection = None;
        self.last_run = None;
        self.pending_draft = None;
        self.document.invalidate();
    }

    pub fn cancel_pending(&mut self) {
        if self.document.pending() { self.invalidate_request(); }
    }

    pub fn cancel_review(&mut self) {
        if !self.document.running() { self.cancel_pending(); }
    }

    fn draft(&self, requested_mode: Option<TranslateMode>) -> Box<remote::Draft> {
        let doc = &self.document;
        Box::new(remote::Draft {
            target: doc.force_target.as_str().into(),
            source: self.input.text.trim().to_owned(),
            mode: requested_mode.unwrap_or(doc.force_mode).as_str().into(),
            tone: doc.tone.as_str().into(),
            alt: doc.alt_mode,
            use_glossary: true,
            wiki_context: String::new(),
            browser_context: None,
            setup: self.setup.clone(),
        })
    }

    /// The reducer emits only a generation. Recheck it before opening a
    /// worker so replacing the draft cannot dispatch an old side effect.
    pub fn request(&mut self, mode: Option<TranslateMode>, lang: UiLanguage) -> Option<u64> {
        if self.input.text.trim().len() > MAX_SOURCE || self.writes.provider_pending() {
            self.invalidate_request();
            self.document.clear();
            self.document.fail(if self.writes.provider_pending() {
                lang.pick("번역 설정을 저장 중입니다. 잠시 후 다시 시도하세요.",
                    "Saving translation settings. Try again shortly.")
            } else {
                routing::Problem::TooLong.message(lang)
            }.into());
            return None;
        }
        let draft = self.draft(mode);
        if self.pending_draft.as_ref() == Some(&draft) { return None; }
        self.invalidate_request();
        self.scroll = 0;
        self.document.prepare(&draft.source);
        if !self.document.preparing() { return None; }
        self.pending_draft = Some(draft);
        Some(self.document.generation())
    }

    pub fn prepare(&mut self, generation: u64, tx: Sender<TranslationEvent>) {
        // The save effect precedes the prepare effect. The last confirmed
        // mode write will wake this draft, unless it has been superseded.
        if self.writes.mode.is_some() { return; }
        if generation == self.document.generation() && self.document.preparing()
            && let Some(draft) = &self.pending_draft
        {
            if draft.source != self.input.text.trim() || draft.setup != self.setup {
                self.cancel_review();
                return;
            }
            self.job.prepare(generation, draft.clone(), tx);
        }
    }

    pub fn ready(
        &mut self, generation: u64, draft: Box<remote::Draft>, plan: Box<routing::Plan>,
        visible: bool, lang: UiLanguage,
    ) -> Option<Box<Review>> {
        if !self.document.review(generation) { return None; }
        let review = Review::new(self, plan);
        if !visible || self.pending_draft.as_ref() != Some(&draft) || !review.current(self) {
            self.invalidate_request();
            self.document.fail(lang.pick(
                "원문이나 설정이 바뀌었습니다. 다시 번역하세요.",
                "Source or settings changed. Translate again.",
            ).into());
            return None;
        }
        Some(review)
    }

    pub fn approve(&mut self, review: &Review, remember: bool, visible: bool, lang: UiLanguage) {
        if review.generation != self.document.generation() { return; }
        if visible && review.current(self) && (!remember || review.plan.can_save())
            && self.job.approve(remember)
        {
            let request = &review.plan.req;
            self.document.approved(&request.mode, &request.target_lang);
            self.selection = Some(review.plan.selection.clone());
        } else {
            self.invalidate_request();
            self.document.fail(lang.pick(
                "번역 요청이 변경되었거나 만료되었습니다. 다시 시도하세요.",
                "Translation request changed or expired. Try again.",
            ).into());
        }
    }

    pub fn accepted(
        &mut self, generation: u64, remembered: Option<Box<routing::Setup>>, deep: bool,
    ) -> Option<preferences::Edit> {
        if !self.document.accept(generation) { return None; }
        if let Some(setup) = remembered
            && self.pending_draft.as_ref().is_some_and(|draft| draft.setup == self.setup)
        {
            self.setup = *setup;
        }
        if !deep { return None; }
        let before = self.document.force_mode;
        self.document.force_mode = TranslateMode::Deep;
        self.mode_edit(before)
    }

    pub fn chunk(&mut self, generation: u64, text: &str) -> bool {
        self.document.push(generation, text)
    }

    pub fn finish(
        &mut self, generation: u64, ok: bool, error: Option<String>, report: Report,
        lang: UiLanguage,
    ) -> Option<Completion> {
        if generation != self.document.generation() || self.pending_draft.take().is_none() {
            return None;
        }
        self.job.cancel();
        self.last_run = self.selection.take().map(|choice| (choice, report));
        let record = (ok && error.is_none()).then(|| self.document.complete()).flatten();
        if record.is_some() {
            self.history_page = 0;
        } else {
            if !self.document.result.is_empty() {
                let mark = lang.pick("\n[미완료]", "\n[Incomplete]");
                let result = &mut self.document.result;
                result.truncate(result.floor_char_boundary(MAX_RESULT - mark.len()));
                result.push_str(mark);
            }
            self.document.fail(error.filter(|e| !e.is_empty()).unwrap_or_else(|| {
                lang.pick("번역을 완료하지 못했습니다.", "Translation did not complete.").into()
            }));
        }
        Some(Completion { record })
    }
}
