//! Display controls only. Compute a proposed value from the very same
//! snapshot whose effective value, user override and schema guard the edit.
use neuzot_config::{Resolved, Roots, language::UiLanguage};
use neuzot_form_model::{Form, Kind, Node, Value};
use neuzot_popup_settings::{Edit, PopupTranslateConfig, settings};
use serde_json::Value as Json;
use std::{collections::BTreeMap, io, sync::mpsc::{self, Receiver, TryRecvError}};

const WIDTH: u32 = 2;
const LARGE: u32 = 3;
const SMALLER: u32 = 4;
const LARGER: u32 = 5;
const REFRESH: u32 = 6;
pub(crate) const ACTIONS: &[u32] = &[WIDTH, SMALLER, LARGER, REFRESH];

struct Snapshot {
    settings: Resolved,
    value: PopupTranslateConfig,
}

impl Snapshot {
    fn load() -> Option<Self> {
        let settings = settings(&Roots::installed().ok()?, None);
        if !settings.issues.is_empty() { return None; }
        let value = PopupTranslateConfig::from_settings(&settings).ok()?;
        Some(Self { settings, value })
    }

    fn propose(&self, node: u32, event: Value) -> Option<(&'static str, Json)> {
        let mut next = self.value.clone();
        match (node, event) {
            (WIDTH, Value::Invoke(WIDTH)) => {
                next.cycle_popup_size();
                (next.width != self.value.width).then(|| ("width", Json::from(next.width)))
            }
            (LARGE, Value::Toggle(value)) => Some(("large_chrome", Json::from(value))),
            (SMALLER | LARGER, Value::Invoke(id)) if node == id => {
                next.adjust_font(id == LARGER);
                (next.font_size != self.value.font_size).then(|| ("font_size", Json::from(next.font_size)))
            }
            _ => None,
        }
    }
}

struct Write {
    key: &'static str,
    proposed: Json,
    response: Receiver<io::Result<()>>,
}

struct Unconfirmed {
    proposed: Json,
    failure: neuzot_config::SaveFailure,
}

#[derive(Default)]
pub(crate) struct Popup {
    current: Option<Snapshot>,
    pending: Option<Write>,
    drafts: BTreeMap<&'static str, Unconfirmed>,
    saved: bool,
}

impl Popup {
    pub(crate) fn busy(&self) -> bool { self.pending.is_some() }

    pub(crate) fn refresh(&mut self) {
        if !self.busy() {
            self.current = Snapshot::load();
            self.saved = false;
        }
    }

    pub(crate) fn handle(&mut self, node: u32, value: Value) {
        if self.busy() { return; }
        if let (REFRESH, Value::Invoke(REFRESH)) = (node, &value) { return self.refresh(); }
        let Some(current) = &self.current else { return };
        let Some((key, proposed)) = current.propose(node, value) else { return };
        self.saved = false;
        let (tx, response) = mpsc::sync_channel(1);
        let edit = Edit::from_editor(&current.settings, key, Some(proposed.clone()));
        // The existing client opens one private Preference(Popup) stream
        // and limits the edit to MAX_PREFERENCE (65536 bytes). No retry.
        let _ = std::thread::Builder::new().name("popup-form".into()).spawn(move || {
            let result = edit.and_then(|edit| neuzot_translation_protocol::save_popup(&edit));
            let _ = tx.send(result);
        });
        self.pending = Some(Write { key, proposed, response });
    }

    pub(crate) fn poll(&mut self) -> bool {
        let Some(write) = &self.pending else { return false };
        let result = match write.response.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err(io::ErrorKind::BrokenPipe.into()),
        };
        let Some(Write { key, proposed, .. }) = self.pending.take() else { return false };
        self.refresh();
        let latest = self.current.as_ref().and_then(|s| s.settings.get(key));
        if result.is_ok() && latest == Some(&proposed) {
            self.saved = true;
            self.drafts.remove(key);
        } else {
            use neuzot_config::SaveFailure;
            let failure = match result {
                Ok(()) if latest.is_some() => SaveFailure::Stale,
                Ok(()) => SaveFailure::Unconfirmed,
                Err(error) => SaveFailure::classify(&error),
            };
            self.drafts.insert(key, Unconfirmed { proposed, failure });
        }
        true
    }

    pub(crate) fn form(&self, instance: u64, revision: u64) -> Form<'_> {
        let lang = UiLanguage::current();
        let enabled = !self.busy();
        let mut rows = Vec::new();
        if let Some(current) = &self.current {
            let cfg = &current.value;
            let control = |id: u32, key: &str, label: String, kind: Kind<'static>| {
                let mut node = Node::new(id, label, kind).enabled(enabled);
                if let Some(draft) = self.drafts.get(key) {
                    let reason = if let Some(message) = lang.save_busy(draft.failure) {
                        message
                    } else if draft.failure.conflict() {
                        lang.pick("다른 변경과 충돌", "Conflicting edit")
                    } else {
                        lang.pick("저장 미확인", "Save unconfirmed")
                    };
                    node = node.error(format!("{reason} · {} {} · {}",
                        lang.pick("보류 값", "Draft"), draft.proposed,
                        lang.pick("현재 값에서 다시 선택하세요", "Choose again from the current value")));
                }
                node
            };
            rows.push(control(WIDTH, "width",
                format!("{} {} px", lang.pick("너비", "Width"), cfg.width), Kind::Button(WIDTH)));
            rows.push(control(LARGE, "large_chrome", lang.pick("큰 조작부", "Large controls").into(),
                Kind::Toggle(cfg.large_chrome)));
            rows.push(control(7, "font_size",
                lang.pick("글자 크기", "Text size").into(), Kind::Label(format!("{} px", cfg.font_size))));
            for (id, name) in [(SMALLER, lang.pick("글자 작게", "Smaller text")),
                              (LARGER, lang.pick("글자 크게", "Larger text"))] {
                let available = enabled && current.propose(id, Value::Invoke(id)).is_some();
                rows.push(Node::new(id, name, Kind::Button(id)).enabled(available));
            }
        } else {
            rows.push(Node::new(8, lang.pick("설정", "Settings"), Kind::Label(
                lang.pick("설정 값을 확인할 수 없습니다.", "Settings unavailable.").into())));
            // Do not let a failed reread hide the proposed values. They are
            // display-only until the owner can provide a fresh baseline.
            for (key, draft) in &self.drafts {
                let (id, label) = match *key {
                    "width" => (11, lang.pick("너비", "Width")),
                    "large_chrome" => (12, lang.pick("큰 조작부", "Large controls")),
                    "font_size" => (13, lang.pick("글자 크기", "Text size")),
                    _ => continue,
                };
                rows.push(Node::new(id, label, Kind::Label(format!("{} {}",
                    lang.pick("보류 값", "Draft"), draft.proposed))));
            }
        }
        if let Some(write) = &self.pending {
            rows.push(Node::new(9, format!("{} {}", lang.pick("저장 중", "Saving"), write.proposed),
                Kind::Progress(None)));
        } else if self.saved {
            rows.push(Node::new(10, lang.pick("상태", "Status"),
                Kind::Label(lang.pick("저장했습니다.", "Saved.").into())));
        }
        rows.push(Node::new(REFRESH, lang.pick("다시 불러오기", "Reload"), Kind::Button(REFRESH))
            .enabled(enabled));
        Form::new(instance, revision, Node::new(1,
            lang.pick("팝업 표시", "Popup appearance"), Kind::Section(rows)))
    }
}
