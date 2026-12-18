//! Preview selection has a separate generation from directory reads, file
//! operations and clipboard feedback. Only the visible selection can publish.
use super::files::{Action, FilesState, Row};
use crate::config::UiLanguage;
use crate::renderer::RasterImage;
use crate::services::file_preview::{Content, Error, Event, Reply, Request, TextKind};
mod columns;
pub use columns::{Column, Columns};
use std::path::{Path, PathBuf};

pub struct Preview {
    pub enabled: bool,
    pub content: Option<Content>,
    pub page: u32,
    pub playing: bool,
    pub zoom: f32,
    pub pan: [f32; 2],
    pub scroll: usize,
    pub max_scroll: usize,
    pub visible: usize,
    pub columns: Columns,
    pending_folder: Option<PathBuf>,
    /// Panel and raster viewport in logical surface coordinates.
    pub bounds: [f32; 4],
    pub viewport: [f32; 4],
    pub(crate) layout: crate::ui::files_tab::TextLayout,
    path: Option<PathBuf>,
    show_hidden: bool,
    requested_page: u32,
    requested_playback: bool,
    serial: u64,
    error: Option<Error>,
    drag: Option<[f32; 2]>,
}

impl Default for Preview {
    fn default() -> Self {
        Self {
            enabled: false,
            content: None,
            page: 1,
            playing: false,
            zoom: 1.,
            pan: [0.; 2],
            scroll: 0,
            max_scroll: 0,
            visible: 0,
            columns: Columns::default(),
            pending_folder: None,
            bounds: [0.; 4],
            viewport: [0.; 4],
            layout: Default::default(),
            path: None,
            show_hidden: false,
            requested_page: 0,
            requested_playback: false,
            serial: 0,
            error: None,
            drag: None,
        }
    }
}

impl Preview {
    pub fn failed(&self) -> bool {
        self.error.is_some()
    }

