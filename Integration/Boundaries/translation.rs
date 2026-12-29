use neuzot_form_model::{Delta, Value};
use neuzot_shell_common::{
    services::ai_backend::policy::{Selection, Task},
    translate_state::{Draft, Frame, ipc, routing::{Change, Plan}},
};
use neuzot_translation::{TranslateRequest, document::{Document, Phase}};
use neuzot_translation_forms::{Forms, Page};
use std::{io::Read, os::{fd::OwnedFd, unix::net::UnixStream}, sync::mpsc};

#[test]
fn changing_source_invalidates_review_even_if_text_is_restored() {
    let mut doc = Document::default();
    doc.prepare("원문");
    let old = doc.generation();
    assert!(doc.review(old));
    assert!(doc.matches_review(old, "원문"));
    assert!(!doc.matches_review(old, "수정"));

    doc.invalidate();
    assert_eq!(doc.phase(), Phase::Idle);
    doc.approved("fast", "en");
    assert!(!doc.accept(old));
    doc.prepare("원문");
    assert!(!doc.review(old));
    assert!(doc.review(doc.generation()));
    assert!(!doc.matches_review(old, "원문"));
}

struct SyntheticTranslation(mpsc::Sender<UnixStream>);

#[zbus::interface(name = "org.neuzot.Translation1")]
impl SyntheticTranslation {
    fn open(&self) -> zbus::zvariant::OwnedFd {
        let (server, client) = UnixStream::pair().unwrap();
        self.0.send(server).unwrap();
        OwnedFd::from(client).into()
    }
}

#[test]
fn unconnected_review_closes_before_host_poll_without_approval() {
    if !crate::in_temp_home("translation::unconnected_review_closes_before_host_poll_without_approval", true) {
        return;
    }
    let (tx, rx) = mpsc::channel();
    let _service = zbus::blocking::connection::Builder::session().unwrap()
        .serve_at(ipc::PATH, SyntheticTranslation(tx)).unwrap()
        .name(ipc::NAME).unwrap().build().unwrap();
    let mut forms = Forms::default();
    forms.open(Page::Translation);
    let edit = forms.form().unwrap().event(2, Value::Edit(Delta::between("", "합성 원문")));
    assert!(forms.dispatch(edit));
    let submit = forms.form().unwrap().event(7, Value::Invoke(7));
    assert!(forms.dispatch(submit));

    let mut server = rx.recv_timeout(ipc::CONTROL_TIMEOUT).unwrap();
    assert!(matches!(ipc::receive(&mut server).unwrap(), ipc::Request::Translate));
    let draft: Draft = ipc::receive(&mut server).unwrap();
    assert_eq!(draft.source, "합성 원문");
    let plan = Plan {
        req: TranslateRequest {
            source_text: draft.source, mode: draft.mode, target_lang: draft.target,
            tone: draft.tone, alt_mode: draft.alt, wiki_mode: false,
            wiki_context: String::new(), browser_context: None,
            glossary: vec![], cli_backend: draft.setup.backend,
        },
        selection: Selection::default_for("fixture", Task::Translation),
        changes: vec![Change::Split(2)],
    };
    assert!(plan.needs_review());
    ipc::send(&mut server, &Frame::Ready { plan: Box::new(plan), ticket: 1 }).unwrap();
    // Even a stalled host must not leave a ticket open. A timeout is a failure.
    server.set_read_timeout(Some(ipc::CONTROL_TIMEOUT)).unwrap();
    assert_eq!(server.read(&mut [0]).unwrap(), 0, "unexpected approval data");
    assert!(forms.poll());
    assert!(!forms.busy());
    let form = forms.form().unwrap();
    let error = form.root.find(10).unwrap().error.as_deref().unwrap();
    assert!(error.contains("전송 검토") || error.contains("Review unavailable"), "{error}");
    assert!(rx.try_recv().is_err(), "unexpected second request");
}
