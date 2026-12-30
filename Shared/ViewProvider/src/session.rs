//! A provider owns the application state. The session owns the exact page
//! issued to one caller, including the action allowlist and sequence numbers.
use neuzot_proto::view::{Cursor, Event, Frame, Input, Reply};
use zbus::fdo;

pub enum Change {
    Render,
    Stale,
    Conflict,
    Launched { spawned: bool, saved: bool },
}

/// Called on a blocking worker, serialized per lease, never under the registry
/// lock. Only explicit item activations may report an external launch.
pub trait Surface: Send + 'static {
    fn render(&mut self, view: u64, rev: u64) -> fdo::Result<Frame>;
    fn refresh(&mut self, force: bool) -> fdo::Result<bool>;
    fn event(&mut self, event: &Event) -> fdo::Result<Change>;
}

pub(super) struct Session {
    surface: Box<dyn Surface>,
    frame: Frame,
    last: Option<(Event, Reply)>,
}

fn render(surface: &mut dyn Surface, view: u64, rev: u64) -> fdo::Result<Frame> {
    let frame = surface.render(view, rev)?;
    if frame.view != view || frame.rev != rev || !frame.validate() {
        return Err(fdo::Error::Failed("Invalid provider frame".into()));
    }
    Ok(frame)
}

impl Session {
    pub fn new(mut surface: Box<dyn Surface>, id: u64, query: &str) -> fdo::Result<Self> {
        let frame = render(&mut *surface, id, 1)?;
        if frame.query != query {
            return Err(fdo::Error::Failed("Mismatched initial query".into()));
        }
        Ok(Self { surface, frame, last: None })
    }

    pub fn snapshot(&self) -> Reply {
        Reply::Snapshot { frame: self.frame.clone() }
    }

    fn redraw(&mut self) -> fdo::Result<Frame> {
        let rev = self.frame.rev.checked_add(1)
            .ok_or_else(|| fdo::Error::Failed("Revision exhausted".into()))?;
        render(&mut *self.surface, self.frame.view, rev)
    }

    pub fn refresh(&mut self, cursor: Cursor) -> fdo::Result<Reply> {
        if self.surface.refresh(cursor.known == 0)? {
            self.frame = self.redraw()?;
        }
        if cursor.known == self.frame.rev {
            Ok(Reply::Unchanged { view: cursor.view, rev: cursor.known })
        } else {
            Ok(self.snapshot())
        }
    }

    pub fn event(&mut self, request: Event) -> fdo::Result<Reply> {
        if let Some((last, reply)) = &self.last {
            if last == &request { return Ok(reply.clone()); }
            if request.seq <= last.seq { return Ok(Reply::Conflict); }
        }
        if !request.allowed(&self.frame) { return Ok(Reply::Stale); }
        let reply = match self.surface.event(&request)? {
            Change::Stale => Reply::Stale,
            Change::Conflict => Reply::Conflict,
            Change::Render => {
                let next = self.redraw()?;
                let reply = Reply::update(&self.frame, &next);
                self.frame = next;
                reply
            }
            Change::Launched { spawned, saved } if matches!(request.input, Input::Item(_)) => {
                let (view, seq) = (request.view, request.seq);
                if spawned { Reply::Spawned { view, seq, saved } }
                else { Reply::Failed { view, seq, saved } }
            }
            Change::Launched { .. } => Reply::Conflict,
        };
        self.last = Some((request, reply.clone()));
        Ok(reply)
    }
}
