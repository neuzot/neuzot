//! Async Unix channels using the same bounded wire format as the sync clients.
//! Only ready() is cancellation safe. Discard the channel after any I/O error.
use neuzot_proto::framing;
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
    time::timeout,
};

pub use framing::CHANNEL_TIMEOUT;

pub struct Channel {
    stream: BufReader<UnixStream>,
    limit: usize,
}

impl AsFd for Channel {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.stream.get_ref().as_fd()
    }
}

impl Channel {
    pub fn new(fd: OwnedFd, limit: usize) -> io::Result<Self> {
        let stream = std::os::unix::net::UnixStream::from(fd);
        stream.set_nonblocking(true)?;
        Ok(Self {
            stream: BufReader::new(UnixStream::from_std(stream)?),
            limit,
        })
    }

    /// Leave the first byte buffered while waiting for other notifications.
    pub async fn ready(&mut self) -> io::Result<()> {
        if self.stream.fill_buf().await?.is_empty() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(())
    }

    pub async fn receive<T: DeserializeOwned>(&mut self) -> io::Result<T> {
        timeout(CHANNEL_TIMEOUT, async {
            let size = self.stream.read_u32().await?;
            if size == 0 || size as usize > self.limit {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut bytes = vec![0; 4 + size as usize];
            bytes[..4].copy_from_slice(&size.to_be_bytes());
            self.stream.read_exact(&mut bytes[4..]).await?;
            framing::recv(&mut bytes.as_slice(), self.limit)
        })
        .await?
    }

    pub async fn send(&mut self, value: &impl Serialize) -> io::Result<()> {
        let mut bytes = Vec::new();
        framing::send(&mut bytes, value, self.limit)?;
        timeout(CHANNEL_TIMEOUT, self.stream.get_mut().write_all(&bytes)).await?
    }
}
