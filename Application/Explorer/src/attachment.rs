//! Prepare only the selected item. Conversation identity, draft limits and
//! accepting or discarding a late result belong to the receiving AI client.
#[cfg(feature = "service")]
use neuzot_file_system::{Entry, Error, Kind as FileKind};
use serde::{Deserialize, Serialize};
#[cfg(feature = "service")]
use std::{
    fs::{self, File, Metadata},
    io::Read,
    os::{fd::AsRawFd, unix::fs::{MetadataExt, OpenOptionsExt}},
    path::Path,
};

#[cfg(feature = "service")]
const MAX_TEXT_ATTACHMENT_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    FullText,
    Excerpt,
    PathOnly,
    FolderPath,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub kind: Kind,
    pub label: String,
    pub content: String,
}

#[cfg(feature = "service")]
pub fn prepare(entry: &Entry) -> Result<Attachment, Error> {
    entry.check_current()?;
    let attachment = match entry.kind() {
        FileKind::File => prepare_file(entry.path())?,
        FileKind::Folder => {
            let path = entry.path();
            if !path.is_absolute() || !path.is_dir() {
                return Err(Error::Changed);
            }
            let full = path.to_str().ok_or(Error::InvalidName)?;
            let name = path.file_name().and_then(|s| s.to_str()).ok_or(Error::InvalidName)?;
            Attachment {
                kind: Kind::FolderPath,
                label: name.to_owned(),
                content: format!("[Attached folder path: {full}]"),
            }
        }
        FileKind::Other => return Err(Error::InvalidName),
    };
    entry.check_current()?;
    Ok(attachment)
}

#[cfg(feature = "service")]
fn identity(meta: &Metadata) -> (u64, u64, i64, i64) {
    (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
}

/// The system file picker supplies a native path instead of a listing row.
/// Pin its target without opening a FIFO or device, then read that exact file.
#[cfg(feature = "service")]
pub fn prepare_file(path: &Path) -> Result<Attachment, Error> {
    if !path.is_absolute() {
        return Err(Error::InvalidName);
    }
    let target = File::options().read(true).custom_flags(libc::O_PATH).open(path)?;
    let meta = target.metadata()?;
    if !meta.is_file() {
        return Err(Error::Changed);
    }
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(format!("/proc/self/fd/{}", target.as_raw_fd()))?;
    let mut buf = Vec::new();
    file.take((MAX_TEXT_ATTACHMENT_BYTES + 1) as u64).read_to_end(&mut buf)?;
    if identity(&meta) != identity(&fs::metadata(path)?) {
        return Err(Error::Changed);
    }

    let label = path.file_name().and_then(|s| s.to_str()).unwrap_or("file").to_owned();
    let truncated = buf.len() > MAX_TEXT_ATTACHMENT_BYTES;
    buf.truncate(MAX_TEXT_ATTACHMENT_BYTES);
    let text_image = path.extension().is_some_and(|ext| {
        ["svg", "svgz", "pbm", "pgm", "ppm", "pnm", "pam", "xbm", "xpm"]
            .iter()
            .any(|kind| ext.eq_ignore_ascii_case(kind))
    });
    let text = if buf.contains(&0) || text_image || crate::preview::image_format(&buf).is_some() {
        None
    } else {
        match std::str::from_utf8(&buf) {
            Ok(text) => Some(text),
            Err(e) if truncated && e.error_len().is_none() => {
                std::str::from_utf8(&buf[..e.valid_up_to()]).ok()
            }
            Err(_) => None,
        }
    };

    // Never turn a lossy display name into a reference to a different path.
    let full_path = || path.to_str().ok_or(Error::InvalidName);
    let (kind, content) = match text {
        Some(text) if !truncated => (Kind::FullText, text.to_owned()),
        Some(excerpt) => (
            Kind::Excerpt,
            format!("{excerpt}\n\n... [Truncated at 64KB — full file path: {}]", full_path()?),
        ),
        None => (Kind::PathOnly, format!("[Attached file path: {}]", full_path()?)),
    };
    Ok(Attachment { kind, label, content })
}