    pub fn message(&self, lang: UiLanguage) -> Option<&'static str> {
        Some(match self.error {
            Some(_) if matches!(self.content, Some(Content::Video(_))) => {
                lang.pick("재생할 수 없습니다", "Cannot play video")
            }
            Some(Error::Unavailable) => lang.pick("항목을 읽을 수 없습니다", "Cannot read item"),
            Some(Error::Unsupported) => {
                lang.pick("미리볼 수 없는 형식입니다", "Unsupported file type")
            }
            Some(Error::TooLarge) => lang.pick("미리보기에 너무 큽니다", "Too large to preview"),
            Some(Error::Decoder) => {
                lang.pick("미리보기 도구가 없습니다", "Preview tool unavailable")
            }
            Some(Error::Failed) => lang.pick(
                "미리보기 실패 · F5로 재시도",
                "Preview failed · F5 to retry",
            ),
            None if self.content.is_some() || !self.columns.panes().is_empty() => return None,
            None if self.path.is_some() => lang.pick("불러오는 중…", "Loading…"),
            None => lang.pick("파일이나 폴더를 선택하세요", "Select a file or folder"),
        })
    }

    pub fn invalidate(&mut self) {
        self.requested_page = 0;
    }

    /// Coalesce all input in one event-loop dispatch before starting I/O.
    /// When hidden, promptly release the document, thumbnail and decoder.
    pub fn sync(&mut self, path: Option<&Path>, show_hidden: bool) -> Option<Request> {
        let path = path.filter(|_| self.enabled);
        let changed =
            self.path.as_deref() != path || (path.is_some() && show_hidden != self.show_hidden);
        if changed || (path.is_some() && self.requested_page != self.page) {
            // Preserve the zoom across pages of the same document. Replacing
            // the whole view drops cached text and old pan/scroll gestures.
            let page = if changed { 1 } else { self.page };
            *self = Self {
                enabled: self.enabled,
                serial: self.serial.wrapping_add(1),
                path: path.map(Path::to_owned),
                show_hidden,
                page,
                requested_page: page,
                zoom: if changed { 1. } else { self.zoom },
                ..Self::default()
            };
            return Some(match path {
                Some(path) => Request::Load {
                    serial: self.serial,
                    path: path.to_owned(),
                    page,
                    show_hidden,
                },
                None => Request::Cancel,
            });
        }
        if self.columns.next_folder() != self.pending_folder.as_deref() {
            self.serial = self.serial.wrapping_add(1);
            self.error = None;
            self.pending_folder = self.columns.next_folder().map(Path::to_owned);
            return Some(match &self.pending_folder {
                Some(path) => Request::Folder {
                    serial: self.serial,
                    path: path.clone(),
                    show_hidden,
                },
                None => Request::Cancel,
            });
        }
        if self.requested_playback != self.playing {
            self.requested_playback = self.playing;
            return Some(Request::Playback {
                serial: self.serial,
                playing: self.playing,
            });
        }
        None
    }

    pub fn receive(&mut self, reply: Reply) -> bool {
        if reply.serial != self.serial || !self.enabled || self.path.is_none() {
            return false;
        }
        match reply.event {
            Event::Folder {
                directory,
                entries,
                truncated,
            } => {
                let expected = self.pending_folder.as_deref().or(self.path.as_deref());
                if expected != Some(directory.path())
                    || self.columns.next_folder() != self.pending_folder.as_deref()
                {
                    return false;
                }
                self.pending_folder = None;
                self.columns
                    .push(self.serial, directory, entries, truncated);
            }
            Event::Loaded(Ok(content)) => self.content = Some(content),
            Event::Loaded(Err(error)) => self.error = Some(error),
            Event::Frame(frame) if self.playing => self.content = Some(Content::Video(frame)),
            Event::Frame(_) => return false,
            Event::Ended | Event::PlaybackFailed => {
                self.playing = false;
                self.requested_playback = false;
                self.error = matches!(reply.event, Event::PlaybackFailed).then_some(Error::Failed);
            }
        }
        true
    }

    pub fn worker_failed(&mut self) {
        self.playing = false;
        self.requested_playback = false;
        self.error = Some(Error::Failed);
    }

    fn raster(&self) -> Option<&RasterImage> {
        match &self.content {
            Some(Content::Image(image) | Content::Pdf { image, .. }) => Some(image),
            _ => None,
        }
    }

    pub fn allows(&self, action: Action) -> bool {
        use Action::*;
        self.enabled
            && match action {
                ZoomIn => self.raster().is_some() && self.zoom < 4.,
                ZoomOut => self.raster().is_some() && self.zoom > 0.5,
                ZoomFit => self.raster().is_some(),
                PreviousPage => matches!(self.content, Some(Content::Pdf { .. })) && self.page > 1,
                NextPage => {
                    matches!(self.content, Some(Content::Pdf { pages, .. }) if self.page < pages)
                }
                TogglePlayback => matches!(self.content, Some(Content::Video(_))),
                _ => false,
            }
    }

    pub fn apply(&mut self, action: Action) {
        use Action::*;
        if !self.allows(action) {
            return;
        }
        match action {
            ZoomIn => self.zoom += 0.25,
            ZoomOut => self.zoom -= 0.25,
            ZoomFit => self.zoom = 1.,
            NextPage => self.page += 1,
            PreviousPage => self.page -= 1,
            TogglePlayback => {
                self.playing = !self.playing;
                self.error = None;
            }
            _ => return,
        }
        if self.zoom <= 1. {
            self.pan = [0.; 2];
        }
    }

    fn scroll_by(&mut self, lines: isize) {
        self.scroll = self
            .scroll
            .saturating_add_signed(lines)
            .min(self.max_scroll);
    }

    /// File search stays focused. Only consume editor keys when the current
    /// document actually owns the corresponding navigation or zoom operation.
    pub fn key(&mut self, key: u32, ctrl: bool, shift: bool, alt: bool) -> bool {
        use Action::*;
        if !self.enabled {
            return false;
        }
        // While a page is decoding, reserve its zoom shortcuts so a fast
        // second keypress cannot change the persistent drawer font size.
        let zoom_target =
            self.raster().is_some() || (self.content.is_none() && self.columns.panes().is_empty());
        let action = match key {
            62 if !ctrl && !alt && !shift && self.allows(TogglePlayback) => TogglePlayback,
            105 | 106 if alt && !ctrl && matches!(self.content, Some(Content::Pdf { .. })) => {
                if key == 105 { PreviousPage } else { NextPage }
            }
            13 | 78 if ctrl && !alt && zoom_target => ZoomIn,
            12 | 74 if ctrl && !alt && zoom_target => ZoomOut,
            11 | 82 if ctrl && !shift && !alt && zoom_target => ZoomFit,
            103 | 105 | 106 | 108
                if ctrl && !shift && !alt && self.zoom > 1. && self.raster().is_some() =>
            {
                let axis = usize::from(key == 103 || key == 108);
                let delta = if key == 103 || key == 105 {
                    -0.25
                } else {
                    0.25
                };
                self.pan[axis] = (self.pan[axis] + delta).clamp(-1., 1.);
                return true;
            }
            104 | 109 if !alt && !ctrl && self.max_scroll > 0 => {
                let step = self.visible.saturating_sub(1).max(1) as isize;
                self.scroll_by(if key == 104 { -step } else { step });
                return true;
            }
            _ => return false,
        };
        self.apply(action);
        true
    }

    pub fn wheel(&mut self, x: f32, y: f32, delta: i32, ctrl: bool) -> bool {
        if !self.enabled || !contains(self.bounds, x, y) {
            return false;
        }
        if let Some(col) = self
            .columns
            .panes_mut()
            .iter_mut()
            .find(|col| contains(col.bounds, x, y))
        {
            col.scroll = col
                .scroll
                .saturating_add_signed(delta.signum() as isize * 3)
                .min(col.max_scroll());
            return true;
        }
        match &self.content {
            Some(Content::Pdf { .. }) if !ctrl && self.zoom <= 1. => {
                self.apply(if delta > 0 {
                    Action::NextPage
                } else {
                    Action::PreviousPage
                });
            }
            Some(Content::Image(_) | Content::Pdf { .. }) => {
                self.apply(if delta > 0 {
                    Action::ZoomOut
                } else {
                    Action::ZoomIn
                });
            }
            _ => self.scroll_by(delta.signum() as isize * 3),
        }
        true
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn start_drag(&mut self, x: f32, y: f32) -> bool {
        if self.enabled
            && self.raster().is_some()
            && self.zoom > 1.
            && contains(self.viewport, x, y)
        {
            self.drag = Some([x, y]);
            return true;
        }
        false
    }

    pub fn drag_to(&mut self, x: f32, y: f32) -> bool {
        let Some(last) = self.drag.take() else {
            return false;
        };
        let Some(image) = self.raster() else {
            return false;
        };
        let [_, _, w, h] = self.viewport;
        let [iw, ih] = image.scaled_size([w, h], self.zoom);
        let move_by = |old: f32, delta: f32, extra: f32| {
            if extra > 0.01 {
                (old + 2. * delta / extra).clamp(-1., 1.)
            } else {
                0.
            }
        };
        self.pan = [
            move_by(self.pan[0], last[0] - x, iw - w),
            move_by(self.pan[1], last[1] - y, ih - h),
        ];
        self.drag = Some([x, y]);
        true
    }

    pub fn end_drag(&mut self) -> bool {
        self.drag.take().is_some()
    }
}

