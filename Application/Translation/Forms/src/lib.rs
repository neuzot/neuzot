//! Statically mounted at the two host composition points only. No discovery,
//! new wire protocol or permission controls in the generic form vocabulary.
mod popup;
mod translation;

use neuzot_form_model::{Error, Event, Form};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Translation,
    Popup,
}

#[derive(Default)]
pub struct Forms {
    page: Option<Page>,
    instance: u64,
    revision: u64,
    next_edit: u64,
    translation: Option<translation::Translation>,
    popup: popup::Popup,
    #[cfg(feature = "trusted-review")]
    trusted: bool,
}

impl Forms {
    pub fn open(&mut self, page: Page) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.close();
        self.instance = NEXT.fetch_add(1, Ordering::Relaxed);
        self.revision = 1;
        self.next_edit = 1;
        self.page = Some(page);
        match page {
            Page::Translation => {
                self.translation.get_or_insert_with(Default::default);
                #[cfg(feature = "trusted-review")]
                if self.trusted { self.enable_review(); }
            }
            Page::Popup => self.popup.refresh(),
        }
    }

    pub fn close(&mut self) {
        self.page = None;
        if let Some(t) = &mut self.translation { t.hide(); }
    }

    pub fn busy(&self) -> bool {
        self.popup.busy() || self.translation.as_ref().is_some_and(|t| t.busy())
    }

    pub fn poll(&mut self) -> bool {
        // Drain both queues even when hidden. A page switch neither drops
        // the only pending write nor applies its reply to a different page.
        let popup = self.popup.poll();
        let translation = self.translation.as_mut().is_some_and(|t| t.poll());
        let changed = match self.page {
            Some(Page::Translation) => translation,
            Some(Page::Popup) => popup,
            None => false,
        };
        if changed { self.revision += 1; }
        changed
    }

    fn snapshot(&self) -> Result<(Form<'_>, &'static [u32]), Error> {
        let (form, actions) = match self.page.ok_or(Error::Closed)? {
            Page::Translation => (
                self.translation.as_ref().ok_or(Error::Closed)?.form(self.instance, self.revision),
                translation::ACTIONS,
            ),
            Page::Popup => (self.popup.form(self.instance, self.revision), popup::ACTIONS),
        };
        Ok((form.next_edit(self.next_edit), actions))
    }

    pub fn form(&self) -> Result<Form<'_>, Error> {
        let (form, actions) = self.snapshot()?;
        form.validate(actions)?;
        Ok(form)
    }

    /// The next paint always pulls a fresh snapshot. A rejected event is
    /// never rebased or replayed, even if it referred to a valid old page.
    pub fn dispatch(&mut self, event: Event) -> bool {
        let Ok((form, actions)) = self.snapshot() else { return false };
        if form.accepts(&event, actions).is_err() { return false; }
        self.revision += 1;
        self.next_edit += 1;
        match self.page {
            Some(Page::Translation) => {
                let Some(t) = &mut self.translation else { return false };
                t.handle(event.node, event.value);
            }
            Some(Page::Popup) => self.popup.handle(event.node, event.value),
            None => return false,
        }
        true
    }
}

// This API is absent from ordinary builds. Only the fixed host-owned dialog
// gets the pending plan and its one-use token, never the generic renderer.
#[cfg(feature = "trusted-review")]
#[derive(Clone, Copy)]
pub struct Review<'a> {
    pub generation: u64,
    pub explanation: &'a str,
    pub source: &'a str,
    pub can_save: bool,
}

#[cfg(feature = "trusted-review")]
#[derive(Clone, Copy)]
pub enum Decision { Deny, Once, Remember }

#[cfg(feature = "trusted-review")]
impl Forms {
    pub fn enable_review(&mut self) {
        self.trusted = true;
        if let Some(t) = &mut self.translation { t.enable_review(); }
    }

    pub fn review(&self) -> Option<Review<'_>> {
        if self.page != Some(Page::Translation) { return None; }
        self.translation.as_ref()?.review()
    }

    pub fn decide(&mut self, generation: u64, decision: Decision) -> bool {
        if self.page != Some(Page::Translation) || !self.trusted { return false; }
        let Some(t) = &mut self.translation else { return false };
        if !t.decide(generation, decision) { return false; }
        self.revision += 1;
        true
    }
}
