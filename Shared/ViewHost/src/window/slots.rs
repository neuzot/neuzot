//! Optional window assembly. Neither ViewHost sessions nor the UI toolkit
//! need to know the service, its transport, or its consent policy.
use eframe::egui::{self, Ui};
use neuzot_translation_forms::{Forms, Page};
use neuzot_ui::view::egui::{Editor, FormView, Renderer, Tab};
use std::time::Duration;

pub const TABS: [Tab<'static>; 2] = [
    Tab { key: "local/translation", name: "번역" },
    Tab { key: "local/popup", name: "번역 팝업 표시 설정" },
];

#[derive(Default)]
pub struct Slots {
    owner: Option<Forms>,
    active: Option<usize>,
    focus: bool,
    rejected: bool,
    #[cfg(feature = "trusted-review")]
    armed: Option<u64>,
}

impl Slots {
    pub fn current(&self) -> Option<usize> { self.active }

    pub fn open(&mut self, index: usize) {
        let page = match index {
            0 => Page::Translation,
            1 => Page::Popup,
            _ => return,
        };
        let owner = self.owner.get_or_insert_with(Forms::default);
        #[cfg(feature = "trusted-review")]
        owner.enable_review();
        owner.open(page);
        self.active = Some(index);
        self.focus = true;
        self.rejected = false;
    }

    pub fn close(&mut self) {
        #[cfg(feature = "trusted-review")]
        { self.armed = None; }
        if self.active.take().is_some() && let Some(owner) = &mut self.owner {
            owner.close();
        }
    }

    pub fn poll(&mut self, context: &egui::Context) {
        let Some(owner) = &mut self.owner else { return };
        if owner.poll() { context.request_repaint(); }
        if owner.busy() { context.request_repaint_after(Duration::from_millis(32)); }
    }

    pub fn show(&mut self, ui: &mut Ui, renderer: &mut Renderer, editor: &mut Editor) {
        let Some(owner) = &mut self.owner else { return };
        #[cfg(feature = "trusted-review")]
        if let Some(review) = owner.review() {
            editor.blur(ui.ctx());
            let generation = review.generation;
            // A key or pointer held over the previous page may not accept
            // the new prompt. First present it, then wait for release.
            let ready = self.armed == Some(generation);
            if !ready {
                ui.memory_mut(|m| m.stop_text_input());
                if ui.input(|i| i.focused && !i.pointer.any_down() && i.keys_down.is_empty()) {
                    self.armed = Some(generation);
                    ui.ctx().request_repaint();
                }
            }
            let decision = ui.add_enabled_ui(ready, |ui| review_panel(ui, renderer, review)).inner;
            if let Some(decision) = decision {
                self.armed = None;
                self.rejected = !owner.decide(generation, decision);
                ui.ctx().request_repaint();
            }
            return;
        }
        if self.rejected {
            ui.colored_label(ui.visuals().error_fg_color, "변경을 적용하지 못했습니다. 현재 상태를 확인하세요.");
        }
        let Ok(form) = owner.form() else {
            ui.colored_label(ui.visuals().error_fg_color, "이 화면의 형식을 확인할 수 없습니다.");
            return;
        };
        if let Some(event) = FormView::show(ui, &form, renderer, editor, std::mem::take(&mut self.focus)) {
            self.rejected = !owner.dispatch(event);
            ui.ctx().request_repaint();
        }
    }
}

// Consent controls are fixed host UI. No form label, action ID or field can
// enable them, and a response is valid only for this pending generation.
#[cfg(feature = "trusted-review")]
fn review_panel(
    ui: &mut Ui, renderer: &mut Renderer, review: neuzot_translation_forms::Review<'_>,
) -> Option<neuzot_translation_forms::Decision> {
    use neuzot_translation_forms::Decision;
    let generation = review.generation;
    egui::ScrollArea::vertical().id_salt(("review", generation)).show(ui, |ui| {
        ui.heading("번역 전송 검토");
        renderer.document(ui, &format!("review/{generation}/plan"), "전송 대상 및 내용", review.explanation, generation);
        renderer.document(ui, &format!("review/{generation}/source"), "원문", review.source, generation);
        let mut button = |key: &str, name: &str| {
            let response = ui.push_id((generation, key), |ui| ui.button(name)).inner;
            renderer.button(ui, response, &format!("{key}/{generation}"), generation, name)
        };
        if button("review/deny", "전송 취소") {
            Some(Decision::Deny)
        } else if button("review/once", "이번만 전송") {
            Some(Decision::Once)
        } else if review.can_save && button("review/remember", "전송하고 선택 기억") {
            Some(Decision::Remember)
        } else {
            None
        }
    }).inner
}
