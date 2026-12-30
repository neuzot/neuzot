//! One private channel per generation. Dropping a transfer closes its socket
//! and receiver, so late notifications have no path to a new document.
use super::Translation;
use neuzot_config::language::UiLanguage;
use neuzot_translation::{TranslateMode, document::MAX_SOURCE};
use neuzot_translation_client::{
    Draft, Event, preferences::drawer_mode, routing::{Change, Plan, Setup},
};
use neuzot_translation_protocol::{Failure, Job};
use std::{io, sync::mpsc::{self, Receiver, TryRecvError}};

const BATCH: usize = 32;

pub(super) struct Transfer {
    generation: u64,
    job: Job,
    events: Receiver<Event>,
    save_deep: bool,
    #[cfg(feature = "trusted-review")]
    review: Option<Pending>,
}

#[cfg(feature = "trusted-review")]
struct Pending {
    token: u64,
    draft: Box<Draft>,
    plan: Box<Plan>,
    explanation: String,
}

impl Translation {
    pub(super) fn start(&mut self) {
        let lang = UiLanguage::current();
        self.doc.invalidate();
        self.doc.clear();
        self.modified = false;
        let mode = drawer_mode();
        if mode != self.doc.force_mode {
            self.doc.force_mode = mode;
            self.doc.fail(lang.pick("엔진 설정이 변경되었습니다. 번역할 엔진을 확인하세요.",
                "Engine preference changed. Check the engine before translating.").into());
            return;
        }
        let source = self.source.trim();
        if source.is_empty() || source.len() > MAX_SOURCE || source.contains('\0') {
            self.doc.fail(lang.pick("번역할 원문을 확인하세요.", "Check the source text.").into());
            return;
        }
        self.doc.prepare(source);
        let draft = Box::new(Draft {
            source: source.into(),
            mode: mode.as_str().into(),
            target: self.doc.force_target.as_str().into(),
            tone: self.doc.tone.as_str().into(),
            alt: self.doc.alt_mode,
            use_glossary: true,
            wiki_context: String::new(),
            browser_context: None,
            setup: Setup::load(),
        });
        let mut job = Job::default();
        let (tx, events) = mpsc::sync_channel(BATCH);
        // Capture capability at dispatch. No renderer or late opt-in can
        // turn a refused Ready into a send. Returning Err closes the worker's
        // channel immediately, even if the UI stops polling.
        let trusted = self.trusted();
        job.prepare(draft, move |event: Event| {
            let refused = !trusted && matches!(&event, Event::Ready { plan, .. } if plan.needs_review());
            tx.send(event).map_err(|_| io::ErrorKind::BrokenPipe)?;
            if refused { return Err(io::ErrorKind::PermissionDenied.into()); }
            Ok(())
        });
        self.active = Some(Transfer {
            generation: self.doc.generation(), job, events,
            save_deep: false,
            #[cfg(feature = "trusted-review")]
            review: None,
        });
    }

    pub(super) fn cancel(&mut self) {
        let lang = UiLanguage::current();
        let message = if self.doc.running() {
            lang.pick("취소했습니다. 이미 요청한 번역의 처리 결과는 알 수 없습니다.",
                "Cancelled. The outcome of the submitted translation is unknown.")
        } else {
            lang.pick("요청을 취소했습니다. 번역기로 보내지 않았습니다.",
                "Cancelled. Nothing was sent to the provider.")
        };
        self.fail(message);
    }

    fn fail(&mut self, message: &str) {
        self.active = None;
        self.doc.fail(message.into());
    }

    pub(super) fn drain(&mut self) -> bool {
        let mut changed = false;
        for _ in 0..BATCH {
            let Some(active) = self.active.as_ref() else { break };
            let event = match active.events.try_recv() {
                Ok(event) => event,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => Event::Failed(Failure::Disconnected),
            };
            let generation = active.generation;
            changed = true;
            if generation != self.doc.generation() {
                self.active = None;
                break;
            }
            let lang = UiLanguage::current();
            match event {
                Event::Ready { draft, plan } => self.ready(generation, draft, plan),
                Event::Accepted { deep, .. } => {
                    let save_deep = active.save_deep;
                    if !self.doc.accept(generation) || deep != save_deep {
                        self.fail(lang.pick("잘못된 번역 응답입니다.", "Invalid translation response."));
                    } else if deep && self.doc.force_mode != TranslateMode::Deep {
                        self.save_mode(TranslateMode::Deep);
                    }
                }
                Event::Chunk(text) => {
                    if !self.doc.push(generation, &text) {
                        self.fail(lang.pick("번역 결과가 너무 크거나 순서가 잘못되었습니다.",
                            "Oversized or out-of-order translation result."));
                    }
                }
                Event::Done { ok, err, .. } => {
                    self.active = None;
                    if ok && err.is_none() && let Some(edit) = self.doc.complete() {
                        self.record(edit);
                    } else {
                        let mut error = err.filter(|s| !s.is_empty()).unwrap_or_else(||
                            lang.pick("번역을 완료하지 못했습니다.", "Translation did not complete.").into());
                        error.truncate(error.floor_char_boundary(4096));
                        self.doc.fail(error);
                    }
                }
                Event::Failed(reason) => self.fail(match reason {
                    Failure::Busy => lang.pick("번역 요청이 많습니다.", "Translation service busy."),
                    Failure::Disconnected => lang.pick("연결이 끊겼거나 요청이 만료되었습니다.",
                        "Translation service disconnected or request expired."),
                    Failure::OutcomeUnknown => lang.pick("전송 결과 미확인. 자동으로 다시 보내지 않았습니다.",
                        "Translation outcome unknown. The request was not retried."),
                }),
            }
        }
        changed
    }

