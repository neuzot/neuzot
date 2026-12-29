//! A session consumes exactly one draft and one approval. The proposed
//! transfer never comes back from the client and cannot be edited in place.
use crate::{cache::TranslationCache, run, store};
use neuzot_shell_common::{
    config::UiLanguage,
    services::{
        ai_backend::{self, AvailableModel, execution::Report, policy::ChoiceError},
        process::ProviderEnv,
    },
    translate_state::{Draft, Frame, routing::{self, Change, Plan, Problem, Setup}},
};
use neuzot_translation_protocol::{self as ipc, stream::{Approve, peer_waiting}};
use neuzot_translation::{
    TargetLang, TranslateMode, TranslatePolicy, TranslateRequest, TranslateTone,
};
use std::{
    io,
    os::unix::net::UnixStream,
    sync::{Mutex, atomic::{AtomicU64, Ordering}},
};
use tokio::sync::Semaphore;

pub(crate) struct Sessions {
    translations: Semaphore,
    catalogs: Semaphore,
    cache: Mutex<TranslationCache>,
    tickets: AtomicU64,
}

impl Sessions {
    pub(crate) fn new() -> Self {
        Self {
            // Leave room for dictionary and library operations during review.
            translations: Semaphore::new(6),
            catalogs: Semaphore::new(3),
            cache: Mutex::default(),
            tickets: AtomicU64::new(1),
        }
    }

    pub(crate) fn expire(&self) {
        if let Ok(mut cache) = self.cache.try_lock() {
            cache.expire();
        }
    }

    pub(crate) fn catalog(&self, backend: &str) -> Vec<AvailableModel> {
        match backend {
            "codex" => ai_backend::codex_catalog(),
            "agy" => {
                let Ok(_slot) = self.catalogs.try_acquire() else { return Vec::new() };
                ai_backend::agy_catalog(&ProviderEnv::from_system())
            }
            _ => Vec::new(),
        }
    }

    fn prepare(&self, draft: &Draft, lang: UiLanguage) -> Result<Plan, String> {
        let setup = Setup::load();
        if setup != draft.setup || !ai_backend::is_supported_backend(&setup.backend) {
            return Err(changed(lang));
        }
        let mode = TranslateMode::parse_or_default(&draft.mode);
        let tone = TranslateTone::parse_or_default(&draft.tone);
        let target = TargetLang::parse_or_default(&draft.target);
        let wiki = mode == TranslateMode::Wiki;
        if draft.source.trim().is_empty() || draft.source.contains('\0')
            || draft.mode != mode.as_str() || draft.tone != tone.as_str()
            || draft.target != target.as_str()
            || (wiki && draft.browser_context.as_ref().is_some_and(|c| !c.allowed()))
        {
            return Err(lang.pick("잘못된 번역 요청입니다.", "Invalid translation request.").into());
        }
        if draft.source.len() > neuzot_translation::document::MAX_SOURCE
            || draft.wiki_context.len() > 64 * 1024
        {
            return Err(Problem::TooLong.message(lang).into());
        }
        let glossary = || if draft.use_glossary {
            store::glossary().map_err(|_| lang.pick(
                "용어집을 읽지 못했습니다. 파일을 확인하세요.",
                "Could not read the glossary. Check the file.",
            ).to_string())
        } else {
            Ok(Vec::new())
        };
        let mut req = TranslateRequest {
            source_text: draft.source.clone(),
            mode: draft.mode.clone(),
            target_lang: TranslatePolicy::resolve_target(target, &draft.source),
            tone: draft.tone.clone(),
            alt_mode: draft.alt,
            wiki_mode: wiki,
            wiki_context: if wiki { draft.wiki_context.clone() } else { String::new() },
            browser_context: if wiki { draft.browser_context.clone() } else { None },
            glossary: glossary()?,
            cli_backend: setup.backend.clone(),
        };
        // A plain Google or Papago request must not need to launch 'agy models'.
        // Codex can also make a valid choice with an empty local catalog.
        let result = match setup.backend.as_str() {
            "agy" => match routing::prepare(req.clone(), &setup, &[]) {
                Err(Problem::Choice(ChoiceError::NoCatalog)) => {
                    let models = self.catalog("agy");
                    // Model discovery can take seconds. Include edits made
                    // during that wait in the plan the user actually approves.
                    req.glossary = glossary()?;
                    routing::prepare(req, &setup, &models)
                }
                other => other,
            },
            "codex" => routing::prepare(req, &setup, &self.catalog("codex")),
            _ => routing::prepare(req, &setup, &[]),
        };
        let plan = result.map_err(|e| e.message(lang).to_owned())?;
        if setup != Setup::load() {
            return Err(changed(lang));
        }
        Ok(plan)
    }

