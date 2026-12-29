//! Feature-owned binding. Hosts only see the borrowed document and typed edits.
//! Transfer approval is intentionally absent from the form's action table.
mod transfer;

use neuzot_form_model::{Choice, Form, Kind, Node, Value};
use neuzot_shell_common::{
    config::{self, UiLanguage},
    translate_state::preferences::Edit,
};
use neuzot_translation::{
    TargetLang, TranslateMode, TranslateTone,
    document::{Document, Phase},
    library,
};
use neuzot_translation_protocol as ipc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use transfer::Transfer;

const SOURCE: u32 = 2;
const MODE: u32 = 3;
const TARGET: u32 = 4;
const TONE: u32 = 5;
const ALTERNATIVES: u32 = 6;
const TRANSLATE: u32 = 7;
const CANCEL: u32 = 8;
pub(crate) const ACTIONS: &[u32] = &[TRANSLATE, CANCEL];

const MODES: &[TranslateMode] = &[
    TranslateMode::Auto, TranslateMode::Fast, TranslateMode::Papago,
    TranslateMode::Deep, TranslateMode::Wiki,
];
const TARGETS: &[TargetLang] = &[TargetLang::Auto, TargetLang::En, TargetLang::Ko, TargetLang::Ja];
const TONES: &[TranslateTone] = &[
    TranslateTone::Default, TranslateTone::Formal, TranslateTone::Tech, TranslateTone::Casual,
];

fn select<T: Copy + Eq>(
    items: &[T], current: T, label: impl Fn(T) -> &'static str,
) -> Kind<'static> {
    let mut selected = 0;
    let options = items.iter().enumerate().map(|(i, &item)| {
        let id = i as u32 + 1;
        if item == current { selected = id; }
        Choice::new(id, label(item))
    }).collect();
    Kind::Select { options, selected }
}

fn drawer_mode() -> TranslateMode {
    let cfg = config::load_app_config();
    TranslateMode::parse_or_default(cfg.translate.drawer_mode.as_deref().unwrap_or_default())
}

pub(crate) struct Translation {
    doc: Document,
    source: String,
    modified: bool,
    active: Option<Transfer>,
    mode_write: Option<Receiver<bool>>,
    record_write: Option<Receiver<bool>>,
    mode_failed: bool,
    record_failed: bool,
    #[cfg(feature = "trusted-review")]
    trusted: bool,
}

impl Default for Translation {
    fn default() -> Self {
        let mut doc = Document::default();
        doc.force_mode = drawer_mode();
        Self {
            doc,
            source: String::new(),
            modified: false,
            active: None,
            mode_write: None,
            record_write: None,
            mode_failed: false,
            record_failed: false,
            #[cfg(feature = "trusted-review")]
            trusted: false,
        }
    }
}

