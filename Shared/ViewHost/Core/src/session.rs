//! One presentation and one transport per mounted View1 instance. The native
//! adapters own editing, IME and scroll geometry. Neither adapter interprets
//! provider action IDs or applies patches.
use super::{Feedback, Host, Selection, Update};
use neuzot_proto::view::{Frame, Manifest, MAX_QUERY, Node, Row};
use neuzot_ui::view::{View, retained_selection};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

const POLL: Duration = Duration::from_secs(3);
const RETRY: Duration = Duration::from_secs(1);
const MAX_RETRY: Duration = Duration::from_secs(15);

// Local hit targets outlive a paint, and remote view/revision pairs can be
// identical in two processes. A token is valid for just one presentation.
static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
pub struct Screen {
    pub frame: Option<Frame>,
    pub error: Option<&'static str>,
    pub generation: u64,
}

impl Screen {
    pub fn invalidate_actions(&mut self) {
        self.generation = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    }

    pub fn clear(&mut self, error: Option<&'static str>) {
        self.invalidate_actions();
        self.frame = None;
        self.error = error;
    }

    // Renderer boundary. Both front ends consume the validated list, its
    // declared order and labels, and send only selections from this frame.
    pub fn view(&self) -> Option<View<'_>> {
        self.frame.as_ref().map(View::new)
    }

    pub fn current(&self, query: &str) -> Option<View<'_>> {
        self.view().filter(|view| view.frame.query == query)
    }

    pub fn changes_field(&self, update: &Update) -> bool {
        matches!(update, Update::Ready(next)
            if self.view().is_none_or(|old| old.field.id != next.field_node().id))
    }

    /// A reordered toolbar can retain keyboard focus, but a new editor or
    /// query cannot inherit a button from the previous page.
    pub fn retained_button(&self, update: &Update, key: usize) -> Option<usize> {
        let Update::Ready(next) = update else { return None };
        let old = self.current(&next.query)?;
        if old.frame.view != next.view || old.field.id != next.field_node().id { return None; }
        let button = self.node(key)?;
        View::new(next).buttons().find_map(|(i, node)| {
            (node.id == button.id).then(|| Selection::Button(i).key())
        })
    }

    pub fn results_first(&self) -> bool {
        self.view().is_some_and(|view| view.results_first)
    }

    pub fn rows(&self) -> &[Row] {
        self.frame.as_ref().map_or(&[], |f| f.rows.as_slice())
    }

    pub fn buttons(&self) -> impl Iterator<Item = (Selection, &str)> {
        self.view().into_iter().flat_map(View::buttons)
            .map(|(i, button)| (Selection::Button(i), button.name))
    }

    pub fn node(&self, item: usize) -> Option<Node<'_>> {
        Selection::from_key(item).node(self.frame.as_ref()?)
    }

    pub fn target(&self, item: usize) -> Option<(Selection, &str)> {
        let node = self.node(item)?;
        Some((Selection::from_key(item), node.name))
    }
}

pub enum Change {
    Unchanged,
    Redraw,
    Frame { selected: Option<usize>, query: Option<String> },
    Completed(Feedback),
}

struct Request {
    query: String,
    command: bool,
}

pub struct Session {
    host: Host,
    provider: Manifest,
    pending: Option<Request>,
    next: Instant,
    backoff: Duration,
    full: bool,
}

impl Session {
    pub fn new(host: Host, provider: Manifest) -> Self {
        Self {
            host, provider, pending: None, next: Instant::now(),
            backoff: RETRY, full: true,
        }
    }

    pub fn pending(&self) -> bool { self.pending.is_some() }

    pub fn activating(&self) -> bool {
        self.pending.as_ref().is_some_and(|request| request.command)
    }

    pub fn reload(&mut self) {
        self.next = Instant::now();
        self.full = true;
        self.backoff = RETRY;
    }

    // The caller drives this from its event loop, only for a visible surface.
    // No worker sleeps or retries an Event. Recovery starts with a fresh Open.
    pub fn refresh(&mut self, screen: &mut Screen, query: &str) -> Option<Duration> {
        if self.pending() { return None; }
        if query.len() > MAX_QUERY {
            if screen.error != Some("검색어가 너무 깁니다") {
                screen.clear(Some("검색어가 너무 깁니다"));
            }
            self.reload();
            return None;
        }
        let edited = screen.frame.as_ref().is_some_and(|f| f.query != query);
        let delay = self.next.saturating_duration_since(Instant::now());
        if !edited && !delay.is_zero() { return Some(delay); }
        let sent = if self.full || screen.frame.is_none() {
            self.host.reload(&self.provider, query)
        } else {
            self.host.refresh(&self.provider, query)
        };
        if !sent {
            self.fail(screen, "화면 연결이 종료되었습니다");
            return Some(self.next.saturating_duration_since(Instant::now()));
        }
        self.full = false;
        self.pending = Some(Request { query: query.into(), command: false });
        None
    }

    pub fn activate(&mut self, screen: &mut Screen, query: &str, selection: Selection) -> bool {
        if self.pending() { return false; }
        let Some(frame) = screen.current(query).map(|v| v.frame) else { return false };
        if selection.node(frame).is_none() { return false; }
        if !self.host.activate(frame, selection) { return false; }
        self.pending = Some(Request { query: query.into(), command: true });
        screen.invalidate_actions();
        true
    }

    fn fail(&mut self, screen: &mut Screen, message: &'static str) -> Change {
        screen.clear(Some(message));
        self.full = true;
        self.next = Instant::now() + self.backoff;
        self.backoff = (self.backoff * 2).min(MAX_RETRY);
        Change::Redraw
    }

    pub fn receive(
        &mut self, screen: &mut Screen, query: &str, selected: usize, update: Update,
    ) -> Change {
        let Some(request) = self.pending.take() else { return Change::Unchanged };
        self.host.received();
        if let Update::Error(reason) = update { return self.fail(screen, reason); }
        self.backoff = RETRY;
        self.next = Instant::now() + POLL;
        if request.command && let Update::Completed(feedback) = update {
            self.next = Instant::now();
            return Change::Completed(feedback);
        }
        let replaced = screen.frame.is_some() && screen.changes_field(&update);
        if request.query != query && !replaced {
            // A committed edit overtook a read. The worker may have advanced
            // its revision, so request a full frame even for an undo.
            screen.clear(None);
            self.reload();
            return Change::Redraw;
        }
        match update {
            Update::Ready(frame) if request.command || frame.query == query || replaced => {
                let selected = screen.frame.as_ref().filter(|old| !replaced && old.view == frame.view)
                    .and_then(|old| retained_selection(old, selected, &frame));
                let query = (replaced || frame.query != query).then(|| frame.query.clone());
                screen.clear(None);
                screen.frame = Some(frame);
                Change::Frame { selected, query }
            }
            Update::Unchanged if screen.frame.as_ref().is_some_and(|f| f.query == query) => {
                Change::Unchanged
            }
            _ => self.fail(screen, "응답이 현재 화면과 일치하지 않습니다"),
        }
    }
}
