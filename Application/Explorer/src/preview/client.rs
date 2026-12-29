//! One background transport per selection owner (Explorer pane or memo).
//! No file is opened by this adapter and no decoder runs on the UI thread.
use super::{Content, Error, Event, Reply, Request, wire};
use crate::transport::{self, Channel};
pub use neuzot_ui::raster::RasterImage;
use std::{
    io,
    os::{fd::AsRawFd, unix::net::UnixStream},
    sync::mpsc,
    time::{Duration, Instant},
};

pub fn spawn(mut deliver: impl FnMut(Reply) -> bool + Send + 'static) -> mpsc::Sender<Request> {
    let (sender, requests) = mpsc::channel();
    std::thread::Builder::new()
        .name("explorer-preview".into())
        .spawn(move || {
            let mut next = None;
            while let Some(mut request) = next.take().or_else(|| requests.recv().ok()) {
                // Selection changes while opening the bus supersede earlier
                // loads. Playback controls belong only to an existing video.
                while let Ok(newer) = requests.try_recv() {
                    if !matches!(newer, Request::Playback { .. }) {
                        request = newer;
                    }
                }
                let serial = match &request {
                    Request::Load { serial, .. } | Request::Folder { serial, .. }
                    | Request::Image { serial, .. } => *serial,
                    Request::Playback { .. } | Request::Cancel => continue,
                };
                let mut video = false;
                let result = session(&requests, &mut deliver, request, serial, &mut video);
                match result {
                    Ok(Finish::Next(request)) => next = Some(request),
                    Ok(Finish::Done) => {}
                    Ok(Finish::Stop) => break,
                    Err(_) => {
                        let event = if video {
                            Event::PlaybackFailed
                        } else {
                            Event::Loaded(Err(Error::Unavailable))
                        };
                        if !deliver(Reply { serial, event }) {
                            break;
                        }
                    }
                }
            }
        })
        .expect("start Explorer preview client");
    sender
}

enum Finish {
    Next(Request),
    Done,
    Stop,
}

// A single request holds the descriptor until completion, supersession or
// cancellation. Dropping it wakes the service even while a decoder is paused.
// Reconnect only for a new request, never resume an old video on a new lease.
fn session(
    requests: &mpsc::Receiver<Request>,
    deliver: &mut impl FnMut(Reply) -> bool,
    request: Request,
    serial: u64,
    video: &mut bool,
) -> io::Result<Finish> {
    let (mut stream, owner) = transport::connect(Channel::Preview)?;
    let timeout = Some(Duration::from_secs(3));
    stream.set_write_timeout(timeout)?;
    stream.set_read_timeout(timeout)?;
    transport::send(&mut stream, &request, wire::MAX_COMMAND)?;
    // Some formats require separate metadata and raster decoder invocations.
    let mut deadline = Instant::now() + Duration::from_secs(25);
    let mut playing = false;
    loop {
        let control = if *video && !playing {
            // No periodic wake-ups for an idle thumbnail.
            Some(requests.recv().unwrap_or(Request::Cancel))
        } else {
            match requests.try_recv() {
                Ok(request) => Some(request),
                Err(mpsc::TryRecvError::Disconnected) => return Ok(Finish::Stop),
                Err(mpsc::TryRecvError::Empty) => None,
            }
        };
        match control {
            Some(Request::Cancel) => return Ok(Finish::Done),
            Some(Request::Playback { serial: owner, playing: play }) => {
                if *video && owner == serial && play != playing {
                    transport::send(
                        &mut stream,
                        &Request::Playback { serial, playing: play },
                        wire::MAX_COMMAND,
                    )?;
                    playing = play;
                    deadline = Instant::now() + Duration::from_secs(15);
                }
                continue;
            }
            Some(request) => return Ok(Finish::Next(request)),
            None => {}
        }

        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        if !ready(&stream)? {
            continue;
        }
        let reply = wire::read(&mut stream, RasterImage::new)?;
        if owner.is_lost() { return Err(io::ErrorKind::ConnectionAborted.into()); }
        if reply.serial != serial {
            return Err(io::ErrorKind::InvalidData.into());
        }
        match &reply.event {
            Event::Loaded(Ok(Content::Video(_))) if !*video => *video = true,
            Event::Loaded(_) | Event::Folder { .. } if !*video => {
                return Ok(if deliver(reply) { Finish::Done } else { Finish::Stop });
            }
            Event::Frame(_) if *video => deadline = Instant::now() + Duration::from_secs(15),
            Event::Ended | Event::PlaybackFailed if *video => playing = false,
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
        if !deliver(reply) {
            return Ok(Finish::Stop);
        }
    }
}

// Wait for the first byte without blocking cancellation on a slow decoder.
// Once the header starts, a separate timeout bounds incomplete transfers.
fn ready(stream: &UnixStream) -> io::Result<bool> {
    let mut fd = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: the stream is borrowed for the entire poll and there is one fd.
    let result = unsafe { libc::poll(&mut fd, 1, 16) };
    if result < 0 {
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
    Ok(result > 0)
}
