//! Adapt Translation1 events to the native shell event loop.
use super::{Event, ipc::{self, Failure, Request}};
use neuzot_config::language::UiLanguage;
use neuzot_llm::{AvailableModel, Report};
use neuzot_translation::library::Edit;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{io, sync::mpsc};

pub use super::Draft;

#[derive(Debug, Clone)]
pub enum TranslationEvent {
    TranslateReady {
        gen_id: u64,
        draft: Box<Draft>,
        plan: Box<super::routing::Plan>,
    },
    TranslateAccepted {
        gen_id: u64,
        remembered: Option<Box<super::routing::Setup>>,
        deep: bool,
    },
    TranslateLibrary(LibraryReply),
    TranslatePreference {
        field: super::preferences::Field,
        error: Option<neuzot_config::SaveFailure>,
    },
    PopupPreference(Option<neuzot_config::SaveFailure>),
    TranslateCatalog {
        backend: String,
        models: Vec<AvailableModel>,
    },
    TranslateChunk {
        gen_id: u64,
        text: String,
    },
    TranslateDone {
        gen_id: u64,
        ok: bool,
        err: Option<String>,
        report: Report,
    },
    PopupTarget {
        gen_id: u64,
        context: Option<Box<neuzot_translation::BrowserContext>>,
        result: Result<Option<(String, &'static str)>, String>,
    },
}

#[derive(Default)]
pub struct Job(ipc::Job);

impl Job {
    pub fn cancel(&mut self) { self.0.cancel(); }

    pub fn approve(&mut self, remember: bool) -> bool { self.0.approve(remember) }

    pub fn prepare(&mut self, gen_id: u64, draft: Box<Draft>, tx: Sender<TranslationEvent>) {
        self.0.prepare(draft, move |event: Event| {
            let event = match event {
                Event::Ready { draft, plan } => TranslationEvent::TranslateReady { gen_id, draft, plan },
                Event::Accepted { remembered, deep } => TranslationEvent::TranslateAccepted { gen_id, remembered, deep },
                Event::Chunk(text) => TranslationEvent::TranslateChunk { gen_id, text },
                Event::Done { ok, err, report } => TranslationEvent::TranslateDone { gen_id, ok, err, report },
                Event::Failed(reason) => TranslationEvent::TranslateDone {
                    gen_id,
                    ok: false,
                    err: Some(failure_message(reason, UiLanguage::current()).into()),
                    report: Report::default(),
                },
            };
            tx.send(event).map_err(|_| io::ErrorKind::BrokenPipe.into())
        });
    }
}

fn failure_message(reason: Failure, lang: UiLanguage) -> &'static str {
    match reason {
        Failure::Busy => lang.pick(
            "번역 요청이 많습니다. 잠시 후 다시 시도하세요.",
            "Too many pending translations. Try again shortly.",
        ),
        Failure::Disconnected => lang.pick(
            "번역 서비스 연결이 끊겼거나 요청이 만료되었습니다. 다시 시도하세요.",
            "Translation service unavailable or request expired. Try again.",
        ),
        Failure::OutcomeUnknown => lang.pick(
            "번역 요청의 처리 결과를 확인할 수 없습니다. 자동으로 다시 보내지 않았습니다.",
            "Translation outcome unknown. The request was not retried.",
        ),
    }
}

pub fn catalog(backend: String, tx: Sender<TranslationEvent>) {
    std::thread::spawn(move || {
        let models = ipc::catalog(&backend).unwrap_or_default();
        let _ = tx.send(TranslationEvent::TranslateCatalog { backend, models });
    });
}

#[derive(Debug, Clone)]
pub struct LibraryReply {
    pub updated: Option<neuzot_translation::library::Updated>,
    conflict: bool,
    busy: bool,
}

impl LibraryReply {
    pub fn notice(&self, lang: UiLanguage) -> Option<&'static str> {
        if self.busy {
            Some(lang.pick("기록·용어집 저장소가 사용 중입니다.", "History or glossary storage is busy."))
        } else if self.updated.is_none() {
            Some(lang.pick(
                "번역 기록·용어집 요청 결과를 확인할 수 없습니다.",
                "Could not confirm the history or glossary request.",
            ))
        } else if self.conflict {
            Some(lang.pick(
                "용어집이 변경되어 다시 불러왔습니다. 항목을 확인하세요.",
                "Glossary changed elsewhere. Review the refreshed entries.",
            ))
        } else {
            None
        }
    }
}

/// Serialize edits from a single host so a late list cannot undo a newer edit.
pub fn library_worker(tx: Sender<TranslationEvent>) -> mpsc::SyncSender<Edit> {
    let (send, receive) = mpsc::sync_channel::<Edit>(16);
    std::thread::spawn(move || {
        for edit in receive {
            let reload = edit.reload_on_conflict();
            let mut result = ipc::call(&Request::Library(edit));
            let busy = matches!(result, Ok(ipc::Reply::Busy));
            let conflict = matches!(result, Ok(ipc::Reply::Conflict));
            if conflict && let Some(read) = reload {
                result = ipc::call(&Request::Library(read));
            }
            let updated = match result {
                Ok(ipc::Reply::Library(items)) => Some(items),
                _ => None,
            };
            if tx.send(TranslationEvent::TranslateLibrary(LibraryReply { updated, conflict, busy })).is_err() {
                break;
            }
        }
    });
    send
}