    pub(crate) fn translate(&self, stream: &mut UnixStream, bus: &zbus::Connection) -> io::Result<()> {
        let lang = UiLanguage::current();
        let Ok(_slot) = self.translations.try_acquire() else {
            return fail(stream, lang.pick(
                "번역 요청이 많습니다. 잠시 후 다시 시도하세요.",
                "Translation service busy. Try again shortly.",
            ));
        };
        let draft: Draft = ipc::receive(stream)?;
        let proposed = match self.prepare(&draft, lang) {
            Ok(plan) => plan,
            Err(error) => return fail(stream, error),
        };
        if !peer_waiting(stream) {
            return Ok(());
        }
        crate::verify(bus)?;
        let ticket = self.tickets.fetch_add(1, Ordering::Relaxed);
        ipc::send(stream, &Frame::Ready { plan: Box::new(proposed.clone()), ticket })?;
        let approval: Approve = ipc::receive_for(stream, ipc::REVIEW_TIMEOUT, 256)?;
        if approval.ticket != ticket || (approval.remember && !proposed.can_save())
            || !peer_waiting(stream)
        {
            return Ok(());
        }
        crate::verify(bus)?;
        // A user can keep the dialog open while another host changes the
        // profile, consent or relevant terms. Never run a replacement plan.
        match self.prepare(&draft, lang) {
            Ok(current) if current == proposed => {}
            Ok(_) => return fail(stream, changed(lang)),
            Err(error) => return fail(stream, error),
        }
        if !peer_waiting(stream) {
            return Ok(());
        }
        crate::verify(bus)?;
        let remembered = if approval.remember {
            match proposed.save_preferences_if(&draft.setup, || crate::verify(bus)) {
                Ok(saved) => Some(Box::new(saved)),
                Err(error) => {
                    let reason = crate::log_failure("preference/translation", &error);
                    return fail(stream, if let Some(message) = lang.save_busy(reason) {
                        message
                    } else if reason.conflict() {
                        lang.pick("번역 설정이나 동의가 변경되었습니다.", "Translation preferences or consent changed.")
                    } else {
                        lang.pick(
                            "번역 설정이나 동의를 저장하지 못했습니다. 설정을 확인하세요.",
                            "Could not save translation preferences or consent. Check your settings.",
                        )
                    });
                }
            }
        } else {
            None
        };
        if &Setup::load() != remembered.as_deref().unwrap_or(&draft.setup) {
            return fail(stream, changed(lang));
        }
        let deep = approval.remember && proposed.changes.contains(&Change::Deep);
        crate::verify(bus)?;
        ipc::send(stream, &Frame::Accepted { remembered, deep })?;
        if !peer_waiting(stream) {
            return Ok(());
        }
        run::translate(stream, &proposed, &self.cache, lang, bus)
    }
}

fn changed(lang: UiLanguage) -> String {
    lang.pick(
        "번역 설정이나 전송 내용이 변경되었습니다. 다시 확인하세요.",
        "Translation preferences or content changed. Review and try again.",
    ).into()
}

pub(crate) fn fail(stream: &mut UnixStream, error: impl Into<String>) -> io::Result<()> {
    ipc::send(stream, &Frame::Done {
        ok: false,
        err: Some(error.into()),
        report: Report::default(),
    })
}
