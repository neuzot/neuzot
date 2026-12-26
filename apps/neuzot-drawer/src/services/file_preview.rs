//! One cancellable worker for the selected row. Slow decoders never queue
//! behind directory navigation or confirmed file operations.
mod media;

pub(crate) fn image_format(bytes: &[u8]) -> Option<&'static str> {
    match media::format(bytes)? {
        media::Format::Image(format) => Some(format),
        _ => None,
    }
}
#[cfg(test)]
mod tests;

use crate::renderer::RasterImage;
use neuzot_file_system::{Directory, Entry};
use smithay_client_toolkit::reexports::calloop::channel;
use std::fs::{self, File};
use std::io::Read;
use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

const TEXT_BYTES: usize = 16 * 1024;
const TEXT_LINES: usize = 400;
const FOLDER_ENTRIES: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Image {
        serial: u64,
        path: PathBuf,
    },
    Load {
        serial: u64,
        path: PathBuf,
        page: u32,
        show_hidden: bool,
    },
    Folder {
        serial: u64,
        path: PathBuf,
        show_hidden: bool,
    },
    Playback {
        serial: u64,
        playing: bool,
    },
    Cancel,
}

pub struct Reply {
    pub serial: u64,
    pub event: Event,
}

pub enum Event {
    Folder {
        directory: Directory,
        entries: Vec<Entry>,
        truncated: bool,
    },
    Loaded(Result<Content, Error>),
    Frame(RasterImage),
    Ended,
    PlaybackFailed,
}

