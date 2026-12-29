//! One request per private socket. File changes never use the read retry path.
//! Draft/session identifiers are intentionally absent from the wire format.
use crate::pane::{controls::Controls, files::Action};
use super::{Directory, Entry, Error};
#[cfg(feature = "service")]
use crate::attachment;
use crate::{attachment::Attachment, transport::{self, Channel, recv, send}};
use serde::{Deserialize, Serialize};
#[cfg(feature = "service")]
use std::os::unix::net::UnixStream;
use std::{io, path::PathBuf, time::Duration};

const COMMAND_LIMIT: usize = 128 * 1024;
const REPLY_LIMIT: usize = 2 * 1024 * 1024;

/// The host submits a visible form. Only the service maps that input to
/// a concrete filesystem change, after checking the form and original row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Submission {
    pub action: Action,
    pub directory: Directory,
    pub target: Option<Entry>,
    pub name: String,
}

#[cfg(feature = "service")]
impl Submission {
    fn commit(self) -> Result<Option<PathBuf>, Error> {
        use super::Change;
        if Controls::explorer().form(self.action).is_none() { return Err(Error::InvalidName); }
        let change = match (self.action, self.target) {
            (Action::NewFile, None) => Change::NewFile(self.name),
            (Action::NewFolder, None) => Change::NewFolder(self.name),
            (Action::Rename, Some(entry)) => {
                if entry.name() == self.name { return Err(Error::InvalidName); }
                Change::Rename(entry, self.name)
            }
            (Action::Trash, Some(entry)) if self.name.is_empty() => Change::Trash(entry),
            _ => return Err(Error::InvalidName),
        };
        super::apply(&self.directory, &change)
    }
}

#[derive(Serialize, Deserialize)]
pub enum Command {
    Read(#[serde(with = "neuzot_file_system::native_path")] PathBuf),
    Submit(Submission),
    Open(Entry),
    Attach(Entry),
    Pick(#[serde(with = "neuzot_file_system::native_path")] PathBuf),
    Copy(Entry),
}

#[derive(Serialize, Deserialize)]
pub enum Output {
    Directory(Directory, Controls),
    Changed(Option<Destination>),
    Opened,
    Prepared(Attachment),
    Clipboard(String),
}

#[derive(Serialize, Deserialize)]
pub struct Destination(#[serde(with = "neuzot_file_system::native_path")] pub PathBuf);

#[cfg(feature = "service")]
fn execute(command: Command) -> Result<(Output, Vec<Entry>), Error> {
    let output = match command {
        Command::Read(path) => {
            let (dir, rows) = super::read(&path)?;
            return Ok((Output::Directory(dir, Controls::explorer()), rows));
        }
        Command::Submit(form) => {
            let result = form.commit()?;
            Output::Changed(result.map(Destination))
        }
        Command::Open(entry) => {
            super::open(&entry)?;
            Output::Opened
        }
        Command::Attach(entry) => Output::Prepared(attachment::prepare(&entry)?),
        Command::Pick(path) => Output::Prepared(attachment::prepare_file(&path)?),
        Command::Copy(entry) => {
            entry.check_current()?;
            Output::Clipboard(entry.path().to_str().ok_or(Error::InvalidName)?.to_owned())
        }
    };
    Ok((output, Vec::new()))
}

#[cfg(feature = "service")]
pub fn serve(mut stream: UnixStream, still_owner: impl FnOnce() -> bool) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let Ok(command) = recv(&mut stream, COMMAND_LIMIT) else { return };
    if !still_owner() { return; }
    let (output, rows) = match execute(command) {
        Ok((output, rows)) => (Ok(output), rows),
        Err(error) => (Err(error), Vec::new()),
    };
    if send(&mut stream, &output, REPLY_LIMIT).is_err() { return; }
    if matches!(output, Ok(Output::Directory(..))) {
        // The terminating empty block distinguishes a complete listing from EOF.
        for block in rows.chunks(64) {
            if send(&mut stream, &block, REPLY_LIMIT).is_err() { return; }
        }
        let _ = send(&mut stream, &Vec::<Entry>::new(), REPLY_LIMIT);
    }
}

pub enum Failure {
    Unavailable,
    Interrupted,
    Rejected(Error),
}

pub fn request(command: &Command) -> Result<(Output, Vec<Entry>), Failure> {
    let (mut stream, owner) = transport::connect(Channel::Files).map_err(|_| Failure::Unavailable)?;
    stream.set_read_timeout(Some(Duration::from_secs(30))).map_err(|_| Failure::Unavailable)?;
    owner.check().map_err(|_| Failure::Unavailable)?;
    send(&mut stream, command, COMMAND_LIMIT).map_err(|_| Failure::Interrupted)?;
    let output: Result<Output, Error> = recv(&mut stream, REPLY_LIMIT).map_err(|_| Failure::Interrupted)?;
    let output = output.map_err(Failure::Rejected)?;
    let mut rows = Vec::new();
    if let Output::Directory(dir, controls) = &output {
        if !controls.valid() { return Err(Failure::Interrupted); }
        if !matches!(command, Command::Read(path) if path == dir.path()) {
            return Err(Failure::Interrupted);
        }
        loop {
            let block: Vec<Entry> = recv(&mut stream, REPLY_LIMIT).map_err(|_| Failure::Interrupted)?;
            if block.is_empty() { break; }
            if block.len() > 64 || block.iter().any(|row| row.path().parent() != Some(dir.path())) {
                return Err(Failure::Rejected(Error::Io(io::ErrorKind::InvalidData)));
            }
            rows.extend(block);
        }
    }
    owner.check().map_err(|_| Failure::Interrupted)?;
    Ok((output, rows))
}
