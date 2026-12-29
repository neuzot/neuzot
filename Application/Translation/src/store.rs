//! The service is the sole writer of the existing JSON tuple arrays.
use neuzot_config::paths::{data_path, write_json_under_lock};
use neuzot_translation::{
    library::{Edit, Glossary, History, Updated},
    store::{
        LIBRARY_LIMIT, TermError, parse_glossary, parse_translate_history, put_term, record, remove_term,
    },
};
use std::{
    fs::{self, File, TryLockError},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    time::{Duration, Instant},
};

const HISTORY: &str = "translate_history.json";
const GLOSSARY: &str = "glossary.json";

pub(super) fn history() -> io::Result<History> {
    read(&data_path(HISTORY), parse_translate_history)
}

// Normal saves replace the inode. Also notice restores and in-place edits
// without reopening and decoding a potentially large file on every poll.
#[derive(PartialEq, Eq)]
pub(super) struct HistoryStamp(u64, u64, i64, i64, u64);

pub(super) fn history_stamp() -> io::Result<Option<HistoryStamp>> {
    match fs::symlink_metadata(data_path(HISTORY)) {
        Ok(m) if m.is_file() => Ok(Some(HistoryStamp(
            m.dev(), m.ino(), m.ctime(), m.ctime_nsec(), m.len(),
        ))),
        Ok(_) => Err(io::ErrorKind::InvalidData.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub(crate) fn glossary() -> io::Result<Glossary> {
    read(&data_path(GLOSSARY), parse_glossary)
}

/// Recovery belongs to the service that owns the glossary file.
pub fn export_glossary(destination: &Path) -> io::Result<()> {
    neuzot_config::recovery::export(&data_path(GLOSSARY), destination)
}

pub fn restore_glossary(source: &Path) -> io::Result<()> {
    neuzot_config::recovery::restore_json(source, &data_path(GLOSSARY), |bytes| {
        if bytes.len() > LIBRARY_LIMIT {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        let raw = std::str::from_utf8(bytes).map_err(|_| io::ErrorKind::InvalidData)?;
        parse_glossary(raw)
            .map(|_| ())
            .map_err(|_| io::ErrorKind::InvalidData.into())
    })
}

pub(crate) fn handle(edit: Edit, before_write: impl FnOnce() -> io::Result<()>) -> io::Result<Updated> {
    match edit {
        Edit::History => history().map(Updated::History),
        Edit::Glossary => glossary().map(Updated::Glossary),
        Edit::Record { source, result, language } => {
            update(HISTORY, parse_translate_history, before_write, |items| {
                if !record(items, &source, &result, &language) {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                Ok(true)
            }).map(Updated::History)
        }
        Edit::Put { source, translation, expected } => {
            update(GLOSSARY, parse_glossary, before_write, |items| {
                put_term(items, &source, &translation, &expected).map_err(term_error)
            }).map(Updated::Glossary)
        }
        Edit::Remove { source, translation } => {
            update(GLOSSARY, parse_glossary, before_write, |items| {
                remove_term(items, &source, &translation).map_err(term_error)
            }).map(Updated::Glossary)
        }
    }
}

fn term_error(error: TermError) -> io::Error {
    match error {
        TermError::Empty => io::ErrorKind::InvalidInput.into(),
        TermError::Conflict => neuzot_config::SaveFailure::Stale.at("glossary", ""),
    }
}

type Parse<T> = fn(&str) -> Result<T, serde_json::Error>;

fn read<T: Default>(path: &Path, parse: Parse<T>) -> io::Result<T> {
    let file = match File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(T::default()),
        Err(e) => return Err(e),
    };
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut raw = String::new();
    file.take((LIBRARY_LIMIT + 1) as u64).read_to_string(&mut raw)?;
    if raw.len() > LIBRARY_LIMIT {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    // Empty or malformed files are never treated as fresh installations.
    parse(&raw).map_err(|_| io::ErrorKind::InvalidData.into())
}

// A stuck older host must not tie up every service session indefinitely.
pub(crate) fn write_lock(path: &Path) -> io::Result<File> {
    let lock = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !lock.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let start = Instant::now();
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(TryLockError::Error(error)) => return Err(error),
            Err(TryLockError::WouldBlock) if start.elapsed() >= Duration::from_secs(2) => {
                return Err(neuzot_config::SaveFailure::LockBusy.into());
            }
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

fn update<T: Default + serde::Serialize>(
    name: &str,
    parse: Parse<T>,
    before_write: impl FnOnce() -> io::Result<()>,
    change: impl FnOnce(&mut T) -> io::Result<bool>,
) -> io::Result<T> {
    let path = data_path(name);
    fs::create_dir_all(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    // Keep the same stable lock as older hosts across read, change and rename.
    let _lock = write_lock(&path.with_extension("json.lock"))?;
    let mut current = read(&path, parse)?;
    if change(&mut current)? {
        if serde_json::to_vec_pretty(&current)?.len() > LIBRARY_LIMIT {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        // Lock contention and parsing may have outlived the request's owner.
        before_write()?;
        write_json_under_lock(&path, &current)?;
    }
    Ok(current)
}
