use crate::renderer::RasterImage;
use crate::services::file_preview::{Content, Event, Reply, Request};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(crate) struct Images {
    size: HashMap<PathBuf, [f32; 2]>,
    loaded: HashMap<PathBuf, RasterImage>,
    wanted: Vec<PathBuf>,
    pending: Option<PathBuf>,
    serial: u64,
    pub revision: u64,
}

impl Images {
    pub fn clear(&mut self) {
        self.size.clear();
        self.loaded.clear();
        self.wanted.clear();
        self.pending = None;
    }

    pub fn begin_frame(&mut self) {
        self.wanted.clear();
    }

    pub fn size(&self, path: &Path) -> Option<[f32; 2]> {
        self.size.get(path).copied()
    }

    pub fn visible(&mut self, path: &Path) -> Option<&RasterImage> {
        self.wanted.push(path.to_owned());
        self.loaded.get(path)
    }

    pub fn next_request(&mut self) -> Option<Request> {
        // Keep dimensions for scrolling, but bound decoded images to the viewport.
        self.loaded.retain(|p, _| self.wanted.contains(p));
        if self.pending.is_some() {
            return None;
        }
        let path = self
            .wanted
            .iter()
            .find(|p| !self.loaded.contains_key(*p) && self.size.get(*p) != Some(&[0., 0.]))?
            .clone();
        self.serial = self.serial.wrapping_add(1);
        self.pending = Some(path.clone());
        Some(Request::Image {
            serial: self.serial,
            path,
        })
    }

    pub fn receive(&mut self, reply: Reply) -> bool {
        if reply.serial != self.serial {
            return false;
        }
        let Some(path) = self.pending.take() else {
            return false;
        };
        let size = if let Event::Loaded(Ok(Content::Image(image))) = reply.event {
            let size = [image.width() as f32, image.height() as f32];
            self.loaded.insert(path.clone(), image);
            size
        } else {
            [0., 0.]
        };
        if self.size.insert(path, size) != Some(size) {
            self.revision = self.revision.wrapping_add(1);
        }
        true
    }
}
