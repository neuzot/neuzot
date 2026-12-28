//! One bounded JSON header per request or reply. A raster header is
//! immediately followed by exactly width * height * 4 straight RGBA8 bytes.
use super::{Content, Event, RasterImage, Reply, FOLDER_ENTRIES, TEXT_BYTES};
use crate::transport;
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read},
    os::unix::net::UnixStream,
};

#[cfg(feature = "service")]
use std::io::Write;
#[cfg(feature = "service")]
pub(super) const MAX_PATH: usize = 4096;
pub(super) const MAX_COMMAND: usize = 24 * 1024;
// Folder snapshots can contain up to 128 full, non-UTF8 native paths.
const MAX_HEADER: usize = 4 * 1024 * 1024;
const MAX_EDGE: u32 = 1600;

// The decoder produces straight RGBA. Premultiplication belongs to the
// renderer and must happen exactly once, after the interprocess transfer.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Frame {
    width: u32,
    height: u32,
    #[serde(skip)]
    rgba: Vec<u8>,
}

impl Frame {
    #[cfg(feature = "service")]
    pub(super) fn new(width: u32, height: u32, rgba: Vec<u8>) -> Option<Self> {
        let frame = Self { width, height, rgba };
        (frame.bytes()? == frame.rgba.len()).then_some(frame)
    }

    #[cfg(feature = "service")]
    pub(super) fn width(&self) -> u32 { self.width }
    #[cfg(feature = "service")]
    pub(super) fn height(&self) -> u32 { self.height }

    fn bytes(&self) -> Option<usize> {
        if !(1..=MAX_EDGE).contains(&self.width) || !(1..=MAX_EDGE).contains(&self.height) {
            return None;
        }
        Some((self.width * self.height * 4) as usize)
    }

    fn read(self, stream: &mut UnixStream) -> io::Result<RasterImage> {
        let mut rgba = vec![0; self.bytes().ok_or(io::ErrorKind::InvalidData)?];
        stream.read_exact(&mut rgba)?;
        RasterImage::new(self.width, self.height, rgba).ok_or(io::ErrorKind::InvalidData.into())
    }
}

#[cfg(feature = "service")]
pub(super) fn write(stream: &mut UnixStream, reply: Reply<Frame>) -> io::Result<()> {
    transport::send(stream, &reply, MAX_HEADER)?;
    match reply.event {
        Event::Frame(frame)
        | Event::Loaded(Ok(Content::Image(frame) | Content::Video(frame)
            | Content::Pdf { image: frame, .. })) => stream.write_all(&frame.rgba),
        _ => Ok(()),
    }
}

pub(super) fn read(stream: &mut UnixStream) -> io::Result<Reply> {
    let Reply { serial, event } = transport::recv::<Reply<Frame>>(stream, MAX_HEADER)?;
    let event = match event {
        Event::Folder { directory, entries, truncated } => {
            if entries.len() > FOLDER_ENTRIES || !directory.path().is_absolute()
                || entries.iter().any(|entry| entry.path().parent() != Some(directory.path()))
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
            Event::Folder { directory, entries, truncated }
        }
        Event::Loaded(Ok(content)) => Event::Loaded(Ok(match content {
            Content::Text { text, kind, truncated } if text.len() <= TEXT_BYTES =>
                Content::Text { text, kind, truncated },
            Content::Image(frame) => Content::Image(frame.read(stream)?),
            Content::Pdf { image, pages } if pages > 0 =>
                Content::Pdf { image: image.read(stream)?, pages },
            Content::Video(frame) => Content::Video(frame.read(stream)?),
            _ => return Err(io::ErrorKind::InvalidData.into()),
        })),
        Event::Loaded(Err(error)) => Event::Loaded(Err(error)),
        Event::Frame(frame) => Event::Frame(frame.read(stream)?),
        Event::Ended => Event::Ended,
        Event::PlaybackFailed => Event::PlaybackFailed,
    };
    Ok(Reply { serial, event })
}