fn contains([left, top, w, h]: [f32; 4], x: f32, y: f32) -> bool {
    x >= left && y >= top && x < left + w && y < top + h
}

impl FilesState {
    /// Name the document and controls without copying private file contents
    /// into status announcements on every frame.
    pub fn preview_status(&self, lang: UiLanguage) -> String {
        let p = &self.preview;
        if let Some(message) = p.message(lang) {
            return message.into();
        }
        let Some(row) = self.page.current() else {
            return Action::TogglePreview.label(lang).into();
        };
        let name = row.name();
        if !p.columns.panes().is_empty() {
            return format!("{} · {name}", lang.pick("폴더", "Folder"));
        }
        let percent = p.zoom * 100.;
        let kind = match &p.content {
            Some(Content::Text { kind, .. }) => match kind {
                TextKind::Plain => lang.pick("텍스트", "Text"),
                TextKind::Code => lang.pick("코드", "Code"),
                TextKind::Markdown => "Markdown",
            },
            Some(Content::Image(_)) => {
                return format!("{} · {name} · {percent:.0}%", lang.pick("이미지", "Image"));
            }
            Some(Content::Pdf { pages, .. }) => {
                return format!("PDF · {name} · {}/{pages} · {percent:.0}%", p.page);
            }
            Some(Content::Video(_)) => lang.pick("동영상", "Video"),
            None => return String::new(),
        };
        format!("{kind} · {name}")
    }

    pub fn receive_preview(&mut self, reply: Reply) -> bool {
        let listed = matches!(reply.event, Event::Folder { .. });
        if !self.preview.receive(reply) {
            return false;
        }
        if let Some(path) = self.child_focus.take()
            && listed
            && let Some(col) = self.preview.columns.panes().last()
            && col.directory.path() != path
        {
            let Some((index, item)) = col
                .rows
                .iter()
                .enumerate()
                .find(|(_, row)| row.path().is_some_and(|p| path.starts_with(p)))
            else {
                self.notice = Some(super::files::Notice::Local(
                    neuzot_file_system::Error::Changed,
                ));
                return true;
            };
            if item.path() != Some(path.as_path()) && item.folder_path().is_some() {
                self.child_focus = Some(path);
            }
            self.preview.columns.select(col.id, index);
        }
        true
    }

