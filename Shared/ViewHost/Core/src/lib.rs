//! One worker and one bus connection per visible list surface. A view lease
//! belongs to the unique name that answered Open, never its replacement.
mod bus;

mod session;
pub use session::{Change, Screen, Session};
pub use neuzot_proto::view::Selection;

use bus::Bus;
use neuzot_proto::{transport::{Outcome, RequestId}, view::*};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::time::{Duration, Instant};

/// Only package-owned manifests are eligible. No executable or user path is
/// taken from a manifest, and enumeration never activates a service.
pub fn discover(slot: &str) -> Vec<Manifest> {
    neuzot_proto::discovery::discover(slot)
}

const SCAN: Duration = Duration::from_secs(5);

/// Prefer a package identity. A short name is only usable when unambiguous.
pub fn resolve(providers: &[Manifest], name: &str) -> Option<usize> {
    if let Some(index) = providers.iter().position(|p| p.bus == name) {
        return Some(index);
    }
    let mut matches = providers.iter().enumerate().filter(|(_, p)| p.name == name);
    let (index, _) = matches.next()?;
    matches.next().is_none().then_some(index)
}

/// An explicit request must resolve exactly. Without one, never reveal a
/// private page just because it is the only installed provider.
pub fn select_provider(providers: &[Manifest], requested: Option<&str>) -> Option<usize> {
    match (requested, providers) {
        (Some(name), _) => resolve(providers, name),
        (None, [only]) if !only.private => Some(0),
        _ => None,
    }
}

/// Only an acknowledged external action may move focus away from a view.
/// Ordinary selections return a frame, including detail and navigation edits.
pub struct Feedback {
    pub release_focus: bool,
    pub notice: Option<&'static str>,
}

// Adapt the original View1 launch receipt here, including receipts recovered
// after a timeout on the same bus. Native hosts do not interpret provider operations.
impl Feedback {
    fn confirmed(outcome: Outcome) -> Option<Self> {
        let Outcome::Confirmed { spawned, saved } = outcome else { return None };
        let notice = match (spawned, saved) {
            (false, _) => Some("실행할 수 없습니다."),
            (true, false) => Some("실행했지만 기록을 저장하지 못했습니다."),
            (true, true) => None,
        };
        Some(Self { release_focus: spawned, notice })
    }
}

pub enum Update {
    List(Vec<Manifest>),
    /// The view ID exposed to the UI identifies this local lease. Only the
    /// worker sees the provider's wire ID, which can repeat after restart.
    Ready(Frame),
    Completed(Feedback),
    Unchanged,
    Error(&'static str),
}

enum Job {
    Discover,
    Refresh(Manifest, String, bool),
    Activate(u64, u64, Selection),
    Close,
}

pub struct Host {
    tx: SyncSender<Job>,
    pending: bool,
    next_scan: Instant,
}

impl Host {
    pub fn new(slot: &'static str, deliver: impl Fn(Update) -> bool + Send + 'static) -> Self {
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut current: Option<Lease> = None;
            while let Ok(job) = rx.recv() {
                let update = match job {
                    Job::Discover => Update::List(discover(slot)),
                    Job::Close => {
                        current = None;
                        Update::Unchanged
                    }
                    Job::Refresh(provider, query, force) => {
                        if query.len() > MAX_QUERY {
                            Update::Error("검색어가 너무 깁니다")
                        } else if let Some(lease) = current.as_mut().filter(|l| l.provider.same_view(&provider)) {
                            match lease.refresh(query, force) {
                                Ok(update) => update,
                                Err(reason) => {
                                    current = None;
                                    Update::Error(reason)
                                }
                            }
                        } else {
                            current = None;
                            match Lease::open(provider, slot, query) {
                                Ok(lease) => {
                                    let frame = lease.present();
                                    current = Some(lease);
                                    Update::Ready(frame)
                                }
                                Err(reason) => Update::Error(reason),
                            }
                        }
                    }
                    Job::Activate(view, rev, selection) => {
                        let result = current.as_mut().filter(|l| l.local_view == view && l.frame.rev == rev)
                            .ok_or("화면이 변경되었습니다")
                            .and_then(|l| l.activate(selection));
                        match result {
                            Ok(update) => update,
                            Err(reason) => {
                                match current.take().and_then(|lease| lease.bus.outcome()) {
                                    Some(outcome) => Feedback::confirmed(outcome)
                                        .map(Update::Completed)
                                        .unwrap_or(Update::Error("처리 결과를 확인하지 못했습니다. 다시 시도하기 전에 확인하세요.")),
                                    None => Update::Error(reason),
                                }
                            }
                        }
                    }
                };
                if !deliver(update) { break; }
            }
        });
        Self { tx, pending: false, next_scan: Instant::now() }
    }

    pub fn pending(&self) -> bool { self.pending }
    pub fn received(&mut self) { self.pending = false; }

    fn submit(&mut self, job: Job) -> bool {
        if self.pending || self.tx.try_send(job).is_err() { return false; }
        self.pending = true;
        true
    }

    pub fn discover(&mut self) -> bool {
        if !self.submit(Job::Discover) { return false; }
        self.next_scan = Instant::now() + SCAN;
        true
    }

    /// Driven only by visible hosts. No polling thread or provider activation.
    pub fn scan_if_due(&mut self) -> Duration {
        let now = Instant::now();
        if now >= self.next_scan && !self.discover() {
            return Duration::from_millis(500);
        }
        self.next_scan.saturating_duration_since(now)
    }
    pub fn close(&mut self) -> bool { self.submit(Job::Close) }
    pub fn refresh(&mut self, manifest: &Manifest, query: &str) -> bool {
        self.submit(Job::Refresh(manifest.clone(), query.into(), false))
    }
    pub fn reload(&mut self, manifest: &Manifest, query: &str) -> bool {
        self.submit(Job::Refresh(manifest.clone(), query.into(), true))
    }
    pub fn activate(&mut self, frame: &Frame, selection: Selection) -> bool {
        self.submit(Job::Activate(frame.view, frame.rev, selection))
    }
}

