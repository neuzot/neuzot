//! Deadline-bound length-prefixed JSON on a connected Unix stream.
//! Callers select limits and own the policy for disconnects and retries.
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    time::{Duration, Instant},
};

pub(crate) fn send(
    stream: &mut UnixStream, value: &impl Serialize, timeout: Duration, limit: usize,
) -> io::Result<()> {
    let bytes = serde_json::to_vec(value)?;
    if bytes.is_empty() || bytes.len() > limit.min(u32::MAX as usize) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let deadline = Instant::now() + timeout;
    let size = (bytes.len() as u32).to_be_bytes();
    for mut rest in [&size[..], &bytes[..]] {
        while !rest.is_empty() {
            stream.set_write_timeout(Some(remaining(deadline)?))?;
            match stream.write(rest) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => rest = &rest[n..],
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
    }
    Ok(())
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline.checked_duration_since(Instant::now())
        .filter(|d| !d.is_zero())
        .ok_or_else(|| io::ErrorKind::TimedOut.into())
}

/// Bound the whole frame, including a peer that only trickles a byte at a time.
pub(crate) fn receive<T: DeserializeOwned>(
    stream: &mut UnixStream,
    timeout: Duration,
    limit: usize,
) -> io::Result<T> {
    let deadline = Instant::now() + timeout;
    let mut fill = |mut rest: &mut [u8]| -> io::Result<()> {
        while !rest.is_empty() {
            stream.set_read_timeout(Some(remaining(deadline)?))?;
            match stream.read(rest) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => rest = &mut rest[n..],
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    };
    let mut size = [0u8; 4];
    fill(&mut size)?;
    let len = u32::from_be_bytes(size) as usize;
    if len == 0 || len > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; len];
    fill(&mut bytes)?;
    serde_json::from_slice(&bytes).map_err(|_| io::ErrorKind::InvalidData.into())
}
