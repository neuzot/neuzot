//! One FD per operation or stream. Never reconnect to replay a command.
//! Only workers use these blocking calls. The UI thread only posts input.
use neuzot_proto::{explorer as wire, transport::CHANNEL_TIMEOUT};
pub use neuzot_proto::transport::{recv, send};
use serde::Serialize;
use std::{
    io,
    os::{fd::OwnedFd, unix::net::UnixStream},
    time::Duration,
};
use zbus::blocking::connection::Builder;

#[derive(Clone, Copy)]
pub enum Channel { Files, Preview }

pub fn connect(channel: Channel) -> io::Result<UnixStream> {
    let method = match channel {
        Channel::Files => wire::OPEN_FILES,
        Channel::Preview => wire::OPEN_PREVIEW,
    };
    let stream = UnixStream::from(request_fd(method, &(wire::FILES_VERSION,))?);
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    Ok(stream)
}

pub fn watch(path: Vec<u8>) -> io::Result<OwnedFd> {
    request_fd(wire::OPEN_WATCH, &(wire::FILES_VERSION, path))
}

fn request_fd<T: Serialize + zbus::zvariant::Type>(method: &str, args: &T) -> io::Result<OwnedFd> {
    let bus = Builder::session().map_err(io::Error::other)?
        .method_timeout(CHANNEL_TIMEOUT).build().map_err(io::Error::other)?;
    let reply = bus.call_method(Some(wire::BUS), wire::FILES_PATH, Some(wire::FILES_IFACE),
        method, args).map_err(io::Error::other)?;
    let socket: zbus::zvariant::OwnedFd = reply.body().deserialize().map_err(io::Error::other)?;
    Ok(socket.into())
}
