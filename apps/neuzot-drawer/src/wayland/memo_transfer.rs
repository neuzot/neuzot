//! The compositor supplies clipboard bytes and URI list drops as Wayland pipes.
//! Never block event dispatch waiting for a source to write or close one.
use crate::AppState;
use crate::app::clipboard::Destination;
use crate::state::drawer::SurfaceMode;
use crate::state::memo::assets;
use smithay_client_toolkit::{
    data_device_manager::{
        ReadPipe,
        data_device::{DataDeviceData, DataDeviceHandler},
        data_offer::{DataOfferHandler, DragOffer},
    },
    shell::WaylandSurface,
};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    protocol::{
        wl_data_device::WlDataDevice, wl_data_device_manager::DndAction, wl_seat::WlSeat,
        wl_surface::WlSurface,
    },
};

const URIS: &str = "text/uri-list";

pub(crate) struct Import {
    target: Destination,
    at: Option<usize>,
    result: io::Result<String>,
    offer: Option<DragOffer>,
}

fn image_type(types: &[String]) -> Option<String> {
    [
        "image/png",
        "image/jpeg",
        "image/webp",
        "image/gif",
        "image/bmp",
        "image/tiff",
        "image/heic",
        "image/avif",
    ]
    .into_iter()
    .find(|mime| types.iter().any(|s| s == mime))
    .map(str::to_owned)
}

