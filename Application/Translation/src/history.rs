//! A read-only View1 projection. No translation session, approval, clipboard,
//! provider invocation or document write is reachable from this surface.
mod page;

use crate::{channels::{Channels, Lease}, store};
use neuzot_proto::view::{Event, Frame, Input, Manifest, DRAWER, WINDOW};
use neuzot_translation_protocol as ipc;
use neuzot_view_provider::{Change, Provider, Surface};
use page::Detail;
use std::sync::{Arc, Mutex, Weak};
use zbus::fdo;

fn unavailable<T>(_: T) -> fdo::Error {
    fdo::Error::Failed("History unavailable".into())
}

pub(super) fn provider(channels: Arc<Channels>) -> fdo::Result<Provider> {
    let manifest: Manifest = serde_json::from_str(include_str!("../integration/org.neuzot.Translation.json"))
        .map_err(unavailable)?;
    if manifest.bus != ipc::NAME || manifest.name != "translation-history" || !manifest.private
        || !manifest.supports(DRAWER) || !manifest.supports(WINDOW) || manifest.slots.len() != 2
    {
        return Err(unavailable(()));
    }

    // Share a single decoded history across windows. The last Close or
    // disconnected owner releases the contents even if Translation1 stays up.
    let shared = Mutex::new(Weak::<Mutex<Catalog>>::new());
    Ok(Provider::new(manifest, move |open| {
        // A new view can arrive after the provider's idle check. Admit it
        // under the same lock as a Translation1 stream before returning it.
        let lease = channels.lease(None).map_err(unavailable)?;
        let mut weak = shared.lock().map_err(unavailable)?;
        let catalog = weak.upgrade().unwrap_or_else(|| {
            let catalog = Arc::new(Mutex::new(Catalog::default()));
            *weak = Arc::downgrade(&catalog);
            catalog
        });
        Ok(HistoryView { _lease: lease, catalog, generation: 0, query: open.query, detail: None })
    }))
}

struct Entry {
    id: String,
    text: (String, String, String),
}

#[derive(Default)]
struct Catalog {
    stamp: Option<store::HistoryStamp>,
    generation: u64,
    next: u64,
    entries: Vec<Entry>,
}

impl Catalog {
    fn refresh(&mut self, force: bool) -> fdo::Result<()> {
        let stamp = store::history_stamp().map_err(unavailable)?;
        if !force && self.generation != 0 && stamp == self.stamp { return Ok(()); }
        let history = store::history().map_err(unavailable)?;
        self.stamp = stamp;
        if self.generation != 0 && self.entries.iter().map(|e| &e.text).eq(&history) {
            return Ok(());
        }

        // The existing store holds at most 50 tuples and has no persistent
        // IDs. Reuse an opaque ID only for the exact same entry, even if
        // its rank changed. A replacement must not inherit an old selection.
        let mut old = std::mem::take(&mut self.entries);
        for text in history {
            let entry = if let Some(i) = old.iter().position(|e| e.text == text) {
                old.swap_remove(i)
            } else {
                self.next += 1;
                Entry { id: format!("h{}", self.next), text }
            };
            self.entries.push(entry);
        }
        self.generation += 1;
        Ok(())
    }
}

struct HistoryView {
    _lease: Lease,
    catalog: Arc<Mutex<Catalog>>,
    generation: u64,
    query: String,
    detail: Option<Detail>,
}

impl Surface for HistoryView {
    fn render(&mut self, view: u64, rev: u64) -> fdo::Result<Frame> {
        let mut catalog = self.catalog.lock().map_err(unavailable)?;
        if self.generation == 0 { catalog.refresh(false)?; }
        self.generation = catalog.generation;
        let mut frame = page::frame(view, rev, &self.query);
        if let Some(detail) = &mut self.detail
            && let Some(entry) = catalog.entries.iter().find(|e| e.id == detail.id)
        {
            detail.render(entry, &mut frame);
        } else {
            self.detail = None;
            page::list(&catalog.entries, &mut frame);
        }
        Ok(frame)
    }

    fn refresh(&mut self, force: bool) -> fdo::Result<bool> {
        let mut catalog = self.catalog.lock().map_err(unavailable)?;
        catalog.refresh(force)?;
        Ok(catalog.generation != self.generation)
    }

    fn event(&mut self, event: &Event) -> fdo::Result<Change> {
        // The shared session already checked the view, revision, action and
        // visible row ID. Also reject a selection overtaken by a store edit.
        if self.refresh(false)? && !matches!(event.input, Input::Text(_)) {
            return Ok(Change::Stale);
        }
        match &event.input {
            Input::Text(query) => {
                self.query.clone_from(query);
                self.detail = None;
            }
            Input::Item(id) if self.detail.is_none() => self.detail = Some(Detail::new(id)),
            Input::Item(_) => self.detail = None,
            Input::Press if event.action == "back" => self.detail = None,
            Input::Press => {
                let Some(detail) = &mut self.detail else { return Ok(Change::Conflict) };
                if !detail.navigate(&event.action) { return Ok(Change::Conflict); }
            }
        }
        Ok(Change::Render)
    }
}
