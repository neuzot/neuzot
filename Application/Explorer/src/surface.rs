//! One state machine per host view. The app query/page and native file
//! location/filter survive a switch, without being shared between windows.
use crate::{app_view::{self, Catalog}, folder_view::{FolderView, Outcome}};
use neuzot_explorer::apps::{self, now_unix_secs, record_attempt};
use neuzot_proto::view::{Cursor, Event, Frame, Input, Open, PAGE, Reply};
use std::sync::Mutex;
use zbus::fdo;

use neuzot_explorer::Section;

pub struct Surface {
    window: bool,
    section: Section,
    app_generation: u64,
    app_offset: usize,
    app_query: String,
    folder: Option<FolderView>,
    frame: Frame,
    last: Option<(Event, Reply)>,
}

fn unavailable<T>(_: T) -> fdo::Error {
    fdo::Error::Failed("Explorer catalog unavailable".into())
}

impl Surface {
    pub fn new(catalog: &Catalog, id: u64, open: Open) -> Self {
        let window = open.slot == "window";
        let (frame, app_offset) = catalog.screen(id, 1, open.query.clone(), 0, window);
        Self {
            window, section: Section::Apps, app_generation: catalog.generation,
            app_query: open.query, app_offset, frame, folder: None, last: None,
        }
    }

    fn snapshot(&self) -> Reply {
        Reply::Snapshot { frame: self.frame.clone() }
    }

    pub fn initial(&self) -> Reply { self.snapshot() }

    fn show_apps(&mut self, catalog: &Catalog) {
        self.section = Section::Apps;
        self.app_generation = catalog.generation;
        (self.frame, self.app_offset) = catalog.screen(
            self.frame.view, self.frame.rev + 1, self.app_query.clone(), self.app_offset, self.window,
        );
    }

    fn show_files(&mut self) {
        self.section = Section::Files;
        let folder = self.folder.get_or_insert_with(FolderView::home);
        self.frame = folder.screen(self.frame.view, self.frame.rev + 1);
    }

    pub fn refresh(&mut self, catalog: &Mutex<Catalog>, cursor: Cursor) -> fdo::Result<Reply> {
        match self.section {
            Section::Apps => {
                let catalog = catalog.lock().map_err(unavailable)?;
                if self.app_generation != catalog.generation { self.show_apps(&catalog); }
            }
            Section::Files => {
                let changed = self.folder.as_mut().is_some_and(|folder| {
                    if cursor.known == 0 { folder.refresh() } else { folder.refresh_if_changed() }
                });
                if changed { self.show_files(); }
            }
        }
        if cursor.known == self.frame.rev {
            Ok(Reply::Unchanged { view: cursor.view, rev: cursor.known })
        } else {
            Ok(self.snapshot())
        }
    }

    pub fn event(&mut self, catalog: &Mutex<Catalog>, req: Event) -> fdo::Result<Reply> {
        if let Some((last, reply)) = &self.last {
            if last == &req { return Ok(reply.clone()); }
            if req.seq <= last.seq { return Ok(Reply::Conflict); }
        }
        if !req.allowed(&self.frame) { return Ok(Reply::Stale); }

        let result = match self.section {
            Section::Files => {
                let Some(folder) = self.folder.as_mut() else { return Ok(Reply::Stale) };
                match folder.event(&req) {
                    Outcome::Apps => {
                        let apps = catalog.lock().map_err(unavailable)?;
                        self.show_apps(&apps);
                        self.snapshot()
                    }
                    Outcome::Changed => {
                        self.show_files();
                        self.snapshot()
                    }
                    Outcome::Opened(ok) => completion(&req, ok, true),
                }
            }
            Section::Apps if self.window && req.action == "files" && req.input == Input::Press => {
                if let Some(folder) = &mut self.folder { folder.refresh(); }
                self.show_files();
                self.snapshot()
            }
            Section::Apps => {
                let mut catalog = catalog.lock().map_err(unavailable)?;
                if self.app_generation != catalog.generation { return Ok(Reply::Stale); }
                match &req.input {
                    Input::Item(id) => {
                        let Some(app) = catalog.apps.iter().find(|app| app.id == *id).cloned() else {
                            return Ok(Reply::Stale);
                        };
                        // Frequency counts attempts, including launch failures.
                        let history = record_attempt(&catalog.apps, id, now_unix_secs());
                        let saved = history.is_ok();
                        if let Ok(history) = history { catalog.history = history; }
                        catalog.generation += 1;
                        drop(catalog);
                        completion(&req, apps::start(&app).is_ok(), saved)
                    }
                    input => {
                        match input {
                            Input::Text(s) => {
                                self.app_query.clone_from(s);
                                self.app_offset = 0;
                            }
                            Input::Press if req.action == "next" => self.app_offset += PAGE,
                            Input::Press if req.action == "prev" =>
                                self.app_offset = self.app_offset.saturating_sub(PAGE),
                            _ => return Ok(Reply::Conflict),
                        }
                        self.show_apps(&catalog);
                        app_view::changes(&self.frame, req.base)
                    }
                }
            }
        };
        self.last = Some((req, result.clone()));
        Ok(result)
    }
}

fn completion(req: &Event, spawned: bool, saved: bool) -> Reply {
    let (view, seq) = (req.view, req.seq);
    if spawned { Reply::Spawned { view, seq, saved } }
    else { Reply::Failed { view, seq, saved } }
}