    pub fn sync_preview(&mut self, visible: bool, preedit: &str) -> Option<Request> {
        if visible
            && self.preview.enabled
            && self.editing.is_some()
            && self.preview.columns.active().is_some()
        {
            return None;
        }
        if !visible && self.preview.enabled && self.child_focus.is_none() {
            self.child_focus = self.child_path();
        }
        let row = if visible
            && self.preview.enabled
            && self.editing.is_none()
            && self.busy != Some(super::files::Busy::Reading)
        {
            self.sync_filter(preedit);
            self.page.current()
        } else {
            None
        };
        let path = row.and_then(Row::path);
        let request = self
            .preview
            .sync(path, self.page.local() && self.show_hidden);
        if path.is_none() {
            if visible && self.busy.is_none() && self.editing.is_none() {
                self.child_focus = None;
            }
            self.preview.error = matches!(row, Some(Row::Object(_))).then_some(Error::Unavailable);
        }
        request
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::UiLanguage::{En, Ko};
    use crate::services::store_client::LocusObject;
    use crate::state::files::{Location, Page};

    fn image() -> RasterImage {
        RasterImage::new(2, 1, vec![255; 8]).unwrap()
    }

    fn load(p: &mut Preview, name: &str, page: u32) -> u64 {
        let Some(Request::Load {
            serial,
            page: requested,
            ..
        }) = p.sync(Some(Path::new(name)), false)
        else {
            panic!("Expected a new request for {name}")
        };
        assert_eq!(requested, page);
        serial
    }

    #[test]
    fn new_selection_or_dismissal_owns_the_only_visible_reply() {
        let mut p = Preview::default();
        let a = Some(Path::new("/a"));
        assert!(p.sync(a, false).is_none());
        p.enabled = true;
        let old = load(&mut p, "/a", 1);
        assert!(p.sync(a, false).is_none());
        let current = load(&mut p, "/b", 1);
        assert!(!p.receive(Reply {
            serial: old,
            event: Event::Loaded(Ok(Content::Image(image())))
        }));
        assert!(p.content.is_none());
        assert!(p.receive(Reply {
            serial: current,
            event: Event::Loaded(Err(Error::Unsupported))
        }));
        assert_eq!(p.message(Ko), Some("미리볼 수 없는 형식입니다"));
        assert_eq!(p.message(En), Some("Unsupported file type"));
        p.invalidate();
        let retry = load(&mut p, "/b", 1);
        assert_ne!(current, retry);
        assert!(!p.failed());
        p.enabled = false;
        assert_eq!(p.sync(a, false), Some(Request::Cancel));
        assert!(!p.receive(Reply {
            serial: retry,
            event: Event::Loaded(Ok(Content::Image(image())))
        }));
        assert!(p.sync(a, false).is_none());
        assert!(p.content.is_none());
    }

    #[test]
    fn store_preview_follows_filter_without_launching_or_exposing_document_text() {
        let mut f = FilesState::new("/test".into());
        f.page = Page::new(Location::Objects("Test".into()));
        let object = |id, path: &str| {
            Row::Object(LocusObject {
                id,
                title: format!("Doc {id}"),
                backing_path: path.into(),
                mime_type: "text/plain".into(),
                tags: vec![],
                spaces: vec![],
                last_used_at: 0,
            })
        };
        f.page.install(
            None,
            vec![object(1, "relative"), object(2, "/work/a.txt")],
            None,
        );
        f.preview.enabled = true;
        assert_eq!(f.sync_preview(true, ""), None);
        assert_eq!(f.preview_status(En), "Cannot read item");
        assert_eq!(f.preview_status(Ko), "항목을 읽을 수 없습니다");
        f.page.input.insert_text("Doc ");
        let Some(Request::Load { serial, path, .. }) = f.sync_preview(true, "2") else {
            panic!("Expected Store file")
        };
        assert_eq!(path, Path::new("/work/a.txt"));
        assert!(f.preview.receive(Reply {
            serial,
            event: Event::Loaded(Ok(Content::Text {
                text: "Private file contents".into(),
                kind: TextKind::Plain,
                truncated: false
            })),
        }));
        assert_eq!(f.preview_status(Ko), "텍스트 · Doc 2");
        assert_eq!(f.preview_status(En), "Text · Doc 2");
        assert_eq!(f.escape(), Some(Action::TogglePreview));
        f.editing = Some(Action::Rename);
        assert_eq!(f.escape(), Some(Action::Cancel));
        assert_eq!(f.sync_preview(true, ""), Some(Request::Cancel));
        assert_eq!(f.page.input.text, "Doc ");
        f.editing = None;
        f.preview.enabled = false;
        assert_eq!(f.escape(), Some(Action::Clear));
    }

    #[test]
    fn pdf_clamps_page_and_zoom_and_drags_only_the_visible_image() {
        let mut p = Preview {
            enabled: true,
            ..Preview::default()
        };
        let first = load(&mut p, "/doc.pdf", 1);
        let page = || {
            Event::Loaded(Ok(Content::Pdf {
                image: image(),
                pages: 2,
            }))
        };
        assert!(p.receive(Reply {
            serial: first,
            event: page()
        }));
        assert!(!p.allows(Action::PreviousPage));
        assert!(p.key(106, false, false, true));
        let next = load(&mut p, "/doc.pdf", 2);
        for key in [11, 12, 13] {
            assert!(p.key(key, true, false, false));
        }
        assert!(!p.key(11, true, true, false));
        assert_eq!(p.zoom, 1.);
        assert!(!p.receive(Reply {
            serial: first,
            event: page()
        }));
        assert!(p.receive(Reply {
            serial: next,
            event: page()
        }));
        assert!(!p.allows(Action::NextPage));
        p.bounds = [20., 10., 100., 120.];
        p.viewport = [20., 30., 100., 100.];
        assert!(!p.wheel(18., 50., 1, false));
        assert!(p.wheel(80., 50., -1, true));
        assert_eq!(p.zoom, 1.25);
        assert!(!p.start_drag(50., 25.));
        assert!(p.start_drag(80., 50.));
        assert!(p.is_dragging());
        assert!(p.drag_to(5., 90.));
        assert_eq!(p.pan, [1., 0.]);
        assert!(p.end_drag());
        assert!(!p.is_dragging());
        for _ in 0..20 {
            assert!(p.key(13, true, false, false));
        }
        assert_eq!(p.zoom, 4.);
        assert!(!p.key(11, true, true, false));
        assert!(p.key(11, true, false, false));
        assert_eq!((p.zoom, p.pan), (1., [0., 0.]));
        assert!(!p.key(105, true, false, false));
        assert!(p.wheel(21., 50., -1, false));
        assert_eq!(p.page, 1);
    }

    #[test]
    fn paused_video_drops_in_flight_frames_and_cancels_on_leave() {
        let mut p = Preview {
            enabled: true,
            ..Preview::default()
        };
        let path = Some(Path::new("/video"));
        let serial = load(&mut p, "/video", 1);
        assert!(p.receive(Reply {
            serial,
            event: Event::Loaded(Ok(Content::Video(image())))
        }));
        assert!(p.key(62, false, false, false));
        assert_eq!(
            p.sync(path, false),
            Some(Request::Playback {
                serial,
                playing: true
            })
        );
        assert!(p.receive(Reply {
            serial,
            event: Event::Frame(image())
        }));
        p.apply(Action::TogglePlayback);
        assert!(!p.receive(Reply {
            serial,
            event: Event::Frame(image())
        }));
        assert_eq!(
            p.sync(path, false),
            Some(Request::Playback {
                serial,
                playing: false
            })
        );
        assert_eq!(p.sync(None, false), Some(Request::Cancel));
        assert!(!p.playing && p.content.is_none());
        assert!(!p.receive(Reply {
            serial,
            event: Event::PlaybackFailed
        }));
    }

    #[test]
    fn scroll_stays_in_preview_until_pointer_leaves_it() {
        let mut p = Preview {
            enabled: true,
            bounds: [20., 50., 200., 100.],
            visible: 6,
            max_scroll: 12,
            ..Preview::default()
        };
        assert!(p.wheel(20., 50., 1, false));
        assert_eq!(p.scroll, 3);
        assert!(p.key(109, false, false, false));
        assert_eq!(p.scroll, 8);
        assert!(!p.wheel(220., 50., 1, false));
        assert!(p.key(109, false, false, false));
        assert_eq!(p.scroll, 12);
        assert!(!p.key(108, false, false, false));
        assert!(p.key(104, false, false, false));
        assert_eq!(p.scroll, 7);
    }
}