struct Lease {
    bus: Bus,
    provider: Manifest,
    local_view: u64,
    frame: Frame,
    latest: RequestId,
}

type Result<T> = std::result::Result<T, &'static str>;

impl Lease {
    fn open(provider: Manifest, slot: &str, query: String) -> Result<Self> {
        let req = provider.open(slot, query).ok_or("지원하지 않는 화면입니다")?;
        let (bus, reply) = Bus::open(&provider, &req)?;
        let frame = reply.into_frame(None).ok_or("올바르지 않은 화면 명세")?;
        if frame.query != req.query { return Err("다른 요청에 대한 응답입니다"); }
        let latest = RequestId { view: frame.view, seq: 0 };
        static NEXT_VIEW: AtomicU64 = AtomicU64::new(1);
        let local_view = NEXT_VIEW.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| "화면 식별자가 소진되었습니다")?;
        Ok(Self { bus, provider, local_view, frame, latest })
    }

    fn present(&self) -> Frame {
        Frame { view: self.local_view, ..self.frame.clone() }
    }

    fn refresh(&mut self, query: String, force: bool) -> Result<Update> {
        let field = self.frame.field.id.clone();
        let update = if self.frame.query == query {
            self.snapshot(if force { 0 } else { self.frame.rev })
        } else {
            self.event(self.frame.field.id.clone(), Input::Text(query.clone()))
        }?;
        if self.frame.query == query || self.frame.field.id != field { return Ok(update); }
        // A stale base can force a snapshot of the previous query. Reissue
        // only the latest text against that base, without publishing it first.
        let update = self.event(field, Input::Text(query.clone()))?;
        if self.frame.query != query {
            return Err("다른 요청에 대한 응답입니다");
        }
        Ok(update)
    }

    fn snapshot(&mut self, known: u64) -> Result<Update> {
        let cursor = Cursor { view: self.frame.view, known };
        let reply = self.bus.snapshot(&cursor)?;
        if matches!(reply, Reply::Unchanged { view, rev } if view == cursor.view && rev == known && known != 0) {
            return Ok(Update::Unchanged);
        }
        self.frame = reply.into_frame(Some(&self.frame)).ok_or("화면을 다시 연결하세요")?;
        Ok(Update::Ready(self.present()))
    }

    fn activate(&mut self, selection: Selection) -> Result<Update> {
        let (action, input) = selection.resolve(&self.frame).ok_or("항목이 사라졌습니다")?;
        self.event(action, input)
    }

    fn event(&mut self, action: String, input: Input) -> Result<Update> {
        let id = self.latest.advance().ok_or("화면을 다시 연결하세요")?;
        let event = Event { view: id.view, base: self.frame.rev, seq: id.seq, action, input };
        if !event.allowed(&self.frame) { return Err("지원하지 않는 동작입니다"); }
        let response = self.bus.event(&event)?;
        let reply = response.for_request(self.latest).ok_or("다른 요청에 대한 응답입니다")?;
        if let Input::Item(_) = event.input
            && let Some(feedback) = Feedback::confirmed(Outcome::from_reply(id, &reply))
        {
            return Ok(Update::Completed(feedback));
        }
        match reply {
            Reply::Stale => self.snapshot(0),
            Reply::Rows { .. } | Reply::Snapshot { .. } => {
                let Some(frame) = reply.into_frame(Some(&self.frame)) else {
                    return self.snapshot(0);
                };
                self.frame = frame;
                Ok(Update::Ready(self.present()))
            }
            _ => Err("요청 결과를 확인하지 못했습니다"),
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let cursor = Cursor { view: self.frame.view, known: self.frame.rev };
        self.bus.close(&cursor);
    }
}

#[cfg(test)]
mod registration_tests {
    use super::*;

    fn provider(bus: &str) -> Manifest {
        Manifest {
            bus: bus.into(), name: "sample".into(), title: "Sample".into(),
            slots: vec![WINDOW.into()], priority: 0, private: false, major: MAJOR, minor: 0,
        }
    }

    #[test]
    fn ambiguous_alias_never_redirects_a_package_request() {
        let providers = [provider("org.neuzot.One"), provider("org.neuzot.Two")];
        assert_eq!(select_provider(&providers, Some("sample")), None);
        assert_eq!(select_provider(&providers, None), None);
        assert_eq!(select_provider(&providers, Some("org.neuzot.Two")), Some(1));
        assert_eq!(select_provider(&providers[..1], Some("org.neuzot.Two")), None);
        assert_eq!(select_provider(&providers[..1], Some("sample")), Some(0));
    }

    #[test]
    fn private_provider_requires_explicit_selection() {
        let mut providers = [provider("org.neuzot.One")];
        assert_eq!(select_provider(&providers, None), Some(0));
        providers[0].private = true;
        providers[0].minor = MINOR;
        assert_eq!(select_provider(&providers, None), None);
        assert_eq!(select_provider(&providers, Some("org.neuzot.One")), Some(0));
    }
}
