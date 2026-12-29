//! Explorer owns the decoder, pinned files and playback session. A single
//! full-duplex connection carries control messages and bounded RGBA frames.
mod client;
mod wire;
pub use client::spawn;
pub use neuzot_ui::raster::RasterImage;
mod signature;
#[cfg(feature = "service")]
mod media;

pub fn image_format(bytes: &[u8]) -> Option<&'static str> {
    match signature::format(bytes)? {
        signature::Format::Image(format) => Some(format),
        _ => None,
    }
}

use neuzot_file_system::{Directory, Entry};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const TEXT_BYTES: usize = 16 * 1024;
#[cfg(feature = "service")]
const TEXT_LINES: usize = 400;
const FOLDER_ENTRIES: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Request {
    Image {
        serial: u64,
        #[serde(with = "neuzot_file_system::native_path")]
        path: PathBuf,
    },
    Load {
        serial: u64,
        #[serde(with = "neuzot_file_system::native_path")]
        path: PathBuf,
        page: u32,
        show_hidden: bool,
    },
    Folder {
        serial: u64,
        #[serde(with = "neuzot_file_system::native_path")]
        path: PathBuf,
        show_hidden: bool,
    },
    Playback {
        serial: u64,
        playing: bool,
    },
    Cancel,
}

#[derive(Serialize, Deserialize)]
pub struct Reply<Image = RasterImage> {
    pub serial: u64,
    pub event: Event<Image>,
}

#[derive(Serialize, Deserialize)]
pub enum Event<Image = RasterImage> {
    Folder {
        directory: Directory,
        entries: Vec<Entry>,
        truncated: bool,
    },
    Loaded(Result<Content<Image>, Error>),
    Frame(Image),
    Ended,
    PlaybackFailed,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Content<PixelData = RasterImage> {
    Text {
        text: String,
        kind: TextKind,
        truncated: bool,
    },
    Image(PixelData),
    Pdf {
        image: PixelData,
        pages: u32,
    },
    Video(PixelData),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextKind {
    Plain,
    Code,
    Markdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Error {
    Unavailable,
    Unsupported,
    TooLarge,
    Decoder,
    Failed,
}

#[cfg(feature = "service")]
mod service;
#[cfg(feature = "service")]
pub use service::serve;
