use super::{Change, Changes, session::Session};
use neuzot_terminal_protocol::{Action, Event, Frame, MAX_SESSIONS, Request, Tab};
use portable_pty::PtySize;
use std::{ffi::OsString, io, os::unix::ffi::OsStringExt, path::PathBuf};

#[derive(Default)]
pub(super) struct View {
    pub epoch: u64,
    pub selected: u64,
}

pub(super) struct Registry {
    tabs: Vec<Session>,
    last: u64,
    next: u64,
    changes: Changes,
}

impl Registry {
    pub fn new(changes: Changes) -> Self {
        Self { tabs: Vec::new(), last: 0, next: 1, changes }
    }

    pub fn empty(&self) -> bool {
        self.tabs.is_empty()
    }

    fn get(&self, id: u64) -> Option<&Session> {
        self.tabs.iter().find(|s| s.id == id)
    }

    pub fn probe(&self, view: &View, epoch: u64, id: u64) -> bool {
        epoch != view.epoch || id != view.selected || self.get(id).is_none_or(Session::sensitive)
    }

    pub fn frame(&self, view: &View) -> Frame {
        let mut frame = Frame::default();
        if let Some(session) = self.get(view.selected) {
            frame = session.frame();
            frame.selected = session.id;
        }
        frame.tabs = self.tabs.iter().map(|s| Tab {
            id: s.id,
            title: s.title.clone(),
            alive: s.alive(),
        }).collect();
        frame
    }

    fn open(&mut self, cwd: Option<PathBuf>, size: PtySize) -> io::Result<u64> {
        if self.tabs.len() >= MAX_SESSIONS {
            return Err(io::ErrorKind::ResourceBusy.into());
        }
        let id = self.next;
        let tab = Session::open(id, format!("PS {id}"), cwd, size, self.changes.clone())?;
        self.next += 1;
        self.tabs.push(tab);
        let _ = self.changes.send(Change::Tabs);
        Ok(id)
    }

    fn close(&mut self, selected: u64, id: u64) -> io::Result<u64> {
        let index = self.tabs.iter().position(|s| s.id == id).ok_or(io::ErrorKind::NotFound)?;
        self.tabs.remove(index);
        let _ = self.changes.send(Change::Tabs);
        if selected != id {
            return Ok(selected);
        }
        Ok(self.tabs.get(index).or_else(|| self.tabs.last()).map_or(0, |s| s.id))
    }

    fn restart(&mut self, id: u64, size: PtySize) -> io::Result<u64> {
        let tab = self.tabs.iter_mut().find(|s| s.id == id).ok_or(io::ErrorKind::NotFound)?;
        // Only retire the old shell once the replacement has started. Its
        // public label survives, but queued input for its ID cannot follow.
        *tab = Session::open(self.next, tab.title.clone(), tab.cwd.clone(), size, self.changes.clone())?;
        self.next += 1;
        let _ = self.changes.send(Change::Tabs);
        Ok(tab.id)
    }

    pub fn dispatch(&mut self, view: &mut View, request: Request) -> io::Result<Option<Event>> {
        let Request { epoch, id, cols, rows, action } = request;
        let size = PtySize {
            cols: cols.clamp(20, 240),
            rows: rows.clamp(6, 120),
            pixel_width: 0,
            pixel_height: 0,
        };
        let target = match action {
            Action::Attach if self.empty() => self.open(None, size),
            Action::Attach => Ok(self.get(id).or_else(|| self.get(self.last))
                .unwrap_or(&self.tabs[0]).id),
            Action::New(path) => {
                let cwd = (!path.is_empty()).then(|| PathBuf::from(OsString::from_vec(path)));
                self.open(cwd, size)
            }
            Action::Select => self.get(id).map(|s| s.id).ok_or_else(|| io::ErrorKind::NotFound.into()),
            Action::Close => self.close(view.selected, id),
            Action::Restart if id == view.selected => self.restart(id, size),
            Action::Restart => Err(io::ErrorKind::InvalidInput.into()),
            action => {
                // Data never implicitly creates a session or targets the new
                // occupant of an index removed by a different connection.
                if epoch != view.epoch || id != view.selected {
                    return Ok(None);
                }
                let Some(session) = self.get(id) else { return Ok(None) };
                let changed = match action {
                    Action::Input(bytes) => session.write(bytes, false)?,
                    Action::Paste(bytes) => session.write(bytes, true)?,
                    Action::Resize => session.resize(size),
                    Action::Scroll(delta) => session.scroll(delta),
                    Action::Latest => session.scroll(i32::MIN),
                    _ => return Err(io::ErrorKind::InvalidInput.into()),
                };
                if changed {
                    let _ = self.changes.send(Change::Screen(id));
                }
                return Ok(None);
            }
        };
        let ok = target.is_ok();
        if let Ok(id) = target {
            self.last = id;
            view.selected = id;
            if let Some(tab) = self.get(id) && tab.resize(size) {
                let _ = self.changes.send(Change::Screen(id));
            }
        }
        view.epoch = epoch;
        Ok(Some(Event::Reply(epoch, ok, self.frame(view))))
    }
}
