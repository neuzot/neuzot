//! Translation1 opens a private stream per operation. The bus carries no
//! source text, documents or provider credentials. A closed stream cancels
//! that request alone. Never replay a write or a provider call on reconnect.
mod client;
mod framed_stream;
pub mod preferences;
pub mod stream;
mod wire;

pub use client::{Event, Failure, Job, call, catalog, dictionary, save_popup, save_translation};
use neuzot_translation::{library, mydic};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    io,
    os::unix::net::UnixStream,
    time::Duration,
};

pub const NAME: &str = "org.neuzot.Translation";
pub const PATH: &str = "/org/neuzot/Translation";
pub const INTERFACE: &str = "org.neuzot.Translation1";
pub const MAX_FRAME: usize = 16 * 1024 * 1024;
pub const MAX_PREFERENCE: usize = 64 * 1024;
pub const CONTROL_TIMEOUT: Duration = Duration::from_secs(10);
pub const PREPARE_TIMEOUT: Duration = Duration::from_secs(35);
pub const REVIEW_TIMEOUT: Duration = Duration::from_secs(300);
pub const RUN_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Request {
    Translate,
    Catalog(String),
    Library(#[serde(with = "wire::Edit")] library::Edit),
    MyDic(#[serde(with = "wire::NoteRequest")] mydic::Request),
    /// Exactly one bounded, typed change follows on this stream. No
    /// document, destination path, approval or new credentials are accepted.
    Preference(Preference),
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum Preference {
    Translation,
    Popup,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    Library(#[serde(with = "wire::Updated")] library::Updated),
    MyDic(#[serde(with = "wire::NoteReply")] mydic::Reply),
    Saved,
    Busy,
    Conflict,
    Failed,
}

pub fn send(stream: &mut UnixStream, value: &impl Serialize) -> io::Result<()> {
    framed_stream::send(stream, value, CONTROL_TIMEOUT, MAX_FRAME)
}

pub fn receive<T: DeserializeOwned>(stream: &mut UnixStream) -> io::Result<T> {
    receive_for(stream, CONTROL_TIMEOUT, MAX_FRAME)
}

pub fn receive_for<T: DeserializeOwned>(
    stream: &mut UnixStream, timeout: Duration, limit: usize,
) -> io::Result<T> {
    framed_stream::receive(stream, timeout, limit.min(MAX_FRAME))
}
