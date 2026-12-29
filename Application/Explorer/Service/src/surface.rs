//! One application model per host. Query, paging and navigation survive a
//! section switch. The service shares only the desktop catalog and history.
use crate::{app_view::Catalog, folder_view::{FolderView, Outcome}};
use neuzot_explorer::{Section, apps::{self, now_unix_secs, record_attempt}};
use neuzot_proto::view::{Event, Frame, Input, Open, PAGE, WINDOW};
use neuzot_view_provider::Change;
use std::sync::{Arc, Mutex};
use zbus::fdo;

pub struct Surface {
    catalog: Arc<Mutex<Catalog>>,
    window: bool,
    section: Section,
    app_generation: u64,
    app_offset: usize,
    app_query: String,
    folder: Option<FolderView>,
}

fn unavailable<T>(_: T) -> fdo::Error {
    fdo::Error::Failed("Explorer catalog unavailable".into())
}

impl Surface {
    pub fn new(catalog: Arc<Mutex<Catalog>>, open: Open) -> Self {
        Self {
            catalog, window: open.slot == WINDOW, section: Section::Apps,
            app_generation: 0, app_query: open.query, app_offset: 0, folder: None,
        }
    }
}

impl neuzot_view_provider::Surface for Surface {
    fn render(&mut self, view: u64, rev: u64) -> fdo::Result<Frame> {
        match self.section {
            Section::Apps => {
                let catalog = self.catalog.lock().map_err(unavailable)?;
                self.app_generation = catalog.generation;
                let (frame, offset) = catalog.screen(
                    view, rev, self.app_query.clone(), self.app_offset, self.window,
                );
                self.app_offset = offset;
                Ok(frame)
            }
            Section::Files => Ok(self.folder.get_or_insert_with(FolderView::home).screen(view, rev)),
        }
    }

    fn refresh(&mut self, force: bool) -> fdo::Result<bool> {
        match self.section {
            Section::Apps => Ok(self.app_generation != self.catalog.lock().map_err(unavailable)?.generation),
            Section::Files => Ok(self.folder.as_mut().is_some_and(|folder| {
                if force { folder.refresh() } else { folder.refresh_if_changed() }
            })),
        }
    }

    fn event(&mut self, req: &Event) -> fdo::Result<Change> {
        match self.section {
            Section::Files => {
                let Some(folder) = self.folder.as_mut() else { return Ok(Change::Stale) };
                match folder.event(req) {
                    Outcome::Apps => self.section = Section::Apps,
                    Outcome::Changed => {}
                    Outcome::Opened(spawned) => return Ok(Change::Launched { spawned, saved: true }),
                }
            }
            Section::Apps if self.window && req.action == "files" && req.input == Input::Press => {
                if let Some(folder) = &mut self.folder { folder.refresh(); }
                self.section = Section::Files;
            }
            Section::Apps => {
                let mut catalog = self.catalog.lock().map_err(unavailable)?;
                if self.app_generation != catalog.generation { return Ok(Change::Stale); }
                match &req.input {
                    Input::Item(id) => {
                        let Some(app) = catalog.apps.iter().find(|app| app.id == *id).cloned() else {
                            return Ok(Change::Stale);
                        };
                        // Frequency counts attempts, including launch failures.
                        let history = record_attempt(&catalog.apps, id, now_unix_secs());
                        let saved = history.is_ok();
                        if let Ok(history) = history { catalog.history = history; }
                        catalog.generation += 1;
                        drop(catalog);
                        return Ok(Change::Launched { spawned: apps::start(&app).is_ok(), saved });
                    }
                    Input::Text(s) => {
                        self.app_query.clone_from(s);
                        self.app_offset = 0;
                    }
                    Input::Press if req.action == "next" => self.app_offset += PAGE,
                    Input::Press if req.action == "prev" => self.app_offset = self.app_offset.saturating_sub(PAGE),
                    _ => return Ok(Change::Conflict),
                }
            }
        }
        Ok(Change::Render)
    }
}
