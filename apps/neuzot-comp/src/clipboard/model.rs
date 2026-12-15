//! Exclusive seat ownership, independent of display and IPC adapters.
//! Only the compositor thread mutates this state.
use super::formats::{deduplicate_valid_mimes, excluded, FormatData};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    Wayland,
    X11,
    Restored,
    InternalMirror,
}

impl Origin {
    pub fn is_application(self) -> bool {
        matches!(self, Self::Wayland | Self::X11)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct SourceId(pub u64);

// Immutable from the source announcement through pipe collection, CAS and ack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Source {
    pub id: SourceId,
    pub origin: Origin,
    pub expected: u64,
}

#[derive(Clone)]
pub(super) struct Collected {
    pub source: Source,
    pub formats: Arc<FormatData>,
}

// A local source number and an archive revision are different namespaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfferId {
    Local(u64),
    Requested(u64),
}

// Only explicit application commands reach this channel. There is no
// event for an archive acknowledgement, a restart or a registration.
pub(super) enum Request {
    Select(SourceId, u64, Arc<FormatData>),
    Clear(SourceId, u64),
}

pub(super) enum State {
    Empty(SourceId, u64),
    Awaiting(SourceId, u64, Origin),
    Live(Source),
    Ready(Collected),
    Serving {
        id: SourceId,
        revision: u64,
        offer: OfferId,
        formats: Arc<FormatData>,
    },
}

impl Default for State {
    fn default() -> Self {
        Self::Empty(SourceId::default(), 0)
    }
}

impl State {
    fn version(&self) -> (SourceId, u64) {
        match self {
            Self::Empty(id, rev) | Self::Awaiting(id, rev, _) => (*id, *rev),
            Self::Live(source) | Self::Ready(Collected { source, .. }) => {
                (source.id, source.expected)
            }
            Self::Serving { id, revision, .. } => (*id, *revision),
        }
    }

    pub fn serving(&self, requested: OfferId) -> Option<Arc<FormatData>> {
        match self {
            State::Serving { offer, formats, .. } if *offer == requested => Some(formats.clone()),
            _ => None,
        }
    }
}

pub(super) enum Event {
    Begin(Origin),
    Offer {
        origin: Origin,
        observed: u64,
        mimes: Vec<String>,
    },
    LocalClear(u64),
    OwnerGone(Origin),
    Collected(Collected),
    Requested {
        request: Request,
        external: u64,
    },
}

pub(super) enum Effect {
    Supersede(SourceId),
    Capture(Source, Vec<String>),
    Archive(Collected),
    OfferWayland(Option<Vec<String>>),
    OfferX11(Option<Vec<String>>),
    CancelRead(SourceId),
    Publish(OfferId, Arc<FormatData>),
    Clear,
}

fn serve(
    id: SourceId,
    revision: u64,
    offer: OfferId,
    formats: Arc<FormatData>,
) -> (State, Vec<Effect>) {
    (
        State::Serving {
            id,
            revision,
            offer,
            formats: formats.clone(),
        },
        vec![Effect::Publish(offer, formats)],
    )
}