impl Translation {
    pub(crate) fn form(&self, instance: u64, revision: u64) -> Form<'_> {
        let lang = UiLanguage::current();
        let doc = &self.doc;
        let status = match doc.phase() {
            Phase::Idle => lang.pick("입력 대기", "Ready"),
            Phase::Preparing => lang.pick("전송 내용 준비 중", "Preparing"),
            Phase::Reviewing => lang.pick("전송 검토 대기", "Awaiting review"),
            Phase::Approved => lang.pick("응답 대기", "Waiting for response"),
            Phase::Streaming => lang.pick("번역 중", "Translating"),
            Phase::Complete => lang.pick("번역 완료", "Complete"),
            Phase::Failed => lang.pick("번역 중단", "Stopped"),
        };
        let result = if doc.phase() == Phase::Failed && !doc.result.is_empty() {
            lang.pick("미완료 번역", "Incomplete translation")
        } else if self.modified {
            lang.pick("편집 전 원문의 결과", "Result for the previous draft")
        } else {
            lang.pick("번역 결과", "Translation result")
        };
        let mut mode = Node::new(MODE, lang.pick("엔진", "Engine"),
            select(MODES, doc.force_mode, TranslateMode::short_label))
            .enabled(!doc.running() && self.mode_write.is_none());
        if self.mode_failed {
            mode = mode.error(lang.pick("모드 저장 미확인. 현재 값을 다시 불러왔습니다.",
                "Mode save unconfirmed. Reloaded current value."));
        }
        let mut state = Node::new(10, lang.pick("상태", "Status"), Kind::Label(status.into()));
        if !doc.error.is_empty() { state = state.error(doc.error.clone()); }
        let mut rows = vec![
            Node::new(SOURCE, lang.pick("원문", "Source"), Kind::Multiline(&self.source)),
            mode,
            Node::new(TARGET, lang.pick("대상 언어", "Target language"),
                select(TARGETS, doc.force_target, |v| lang.pick(v.drawer_label(), v.short_label()))),
            Node::new(TONE, lang.pick("말투", "Tone"),
                select(TONES, doc.tone, |v| lang.pick(v.short_label(), v.english_label()))),
            Node::new(ALTERNATIVES, lang.pick("대안 번역", "Alternatives"), Kind::Toggle(doc.alt_mode)),
            Node::new(TRANSLATE, lang.pick("번역", "Translate"), Kind::Button(TRANSLATE))
                .enabled(!self.busy() && !self.source.is_empty()),
            Node::new(CANCEL, lang.pick("취소", "Cancel"), Kind::Button(CANCEL))
                .enabled(self.active.is_some()),
            Node::new(9, result, Kind::Readonly(&doc.result)),
            state,
        ];
        if self.busy() {
            rows.push(Node::new(11, lang.pick("처리 중", "In progress"), Kind::Progress(None)));
        }
        if self.record_failed {
            rows.push(Node::new(12, lang.pick("기록", "History"), Kind::Label(
                lang.pick("번역 기록 저장 미확인", "History save unconfirmed").into())));
        }
        Form::new(instance, revision, Node::new(1, lang.pick("번역", "Translation"), Kind::Section(rows)))
    }

    pub(crate) fn handle(&mut self, node: u32, value: Value) {
        match (node, value) {
            (TRANSLATE, Value::Invoke(TRANSLATE)) if !self.busy() => return self.start(),
            (CANCEL, Value::Invoke(CANCEL)) if self.active.is_some() => return self.cancel(),
            (SOURCE, Value::Edit(delta)) => {
                if delta.apply(&mut self.source).is_err() { return; }
            }
            (MODE, Value::Select(id)) if !self.doc.running() && self.mode_write.is_none() => {
                let Some(&next) = MODES.get(id.wrapping_sub(1) as usize) else { return };
                if next == self.doc.force_mode { return; }
                self.hide();
                self.save_mode(next);
            }
            (TARGET, Value::Select(id)) => {
                let Some(&next) = TARGETS.get(id.wrapping_sub(1) as usize) else { return };
                self.doc.force_target = next;
            }
            (TONE, Value::Select(id)) => {
                let Some(&next) = TONES.get(id.wrapping_sub(1) as usize) else { return };
                self.doc.tone = next;
            }
            (ALTERNATIVES, Value::Toggle(next)) => self.doc.alt_mode = next,
            _ => return,
        }
        // Edits invalidate an unconfirmed transfer. Once sent, the document
        // continues to own its approved source independently of the draft.
        self.hide();
        self.modified = self.doc.running() || !self.doc.result.is_empty();
    }

    pub(crate) fn hide(&mut self) {
        if self.active.is_some() && !self.doc.running() { self.cancel(); }
    }

    pub(crate) fn busy(&self) -> bool {
        self.active.is_some() || self.mode_write.is_some() || self.record_write.is_some()
    }

    pub(crate) fn poll(&mut self) -> bool {
        let mut changed = self.drain();
        if let Some(ok) = finished(&mut self.mode_write) {
            let mode = drawer_mode();
            self.mode_failed = !ok || mode != self.doc.force_mode;
            self.doc.force_mode = mode;
            changed = true;
        }
        if let Some(ok) = finished(&mut self.record_write) {
            self.record_failed = !ok;
            changed = true;
        }
        changed
    }

    fn save_mode(&mut self, next: TranslateMode) {
        let before = self.doc.force_mode;
        self.doc.force_mode = next;
        self.mode_failed = false;
        self.mode_write = Some(write(move || ipc::save_translation(&Edit::Mode { before, next }).is_ok()));
    }

    fn record(&mut self, edit: library::Edit) {
        self.record_failed = false;
        self.record_write = Some(write(move || matches!(
            ipc::call(&ipc::Request::Library(edit)),
            Ok(ipc::Reply::Library(library::Updated::History(_)))
        )));
    }
}

// A failed spawn or lost reply is unconfirmed. No fallback writes or retries.
fn write(commit: impl FnOnce() -> bool + Send + 'static) -> Receiver<bool> {
    let (tx, rx) = mpsc::sync_channel(1);
    let _ = std::thread::Builder::new().name("translation-form-write".into()).spawn(move || {
        let _ = tx.send(commit());
    });
    rx
}

fn finished(slot: &mut Option<Receiver<bool>>) -> Option<bool> {
    let ok = match slot.as_ref()?.try_recv() {
        Ok(ok) => ok,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => false,
    };
    *slot = None;
    Some(ok)
}
