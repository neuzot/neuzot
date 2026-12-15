use std::{io::Read, sync::mpsc, thread};

use eframe::egui;
use wl_clipboard_rs::paste::{ClipboardType, Error as PasteError, MimeType, Seat, get_contents};
use zeroize::Zeroizing;

use super::protocol::{MAX_PASTE_BYTES, ValidationError};

pub enum PastePayload {
    Text(Zeroizing<String>),
    Error(ValidationError),
    Empty,
}

pub struct PasteResponse {
    pub target: egui::Id,
    pub epoch: u64,
    pub payload: PastePayload,
}

/// Reads plain text from the Wayland regular clipboard without ever writing to
/// any clipboard or selection. Truncation is forbidden; oversized blobs return
/// an explicit error.
pub fn spawn_read_only_paste(
    target: egui::Id,
    epoch: u64,
    tx: mpsc::Sender<PasteResponse>,
    ctx: egui::Context,
) {
    let _ = thread::Builder::new()
        .name("keyhub-prompt-paste".into())
        .spawn(move || {
            let payload = read_wayland_clipboard();
            let _ = tx.send(PasteResponse {
                target,
                epoch,
                payload,
            });
            ctx.request_repaint();
        });
}

fn read_wayland_clipboard() -> PastePayload {
    let (mut pipe, _mime) =
        match get_contents(ClipboardType::Regular, Seat::Unspecified, MimeType::Text) {
            Ok(result) => result,
            Err(
                PasteError::NoSeats
                | PasteError::ClipboardEmpty
                | PasteError::NoMimeType
                | PasteError::MissingProtocol { .. },
            ) => return PastePayload::Empty,
            Err(_) => return PastePayload::Empty,
        };

    let mut raw = Zeroizing::new(Vec::new());
    if (&mut pipe)
        .take((MAX_PASTE_BYTES + 1) as u64)
        .read_to_end(&mut raw)
        .is_err()
    {
        return PastePayload::Empty;
    }
    if raw.len() > MAX_PASTE_BYTES {
        return PastePayload::Error(ValidationError::PasteTooLarge);
    }
    if raw.is_empty() {
        return PastePayload::Empty;
    }
    let bytes = std::mem::take(&mut *raw);
    match String::from_utf8(bytes) {
        Ok(text) => PastePayload::Text(Zeroizing::new(text)),
        Err(err) => {
            let mut invalid = err.into_bytes();
            zeroize::Zeroize::zeroize(&mut invalid);
            PastePayload::Error(ValidationError::PasteInvalidUtf8)
        }
    }
}
