#![cfg(feature = "framing")]

use neuzot_bus::framed::Channel;
use neuzot_proto::framing;
use std::{
    io::{self, Write},
    os::unix::net::UnixStream,
};

#[tokio::test]
async fn async_frames_interoperate_with_the_sync_transport_and_keep_buffered_frames()
-> io::Result<()> {
    let (mut sync, fd) = UnixStream::pair()?;
    let mut channel = Channel::new(fd.into(), 64)?;
    framing::send(&mut sync, &"첫 상태", 64)?;
    framing::send(&mut sync, &"갱신", 64)?;
    for value in ["첫 상태", "갱신"] {
        channel.ready().await?;
        assert_eq!(channel.receive::<String>().await?, value);
    }
    channel.send(&"reply").await?;
    assert_eq!(framing::recv::<String>(&mut sync, 64)?, "reply");
    Ok(())
}

#[tokio::test]
async fn malformed_truncated_or_oversized_frames_are_not_accepted() -> io::Result<()> {
    for (size, body, kind) in [
        (0u32, "", io::ErrorKind::InvalidData),
        (65, "", io::ErrorKind::InvalidData),
        (u32::MAX, "", io::ErrorKind::InvalidData),
        (1, "{", io::ErrorKind::InvalidData),
        (2, "{", io::ErrorKind::UnexpectedEof),
    ] {
        let (mut sync, fd) = UnixStream::pair()?;
        let mut channel = Channel::new(fd.into(), 64)?;
        sync.write_all(&size.to_be_bytes())?;
        sync.write_all(body.as_bytes())?;
        drop(sync);
        assert_eq!(channel.receive::<String>().await.unwrap_err().kind(), kind);
    }
    Ok(())
}
