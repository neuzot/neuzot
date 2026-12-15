//! The compositor observes its seat directly. Only application selections
//! cross into the broker. A saved selection is a server-side offer.
mod broker;
mod formats;
mod model;
mod transfer;

use std::{
    io,
    os::fd::OwnedFd,
    time::{Duration, Instant},
};

use smithay::wayland::selection::{
    data_device::{
        clear_data_device_selection, current_data_device_selection_source,
        current_data_device_selection_userdata, request_data_device_client_selection,
        set_data_device_selection,
    },
    SelectionTarget,
};
use tracing::warn;

use crate::state::NeuzotCompState;
use broker::Worker;
use formats::expanded_formats;
use transfer::{Capture, Writer};

pub(crate) use model::Origin;
use model::{transition, Collected, Effect, Event, OfferId, Request, Source, SourceId, State};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionData {
    X11,
    Saved(OfferId),
}

struct Transfers {
    worker: Worker,
    writer: Writer,
}

#[derive(Default)]
pub(crate) struct Bridge {
    selection: State,
    transfers: Option<Transfers>,
    // The compositor can request data only after Smithay releases the seat.
    pending: Option<(Source, Vec<String>)>,
}

impl Bridge {
    pub fn start() -> Self {
        let start = || -> io::Result<Transfers> {
            Ok(Transfers {
                worker: Worker::start()?,
                writer: Writer::start()?,
            })
        };
        let transfers = if std::env::var("NEUZOT_DISABLE_CLIPBOARD_ADAPTER").as_deref() == Ok("1") {
            None
        } else {
            start()
                .map_err(|err| warn!(%err, "Clipboard capture unavailable"))
                .ok()
        };
        Self {
            transfers,
            ..Self::default()
        }
    }

    fn worker(&self) -> Option<&Worker> {
        self.transfers.as_ref().map(|io| &io.worker)
    }

    fn observed(&self) -> u64 {
        self.worker().map_or(0, |w| w.control.observed())
    }

    pub fn send(&self, offer: OfferId, mime: String, fd: OwnedFd) {
        if let (Some(io), Some(formats)) = (&self.transfers, self.selection.serving(offer)) {
            io.writer.send(formats, mime, fd);
        }
    }
}

impl NeuzotCompState {
    pub(crate) fn begin_clipboard_source(&mut self, origin: Origin) {
        self.collect_clipboard();
        self.clipboard_event(Event::Begin(origin));
    }

    pub(crate) fn offer_clipboard(&mut self, origin: Origin, mimes: Vec<String>) {
        self.clipboard_event(Event::Offer {
            origin,
            observed: self.clipboard.observed(),
            mimes,
        });
    }

    pub(crate) fn clear_clipboard(&mut self) {
        self.collect_clipboard();
        self.clipboard_event(Event::LocalClear(self.clipboard.observed()));
    }

    pub(crate) fn clipboard_owner_gone(&mut self, origin: Origin) {
        // Drain any completion already handed off by the pipe reader. The
        // transition permanently retires this source before a late result.
        self.collect_clipboard();
        self.clipboard_event(Event::OwnerGone(origin));
    }

    fn collect_clipboard(&mut self) {
        if let Some(item) = self
            .clipboard
            .worker()
            .and_then(|w| w.control.take_collected())
        {
            self.clipboard_event(Event::Collected(item));
        }
    }

    pub(crate) fn dispatch_clipboard(&mut self) {
        if let Some((source, types)) = self.clipboard.pending.take() {
            let owner = match current_data_device_selection_userdata(&self.seat).as_deref() {
                Some(SelectionData::Saved(_)) => Some(Origin::Restored),
                Some(SelectionData::X11) => Some(Origin::X11),
                None => current_data_device_selection_source(&self.seat).map(|_| Origin::Wayland),
            };
            if owner == Some(source.origin) {
                Transfers::capture(self, source, types);
            }
        }
        self.collect_clipboard();
        while let Some(worker) = self.clipboard.worker() {
            let Ok(request) = worker.requests.try_recv() else {
                break;
            };
            let external = worker.control.external();
            self.clipboard_event(Event::Requested { request, external });
        }
    }

    fn clipboard_event(&mut self, event: Event) {
        let (next, effects) = transition(std::mem::take(&mut self.clipboard.selection), event);
        self.clipboard.selection = next;
        for effect in effects {
            match effect {
                Effect::Supersede(id) => {
                    self.clipboard.pending = None;
                    if let Some(worker) = self.clipboard.worker() {
                        worker.control.supersede(id);
                    }
                }
                Effect::Capture(source, types) => {
                    if self.clipboard.transfers.is_some() {
                        self.clipboard.pending = Some((source, types));
                    }
                }
                Effect::Archive(item) => {
                    if let Some(worker) = self.clipboard.worker() {
                        worker.control.archive(item);
                    }
                }
                Effect::CancelRead(id) => {
                    self.clipboard.pending = None;
                    if let Some(worker) = self.clipboard.worker() {
                        worker.control.owner_gone(id);
                    }
                }
                Effect::OfferWayland(Some(types)) => set_data_device_selection(
                    &self.display_handle,
                    &self.seat,
                    types,
                    SelectionData::X11,
                ),
                Effect::OfferWayland(None) => {
                    clear_data_device_selection(&self.display_handle, &self.seat)
                }
                Effect::OfferX11(types) => self.mirror_selection(SelectionTarget::Clipboard, types),
                Effect::Publish(offer, formats) => {
                    let types: Vec<_> = expanded_formats(&formats)
                        .into_keys()
                        .map(str::to_owned)
                        .collect();
                    set_data_device_selection(
                        &self.display_handle,
                        &self.seat,
                        types.clone(),
                        SelectionData::Saved(offer),
                    );
                    self.mirror_selection(SelectionTarget::Clipboard, Some(types));
                }
                Effect::Clear => {
                    clear_data_device_selection(&self.display_handle, &self.seat);
                    self.mirror_selection(SelectionTarget::Clipboard, None);
                }
            }
        }
    }
}

impl Transfers {
    fn capture(state: &mut NeuzotCompState, source: Source, types: Vec<String>) {
        let mut streams = Vec::new();
        for mime in types {
            let Ok((reader, writer)) = io::pipe() else {
                return;
            };
            let requested = match source.origin {
                Origin::Wayland => {
                    request_data_device_client_selection(&state.seat, mime.clone(), writer.into())
                        .is_ok()
                }
                Origin::X11 => state.xwm.as_mut().is_some_and(|xwm| {
                    xwm.send_selection(
                        SelectionTarget::Clipboard,
                        mime.clone(),
                        writer.into(),
                        state.loop_handle.clone(),
                    )
                    .is_ok()
                }),
                Origin::Restored | Origin::InternalMirror => return,
            };
            if requested {
                streams.push((mime, reader));
            }
        }
        if !streams.is_empty() {
            let Some(worker) = state.clipboard.worker() else {
                return;
            };
            worker.control.submit(Capture {
                source,
                streams,
                deadline: Instant::now() + Duration::from_secs(3),
            });
        }
    }
}
