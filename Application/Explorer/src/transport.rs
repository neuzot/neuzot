//! One FD per operation or stream. Never reconnect to replay a command.
//! Only workers use these blocking calls. The UI thread only posts input.
use neuzot_proto::explorer as wire;
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io::{self, Read, Write},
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
        .method_timeout(Duration::from_secs(4)).build().map_err(io::Error::other)?;
    let reply = bus.call_method(Some(wire::BUS), wire::FILES_PATH, Some(wire::FILES_IFACE),
        method, args).map_err(io::Error::other)?;
    let socket: zbus::zvariant::OwnedFd = reply.body().deserialize().map_err(io::Error::other)?;
    Ok(socket.into())
}

pub fn send<T: Serialize>(stream: &mut UnixStream, value: &T, limit: usize) -> io::Result<()> {
    let data = serde_json::to_vec(value).map_err(io::Error::other)?;
    if data.len() > limit || data.len() > u32::MAX as usize {
        return Err(io::ErrorKind::InvalidData.into());
    }
    stream.write_all(&(data.len() as u32).to_be_bytes())?;
    stream.write_all(&data)
}

pub fn recv<T: DeserializeOwned>(stream: &mut UnixStream, limit: usize) -> io::Result<T> {
    let mut header = [0; 4];
    stream.read_exact(&mut header)?;
    let size = u32::from_be_bytes(header) as usize;
    if size == 0 || size > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; size];
    stream.read_exact(&mut bytes)?;
    serde_json::from_slice(&bytes).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}