// All side effects run after this function returns. No clock, channel,
// descriptor, bus, mutex or display can influence a transition.
pub(super) fn transition(state: State, event: Event) -> (State, Vec<Effect>) {
    let (id, revision) = state.version();
    match event {
        Event::Begin(origin) if origin.is_application() => {
            let next = SourceId(id.0 + 1);
            let mut effects = vec![Effect::Supersede(next)];
            if origin == Origin::X11 {
                // Invalidate the old owner even if TARGETS never arrives.
                effects.push(Effect::OfferWayland(None));
            }
            (State::Awaiting(next, revision, origin), effects)
        }
        Event::LocalClear(observed) => {
            let next = SourceId(id.0 + 1);
            (
                State::Empty(next, revision.max(observed)),
                vec![Effect::Supersede(next), Effect::OfferX11(None)],
            )
        }
        Event::Offer {
            origin,
            observed,
            mimes,
        } if matches!(state, State::Awaiting(_, _, active) if active == origin) => {
            let source = Source {
                id,
                origin,
                expected: revision.max(observed),
            };
            let types = if excluded(&mimes) {
                Vec::new()
            } else {
                deduplicate_valid_mimes(mimes.clone())
            };
            let peer = match origin {
                Origin::Wayland => Effect::OfferX11(Some(mimes)),
                Origin::X11 => Effect::OfferWayland(Some(mimes)),
                Origin::InternalMirror | Origin::Restored => return (state, vec![]),
            };
            let mut effects = vec![peer];
            if !types.is_empty() {
                effects.push(Effect::Capture(source, types));
            }
            (State::Live(source), effects)
        }
        Event::Collected(item)
            if matches!(state, State::Live(source) if source == item.source)
                && !item.formats.is_empty()
                && item.formats.iter().all(|(_, data)| !data.is_empty()) =>
        {
            // Local eligibility and the outbound job share immutable bytes.
            (State::Ready(item.clone()), vec![Effect::Archive(item)])
        }
        Event::OwnerGone(origin) => match state {
            State::Ready(item) if item.source.origin == origin => {
                serve(id, revision, OfferId::Local(id.0), item.formats)
            }
            State::Live(source) if source.origin == origin => {
                let clear = match origin {
                    Origin::Wayland => Effect::OfferX11(None),
                    Origin::X11 => Effect::OfferWayland(None),
                    _ => return (state, vec![]),
                };
                (
                    State::Empty(id, revision),
                    vec![Effect::CancelRead(id), clear],
                )
            }
            State::Awaiting(_, _, active) if origin == active => {
                (State::Empty(id, revision), vec![])
            }
            _ => (state, vec![]),
        },
        Event::Requested { request, external } => {
            let eligible = |owner, rev| owner == id && rev > revision && rev >= external;
            match request {
                Request::Select(owner, rev, formats)
                    if eligible(owner, rev) && !formats.is_empty() =>
                {
                    serve(id, rev, OfferId::Requested(rev), formats)
                }
                Request::Clear(owner, rev) if eligible(owner, rev) => {
                    (State::Empty(id, rev), vec![Effect::Clear])
                }
                _ => (state, vec![]),
            }
        }
        _ => (state, vec![]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(state: State, origin: Origin) -> (State, Source) {
        let (state, _) = transition(state, Event::Begin(origin));
        let (state, effects) = transition(
            state,
            Event::Offer {
                origin,
                observed: 1,
                mimes: vec!["text/plain".into()],
            },
        );
        let [_, Effect::Capture(source, _)] = effects.as_slice() else {
            panic!("missing capture")
        };
        (state, *source)
    }

    fn data(source: Source) -> Collected {
        Collected {
            source,
            formats: Arc::new(vec![("text/plain".into(), vec![42])]),
        }
    }

    #[test]
    fn incomplete_b_cannot_resurrect_a_when_the_owner_exits() {
        let (state, a) = offer(State::default(), Origin::Wayland);
        let (state, _) = transition(state, Event::Collected(data(a)));
        let (state, b) = offer(state, Origin::Wayland);
        assert_ne!(a.id, b.id);
        let (state, effects) = transition(state, Event::OwnerGone(Origin::Wayland));
        assert!(matches!(state, State::Empty(..)));
        assert!(!effects.iter().any(|e| matches!(e, Effect::Publish(..))));
        for source in [a, b] {
            let (next, effects) = transition(State::Empty(b.id, 1), Event::Collected(data(source)));
            assert!(matches!(next, State::Empty(..)) && effects.is_empty());
        }
    }

    #[test]
    fn completed_memory_restores_without_any_broker_reply() {
        for origin in [Origin::Wayland, Origin::X11] {
            let (state, source) = offer(State::default(), origin);
            let item = data(source);
            let (state, effects) = transition(state, Event::Collected(item.clone()));
            assert!(matches!(effects.as_slice(), [Effect::Archive(_)]));
            let (state, effects) = transition(state, Event::OwnerGone(origin));
            assert!(matches!(effects.as_slice(), [Effect::Publish(..)]));
            let bytes = state.serving(OfferId::Local(source.id.0)).unwrap();
            assert!(Arc::ptr_eq(&bytes, &item.formats));
            assert!(state.serving(OfferId::Requested(source.id.0)).is_none());
        }
    }

    #[test]
    fn mirrors_and_broker_offers_never_request_a_commit() {
        let mut state = State::default();
        let mut imports = 0;
        for (origin, expected) in [
            (Origin::Wayland, 1),
            (Origin::InternalMirror, 1),
            (Origin::X11, 2),
            (Origin::Restored, 2),
            (Origin::InternalMirror, 2),
        ] {
            let (next, _) = transition(state, Event::Begin(origin));
            let (next, effects) = transition(
                next,
                Event::Offer {
                    origin,
                    observed: imports,
                    mimes: vec!["text/plain".into()],
                },
            );
            state = next;
            for effect in effects {
                if let Effect::Capture(source, _) = effect {
                    let (next, jobs) = transition(state, Event::Collected(data(source)));
                    state = next;
                    imports += jobs
                        .iter()
                        .filter(|j| matches!(j, Effect::Archive(_)))
                        .count() as u64;
                }
            }
            assert_eq!(imports, expected);
        }
        let (_, effects) = transition(state, Event::OwnerGone(Origin::X11));
        assert!(matches!(effects.as_slice(), [Effect::Publish(..)]));
    }

    #[test]
    fn a_new_owner_rejects_late_history_reads_and_sensitive_sources_get_no_fallback() {
        let (state, a) = offer(State::default(), Origin::X11);
        let (state, _) = transition(state, Event::Collected(data(a)));
        let (state, _) = transition(state, Event::Begin(Origin::Wayland));
        let (state, effects) = transition(
            state,
            Event::Offer {
                origin: Origin::Wayland,
                observed: 2,
                mimes: vec!["x-kde-passwordManagerHint".into()],
            },
        );
        assert!(matches!(effects.as_slice(), [Effect::OfferX11(_)]));
        let (state, effects) = transition(
            state,
            Event::Requested {
                request: Request::Select(a.id, 3, data(a).formats),
                external: 3,
            },
        );
        assert!(effects.is_empty());
        let (state, _) = transition(state, Event::OwnerGone(Origin::Wayland));
        assert!(matches!(state, State::Empty(..)));
    }
}