fn read(mut pipe: ReadPipe) -> io::Result<Vec<u8>> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut data = Vec::new();
    let mut buf = [0; 16384];
    loop {
        let mut fd = libc::pollfd {
            fd: pipe.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = deadline
            .saturating_duration_since(Instant::now())
            .as_millis() as i32;
        // SAFETY: fd points to one initialized pollfd for the live read pipe.
        let ready = unsafe { libc::poll(&mut fd, 1, ms) };
        if ready == 0 || ms == 0 {
            return Err(io::ErrorKind::TimedOut.into());
        }
        if ready < 0 {
            return Err(io::Error::last_os_error());
        }
        let n = pipe.read(&mut buf)?;
        if n == 0 {
            return Ok(data);
        }
        if data.len() + n > assets::MAX_BYTES {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        data.extend_from_slice(&buf[..n]);
    }
}

impl AppState {
    pub(super) fn bind_memo_data(&mut self, qh: &QueueHandle<Self>, seat: &WlSeat) {
        let wl = &mut self.runtime.wl;
        if wl.data_device.is_none()
            && let Some(manager) = &wl.data_manager
        {
            wl.data_device = Some(manager.get_data_device(qh, seat));
        }
    }

    fn memo_target(&self) -> Option<Destination> {
        let drawer = &self.domain.drawer;
        if !self.domain.editing_memo() || !self.domain.memo.is_markdown()
            || drawer.surface_mode != SurfaceMode::Drawer
            || drawer.compact
            || drawer.menu_open
            || drawer.info_modal_open
            || !self.runtime.wl.ime_preedit.is_empty()
        {
            return None;
        }
        Destination::memo(&self.domain)
    }

    pub(super) fn paste_memo_image(&mut self) -> bool {
        if !self.domain.editing_memo() || !self.domain.drawer.drawer_focused {
            return false;
        }
        let Some(offer) = self
            .runtime
            .wl
            .data_device
            .as_ref()
            .and_then(|d| d.data().selection_offer())
        else {
            return false;
        };
        let Some(mime) = offer.with_mime_types(image_type) else {
            // The general text fallback uses wl-paste without a MIME hint.
            // Do not let it interpret an unsupported bitmap as lossy UTF-8.
            let image_only = offer.with_mime_types(|types| {
                types.iter().any(|s| s.starts_with("image/"))
                    && !types
                        .iter()
                        .any(|s| s.starts_with("text/plain") || s == "UTF8_STRING")
            });
            if image_only {
                self.import_error();
            }
            return image_only;
        };
        if !self.domain.memo.is_markdown() {
            if offer.with_mime_types(|types| types.iter().any(|s| s.starts_with("text/plain") || s == "UTF8_STRING")) { return false; }
            self.import_error();
            return true;
        }
        if let Some(target) = self.memo_target() {
            match offer.receive(mime) {
                Ok(pipe) => self.start_memo_import(pipe, target, None, None, false),
                Err(_) => self.import_error(),
            }
        }
        true
    }

    fn start_memo_import(
        &self,
        pipe: ReadPipe,
        target: Destination,
        at: Option<usize>,
        offer: Option<DragOffer>,
        uris: bool,
    ) {
        let tx = self.runtime.memo_import_tx.clone();
        let root = self.domain.memo.directory().to_owned();
        std::thread::spawn(move || {
            let result = read(pipe).and_then(|bytes| {
                if uris {
                    assets::import_uris(&root, &bytes)
                } else {
                    assets::import_bytes(&root, &bytes)
                }
            });
            let _ = tx.send(Import {
                target,
                at,
                result,
                offer,
            });
        });
    }

    fn import_error(&mut self) {
        self.show_toast(
            self.domain
                .theme
                .ui_config
                .language
                .pick("이미지를 첨부할 수 없습니다", "Could not attach image"),
        );
    }

    pub(crate) fn finish_memo_import(&mut self, import: Import) {
        let current = (import.at.is_some() || self.domain.drawer.drawer_focused)
            && self.memo_target() == Some(import.target);
        if let Some(offer) = import.offer {
            if current && import.result.is_ok() && offer.selected_action == DndAction::Copy {
                offer.finish();
            }
            offer.destroy();
        }
        if !current {
            return;
        }
        let Ok(markdown) = import.result else {
            self.import_error();
            return;
        };
        if let Some(at) = import.at {
            let buffer = &mut self.domain.memo.editor;
            buffer.cursor = at;
            buffer.sel_anchor = None;
        }
        self.insert_at_cursor(&markdown);
        self.domain.drawer.dirty = true;
    }

    fn drop_target(&self, offer: &DragOffer) -> Option<(String, f32, f32)> {
        let drawer = &self.domain.drawer;
        if !self.domain.editing_memo() || !self.domain.memo.is_markdown()
            || drawer.compact
            || drawer.menu_open
            || drawer.info_modal_open
            || self.runtime.wl.layer_surface.as_ref()?.wl_surface() != &offer.surface
        {
            return None;
        }
        let (left, top, w, h, _) = drawer.active_input_box?;
        let scale = drawer.scale.max(1) as f32;
        let x = offer.x as f32 * scale - left;
        let y = offer.y as f32 * scale - top;
        if !(0.0..w).contains(&x) || !(0.0..h).contains(&y) {
            return None;
        }
        let mime = offer.with_mime_types(|types| {
            if types.iter().any(|s| s == URIS) {
                Some(URIS.to_owned())
            } else {
                image_type(types)
            }
        })?;
        Some((mime, x, y + self.domain.memo.input_scroll))
    }

    fn accept_drop(&self, device: &WlDataDevice) {
        if let Some(offer) = device.data::<DataDeviceData>().and_then(|d| d.drag_offer()) {
            let mime = self.drop_target(&offer).map(|(mime, _, _)| mime);
            let action = if mime.is_some() {
                DndAction::Copy
            } else {
                DndAction::empty()
            };
            offer.set_actions(action, action);
            offer.accept_mime_type(offer.serial, mime);
        }
    }
}

impl DataDeviceHandler for AppState {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &WlDataDevice,
        _: f64,
        _: f64,
        _: &WlSurface,
    ) {
        self.accept_drop(device);
    }
    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &WlDataDevice,
        _: f64,
        _: f64,
    ) {
        self.accept_drop(device);
    }
    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice) {
        let Some(offer) = device.data::<DataDeviceData>().and_then(|d| d.drag_offer()) else {
            return;
        };
        if let Some((mime, x, y)) = self.drop_target(&offer)
            && let Some(target) = self.memo_target()
            && self
                .domain
                .memo
                .layout
                .current(&self.domain.memo.editor.text)
            && let Ok(pipe) = offer.receive(mime.clone())
        {
            let at = self.domain.memo.layout.hit(x, y);
            self.start_memo_import(pipe, target, Some(at), Some(offer), mime == URIS);
        } else {
            offer.destroy();
        }
    }
}

impl DataOfferHandler for AppState {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}
