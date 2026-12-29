//! The service is the sole writer of the existing JSON tuple arrays.
use neuzot_config::paths::{data_path, write_json_under_lock};
use neuzot_translation::{
    ipc::MAX_FRAME,
    library::{Edit, Glossary, History, Updated, translations_for},
    store::{parse_glossary, parse_translate_history, record},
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
// A successful edit must leave a file we can read and return over IPC.
// Pretty JSON is at least as large as the compact data in the reply.
const LIBRARY_LIMIT: usize = MAX_FRAME - 256;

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
        serde_json::from_slice::<Glossary>(bytes)
            .map(|_| ())
            .map_err(|_| io::ErrorKind::InvalidData.into())
    })
}

pub(crate) fn handle(edit: Edit) -> io::Result<Updated> {
    match edit {
        Edit::History => history().map(Updated::History),
        Edit::Glossary => glossary().map(Updated::Glossary),
        Edit::Record { source, result, language } => {
            update(HISTORY, parse_translate_history, |items| {
                if !record(items, &source, &result, &language) {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                Ok(true)
            }).map(Updated::History)
        }
        Edit::Put { source, translation, expected } => {
            let (source, translation) = term(&source, &translation)?;
            update(GLOSSARY, parse_glossary, |items| {
                let current = translations_for(items, source);
                // A legacy insert without a snapshot can add a new term,
                // but cannot replace a newer definition it never observed.
                if expected.as_ref().map_or(!current.is_empty(), |seen| *seen != current) {
                    if current.len() == 1 && current[0].trim() == translation { return Ok(false); }
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                items.retain(|(from, _)| from.trim() != source);
                items.insert(0, (source.to_owned(), translation.to_owned()));
                Ok(true)
            }).map(Updated::Glossary)
        }
        Edit::Remove { source, translation } => {
            let (source, translation) = term(&source, &translation)?;
            update(GLOSSARY, parse_glossary, |items| {
                // A stale delete must not remove someone else's replacement.
                let count = items.len();
                items.retain(|(from, to)| from.trim() != source || to.trim() != translation);
                if items.len() == count && items.iter().any(|(from, _)| from.trim() == source) {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                Ok(items.len() != count)
            }).map(Updated::Glossary)
        }
    }
}

fn term<'a>(source: &'a str, translation: &'a str) -> io::Result<(&'a str, &'a str)> {
    let pair = (source.trim(), translation.trim());
    if pair.0.is_empty() || pair.1.is_empty() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(pair)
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
                return Err(io::ErrorKind::TimedOut.into());
            }
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

fn update<T: Default + serde::Serialize>(
    name: &str,
    parse: Parse<T>,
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
        write_json_under_lock(&path, &current)?;
    }
    Ok(current)
}