    fn trusted(&self) -> bool {
        #[cfg(feature = "trusted-review")]
        { self.trusted }
        #[cfg(not(feature = "trusted-review"))]
        { false }
    }

    fn current(&self, generation: u64, draft: &Draft, plan: &Plan) -> bool {
        self.doc.matches_review(generation, &draft.source)
            && draft.source == self.source.trim()
            && draft.source == plan.req.source_text
            && draft.mode == self.doc.force_mode.as_str()
            && draft.target == self.doc.force_target.as_str()
            && draft.tone == self.doc.tone.as_str()
            && draft.alt == self.doc.alt_mode
            && draft.setup == Setup::load()
            && self.doc.force_mode == drawer_mode()
    }

    fn ready(&mut self, generation: u64, draft: Box<Draft>, plan: Box<Plan>) {
        let lang = UiLanguage::current();
        if !self.doc.review(generation) { return self.cancel(); }
        if !plan.needs_review() {
            if self.current(generation, &draft, &plan) {
                self.send(&plan, false);
            } else {
                self.cancel();
            }
            return;
        }
        #[cfg(feature = "trusted-review")]
        if self.trusted && self.current(generation, &draft, &plan) {
            use std::sync::atomic::{AtomicU64, Ordering};
            // A new form can start at document generation 1 again. Never
            // accept input targeting a review painted by an older instance.
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let token = NEXT.fetch_add(1, Ordering::Relaxed);
            let explanation = explain(&plan, lang);
            if let Some(active) = self.active.as_mut() {
                active.review = Some(Pending { token, draft, plan, explanation });
                return;
            }
        }
        self.fail(lang.pick("전송 검토를 사용할 수 없어 번역기로 보내지 않았습니다.",
            "Review unavailable. Nothing was sent to the provider."));
    }

    // Both values of Job::approve authorize transfer. Denial never enters
    // this function. The job rechecks its peer and consumes the ticket once.
    fn send(&mut self, plan: &Plan, remember: bool) {
        let Some(active) = self.active.as_mut() else { return };
        if (remember && !plan.can_save()) || !active.job.approve(remember) {
            return self.cancel();
        }
        active.save_deep = remember && plan.changes.contains(&Change::Deep);
        self.doc.approved(&plan.req.mode, &plan.req.target_lang);
    }
}

#[cfg(feature = "trusted-review")]
impl Translation {
    pub(crate) fn enable_review(&mut self) {
        if self.active.is_none() { self.trusted = true; }
    }

    pub(crate) fn review(&self) -> Option<crate::Review<'_>> {
        let pending = self.active.as_ref()?.review.as_ref()?;
        Some(crate::Review {
            generation: pending.token,
            explanation: &pending.explanation,
            source: &pending.plan.req.source_text,
            can_save: pending.plan.can_save(),
        })
    }

    pub(crate) fn decide(&mut self, generation: u64, decision: crate::Decision) -> bool {
        use crate::Decision;
        let Some(active) = self.active.as_mut() else { return false };
        if active.review.as_ref().is_none_or(|r| r.token != generation) { return false; }
        let Some(pending) = active.review.take() else { return false };
        let request = active.generation;
        if !self.trusted || matches!(decision, Decision::Deny)
            || !pending.plan.needs_review()
            || !self.current(request, &pending.draft, &pending.plan)
        {
            self.cancel();
        } else {
            self.send(&pending.plan, matches!(decision, Decision::Remember));
        }
        true
    }
}

#[cfg(feature = "trusted-review")]
fn explain(plan: &Plan, lang: UiLanguage) -> String {
    use std::fmt::Write;
    let req = &plan.req;
    let mut text = plan.explanation(lang);
    let _ = write!(text, "\n{} · {} · {}", req.mode, req.target_lang, req.tone);
    if req.alt_mode {
        text.push_str(lang.pick(" · 대안 번역", " · Alternatives"));
    }
    if !req.glossary.is_empty() {
        text.push_str(lang.pick("\n전송할 용어", "\nIncluded terms"));
        for (source, result) in &req.glossary {
            let _ = write!(text, "\n{source:?} → {result:?}");
        }
    }
    text
}
