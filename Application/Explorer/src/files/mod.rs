//! Native identities survive navigation, filtering and file operations. A
//! display label may be lossy and must never be interpreted as a filename.
#[cfg(feature = "service")]
use std::path::{Path, PathBuf};
#[cfg(feature = "service")]
use std::process::Command;
pub use neuzot_file_system::{Change, Directory, DirectoryWatch, Entry, Error, Kind};

pub mod controls;
pub mod operations;
pub mod watch;

#[cfg(feature = "service")]
pub fn read(path: &Path) -> Result<(Directory, Vec<Entry>), Error> {
    Directory::read(path)
}

pub fn matching<'a>(
    rows: &'a [Entry], folded_filter: &'a str, show_hidden: bool,
) -> impl Iterator<Item = usize> + 'a {
    rows.iter().enumerate().filter_map(move |(i, row)| {
        row.matches(folded_filter, show_hidden).then_some(i)
    })
}

#[cfg(feature = "service")]
pub fn apply(directory: &Directory, change: &Change) -> Result<Option<PathBuf>, Error> {
    directory.apply(change)
}

#[cfg(feature = "service")]
pub fn open_command(entry: &Entry) -> Result<Command, Error> {
    entry.check_current()?;
    if entry.kind() != Kind::File || !entry.path().is_file() {
        return Err(Error::Changed);
    }
    let mut command = Command::new("xdg-open");
    command.arg(entry.path());
    Ok(command)
}

#[cfg(feature = "service")]
pub fn open(entry: &Entry) -> Result<(), Error> {
    crate::start(open_command(entry)?).map_err(Error::from)
}