#[derive(Debug)]
pub enum Content {
    Text {
        text: String,
        kind: TextKind,
        truncated: bool,
    },
    Image(RasterImage),
    Pdf {
        image: RasterImage,
        pages: u32,
    },
    Video(RasterImage),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKind {
    Plain,
    Code,
    Markdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Unavailable,
    Unsupported,
    TooLarge,
    Decoder,
    Failed,
}

pub fn spawn(tx: channel::SyncSender<Reply>) -> mpsc::Sender<Request> {
    let (sender, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("drawer-preview".into())
        .spawn(move || {
            let mut next = None;
            while let Some(request) = next.take().or_else(|| rx.recv().ok()) {
                let images_only = matches!(request, Request::Image { .. });
                let (serial, path, page, show_hidden) = match request {
                    Request::Image { serial, path } => (serial, path, Some(1), false),
                    Request::Load {
                        serial,
                        path,
                        page,
                        show_hidden,
                    } => (serial, path, Some(page), show_hidden),
                    Request::Folder {
                        serial,
                        path,
                        show_hidden,
                    } => (serial, path, None, show_hidden),
                    _ => continue,
                };
                let mut job = Job {
                    serial,
                    rx: &rx,
                    tx: &tx,
                    next: None,
                    playing: false,
                };
                if let Err(error) = job.preview(&path, page, show_hidden, images_only)
                    && job.next.is_none()
                {
                    let _ = job.send(Event::Loaded(Err(error)));
                }
                next = job.next;
            }
        })
        .expect("start preview worker");
    sender
}

struct Job<'a> {
    serial: u64,
    rx: &'a mpsc::Receiver<Request>,
    tx: &'a channel::SyncSender<Reply>,
    next: Option<Request>,
    playing: bool,
}

impl Job<'_> {
    // A new load interrupts any decoder. Keep the request for the outer loop
    // and discard stale playback controls from a previous selection.
    fn check(&mut self, delay: Duration) -> Result<(), Error> {
        if self.next.is_some() {
            return Err(Error::Unavailable);
        }
        let mut wait = delay;
        loop {
            match self.rx.recv_timeout(wait) {
                Ok(Request::Playback { serial, playing }) => {
                    if serial == self.serial {
                        self.playing = playing;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => return Ok(()),
                request => {
                    self.next = Some(request.unwrap_or(Request::Cancel));
                    return Err(Error::Unavailable);
                }
            }
            wait = Duration::ZERO;
        }
    }

    fn send(&mut self, event: Event) -> Result<(), Error> {
        self.check(Duration::ZERO)?;
        if !self.playing && matches!(event, Event::Frame(_)) {
            return Ok(());
        }
        let mut reply = Reply {
            serial: self.serial,
            event,
        };
        loop {
            match self.tx.try_send(reply) {
                Ok(()) => return Ok(()),
                Err(mpsc::TrySendError::Disconnected(_)) => return Err(Error::Unavailable),
                Err(mpsc::TrySendError::Full(r)) => {
                    // Never accumulate video latency on a slow renderer.
                    if matches!(r.event, Event::Frame(_)) {
                        return Ok(());
                    }
                    reply = r;
                    self.check(Duration::from_millis(10))?;
                }
            }
        }
    }

    fn wait_for_play(&mut self) -> Result<(), Error> {
        self.check(Duration::ZERO)?;
        while !self.playing {
            self.check(Duration::from_secs(60))?;
        }
        Ok(())
    }

    fn preview(
        &mut self,
        path: &Path,
        page: Option<u32>,
        show_hidden: bool,
        images_only: bool,
    ) -> Result<(), Error> {
        self.check(Duration::ZERO)?;
        // Pin the target before opening it for input. O_PATH doesn't activate
        // a device or block on a FIFO, even if the row was replaced.
        let target = File::options()
            .read(true)
            .custom_flags(libc::O_PATH)
            .open(path)
            .map_err(|_| Error::Unavailable)?;
        let meta = target.metadata().map_err(|_| Error::Unavailable)?;
        let pinned = format!("/proc/self/fd/{}", target.as_raw_fd());
        if images_only && !meta.is_file() {
            return Err(Error::Unsupported);
        }
        if meta.is_dir() {
            let directory = Directory::from_open(path, &target).map_err(|_| Error::Unavailable)?;
            return self.folder(&pinned, directory, show_hidden);
        }
        let page = page.ok_or(Error::Unavailable)?;
        if !meta.is_file() {
            return Err(Error::Unsupported);
        }
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(pinned)
            .map_err(|_| Error::Unavailable)?;
        let mut bytes = Vec::with_capacity(TEXT_BYTES + 1);
        (&file)
            .take((TEXT_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| Error::Unavailable)?;
        if images_only && image_format(&bytes).is_none() {
            return Err(Error::Unsupported);
        }
        let content = match media::format(&bytes) {
            Some(format) => media::load(self, &file, format, meta.len(), page)?,
            None => text(path, &bytes)?,
        };
        let Content::Video(ref image) = content else {
            return self.send(Event::Loaded(Ok(content)));
        };
        let size = (image.width(), image.height());
        self.send(Event::Loaded(Ok(content)))?;
        loop {
            self.wait_for_play()?;
            let result = media::play(self, &file, size);
            self.playing = false;
            self.send(if result.is_ok() {
                Event::Ended
            } else {
                Event::PlaybackFailed
            })?;
        }
    }

    fn folder(&mut self, dir: &str, directory: Directory, show_hidden: bool) -> Result<(), Error> {
        let mut entries = Vec::new();
        let mut truncated = false;
        for (index, entry) in fs::read_dir(dir)
            .map_err(|_| Error::Unavailable)?
            .enumerate()
        {
            // Also bound scans of directories containing only hidden files.
            if index == 4096 {
                truncated = true;
                break;
            }
            if index.is_multiple_of(32) {
                self.check(Duration::ZERO)?;
            }
            let entry = entry.map_err(|_| Error::Unavailable)?;
            let name = entry.file_name();
            if !show_hidden && name.as_encoded_bytes().starts_with(b".") {
                continue;
            }
            if entries.len() == FOLDER_ENTRIES {
                truncated = true;
                break;
            }
            if let Some(item) = directory.entry(&entry).map_err(|_| Error::Unavailable)? {
                entries.push(item);
            }
        }
        Directory::sort_entries(&mut entries);
        self.send(Event::Folder {
            directory,
            entries,
            truncated,
        })
    }
}

fn text(path: &Path, bytes: &[u8]) -> Result<Content, Error> {
    let mut truncated = bytes.len() > TEXT_BYTES;
    let mut prefix = &bytes[..bytes.len().min(TEXT_BYTES)];
    if let Some((end, _)) = prefix
        .iter()
        .enumerate()
        .filter(|(_, ch)| **ch == b'\n')
        .nth(TEXT_LINES - 1)
        && end + 1 < prefix.len()
    {
        truncated = true;
        prefix = &prefix[..=end];
    }
    if prefix
        .iter()
        .any(|&b| b.is_ascii_control() && !matches!(b, b'\n' | b'\r' | b'\t'))
    {
        return Err(Error::Unsupported);
    }
    let s = match std::str::from_utf8(prefix) {
        Ok(s) => s,
        Err(e) if truncated && e.error_len().is_none() => {
            std::str::from_utf8(&prefix[..e.valid_up_to()]).map_err(|_| Error::Unsupported)?
        }
        Err(_) => return Err(Error::Unsupported),
    };
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let kind = match ext.as_str() {
        "md" | "markdown" | "mdown" | "mkd" => TextKind::Markdown,
        "c" | "h" | "cc" | "hpp" | "cpp" | "cs" | "go" | "java" | "kt" | "rs" | "swift" | "py"
        | "rb" | "lua" | "scala" | "php" | "sh" | "bash" | "zsh" | "fish" | "ps1" | "tsx"
        | "ts" | "js" | "jsx" | "mjs" | "cjs" | "vue" | "svelte" | "css" | "scss" | "html"
        | "htm" | "xml" | "svg" | "json" | "jsonc" | "toml" | "yaml" | "yml" | "ini" | "conf"
        | "sql" | "zig" | "dart" | "nix" | "wgsl" | "glsl" => TextKind::Code,
        _ if neuzot_formats::Format::from_path(path).is_some_and(|f| f.is_code())
            || s.starts_with("#!") =>
        {
            TextKind::Code
        }
        _ => TextKind::Plain,
    };
    Ok(Content::Text {
        text: s.trim_start_matches('\u{feff}').replace("\r\n", "\n"),
        kind,
        truncated,
    })
}
