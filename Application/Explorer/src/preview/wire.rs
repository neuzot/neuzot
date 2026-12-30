//! One bounded JSON header per request or reply. A raster header is
//! immediately followed by exactly width * height * 4 straight RGBA8 bytes.
#[cfg(any(feature = "service", feature = "host"))]
use super::{Content, Event, Reply};
#[cfg(feature = "host")]
use super::{FOLDER_ENTRIES, TEXT_BYTES};
#[cfg(any(feature = "service", feature = "host"))]
use crate::transport;
use serde::{Deserialize, Serialize};
#[cfg(any(feature = "service", feature = "host"))]
use std::{io, os::unix::net::UnixStream};

#[cfg(feature = "host")]
use std::io::Read;
#[cfg(feature = "service")]
use std::io::Write;
#[cfg(feature = "service")]
pub(super) const MAX_PATH: usize = 4096;
#[cfg(any(feature = "service", feature = "host"))]
pub(super) const MAX_COMMAND: usize = 24 * 1024;
// Folder snapshots can contain up to 128 full, non-UTF8 native paths.
#[cfg(any(feature = "service", feature = "host"))]
const MAX_HEADER: usize = 4 * 1024 * 1024;
const MAX_EDGE: u32 = 1600;

/// The wire header carries dimensions only. Pixels follow as straight RGBA,
/// with premultiplication deferred to the host after transfer.
#[derive(Debug, Serialize, Deserialize)]
pub struct Frame {
    width: u32,
    height: u32,
    #[serde(skip)]
    rgba: Vec<u8>,
}

impl Frame {
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Option<Self> {
        let frame = Self { width, height, rgba };
        (frame.bytes()? == frame.rgba.len()).then_some(frame)
    }

    pub fn width(&self) -> u32 { self.width }
    pub fn height(&self) -> u32 { self.height }

    fn bytes(&self) -> Option<usize> {
        if !(1..=MAX_EDGE).contains(&self.width) || !(1..=MAX_EDGE).contains(&self.height) {
            return None;
        }
        Some((self.width * self.height * 4) as usize)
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

#[cfg(feature = "host")]
pub(super) fn read<Image>(
    stream: &mut UnixStream,
    from_rgba: impl FnOnce(u32, u32, Vec<u8>) -> Option<Image>,
) -> io::Result<Reply<Image>> {
    let Reply { serial, event } = transport::recv::<Reply<Frame>>(stream, MAX_HEADER)?;
    let read_frame = |frame: Frame| -> io::Result<Image> {
        let mut rgba = vec![0; frame.bytes().ok_or(io::ErrorKind::InvalidData)?];
        stream.read_exact(&mut rgba)?;
        from_rgba(frame.width, frame.height, rgba).ok_or(io::ErrorKind::InvalidData.into())
    };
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
            Content::Image(frame) => Content::Image(read_frame(frame)?),
            Content::Pdf { image, pages } if pages > 0 =>
                Content::Pdf { image: read_frame(image)?, pages },
            Content::Video(frame) => Content::Video(read_frame(frame)?),
            _ => return Err(io::ErrorKind::InvalidData.into()),
        })),
        Event::Loaded(Err(error)) => Event::Loaded(Err(error)),
        Event::Frame(frame) => Event::Frame(read_frame(frame)?),
        Event::Ended => Event::Ended,
        Event::PlaybackFailed => Event::PlaybackFailed,
    };
    Ok(Reply { serial, event })
}
