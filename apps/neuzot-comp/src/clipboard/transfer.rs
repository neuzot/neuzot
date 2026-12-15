//! Pipe transfers run outside the compositor event loop. The wake FD shares
//! the poll set with all advertised formats, including a stalled first format.
use std::{
    collections::HashMap,
    io::{self, PipeReader, Read},
    os::fd::OwnedFd,
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

use smithay::reexports::rustix::{
    event::{poll, PollFd, PollFlags},
    fs::{fcntl_getfl, fcntl_setfl, OFlags},
    io::{write, Errno},
};

use super::{
    broker::Shared,
    formats::{collect_offer, expanded_formats, FormatData, MAX_FORMAT_BYTES, MAX_SELECTION_BYTES},
    Source,
};

pub(super) struct Capture {
    pub source: Source,
    pub streams: Vec<(String, PipeReader)>,
    pub deadline: Instant,
}

impl Capture {
    pub fn read(self, control: &Shared) -> Option<FormatData> {
        let Source {
            id, expected: base, ..
        } = self.source;
        let mut streams: Vec<_> = self
            .streams
            .into_iter()
            .map(|(mime, reader)| (mime, reader, Vec::new()))
            .collect();
        let mut total = 0u64;
        let mut completed = HashMap::new();
        let mut buf = [0u8; 16384];
        while !streams.is_empty() {
            if control.capture_cancelled(id, base) {
                return None;
            }
            let remaining = self.deadline.checked_duration_since(Instant::now())?;
            let mut fds = Vec::with_capacity(streams.len() + 1);
            fds.push(PollFd::new(&control.wake, PollFlags::IN));
            fds.extend(
                streams
                    .iter()
                    .map(|(_, pipe, _)| PollFd::new(pipe, PollFlags::IN)),
            );
            match poll(&mut fds, Some(&remaining.try_into().ok()?)) {
                Err(Errno::INTR) => continue,
                Ok(0) | Err(_) => return None,
                Ok(_) => {}
            }
            if !fds[0].revents().is_empty() {
                control.drain_wake();
                if control.capture_cancelled(id, base) {
                    return None;
                }
            }
            // Drain all writers concurrently. Some clients serialize their
            // sends in a different order from the order of advertised types.
            let ready: Vec<_> = fds
                .iter()
                .skip(1)
                .map(|f| !f.revents().is_empty())
                .collect();
            drop(fds);
            for (i, _) in ready.iter().enumerate().rev().filter(|(_, ready)| **ready) {
                let (_, pipe, bytes) = &mut streams[i];
                match pipe.read(&mut buf) {
                    Ok(0) => {
                        let (mime, _, bytes) = streams.swap_remove(i);
                        if !bytes.is_empty() {
                            completed.insert(mime, bytes);
                        }
                    }
                    Ok(n) => {
                        total += n as u64;
                        if total > MAX_SELECTION_BYTES
                            || (bytes.len() + n) as u64 > MAX_FORMAT_BYTES
                        {
                            return None;
                        }
                        bytes.extend_from_slice(&buf[..n]);
                    }
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => return None,
                }
            }
        }
        if control.capture_cancelled(id, base) {
            return None;
        }
        let names = completed.keys().cloned().collect();
        let formats = collect_offer(names, |mime, _| completed.remove(mime));
        (!formats.is_empty()).then_some(formats)
    }
}

struct SendJob {
    fd: OwnedFd,
    formats: Arc<FormatData>,
    mime: String,
    offset: usize,
    deadline: Instant,
}

impl SendJob {
    fn progress(&mut self) -> bool {
        let formats = expanded_formats(&self.formats);
        let Some(bytes) = formats.get(self.mime.as_str()) else {
            return false;
        };
        match write(&self.fd, &bytes[self.offset..]) {
            Ok(0) => false,
            Ok(n) => {
                self.offset += n;
                self.offset < bytes.len()
            }
            Err(Errno::AGAIN | Errno::INTR) => true,
            Err(_) => false,
        }
    }
}

pub(super) struct Writer(mpsc::SyncSender<SendJob>);

impl Writer {
    pub fn start() -> io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel::<SendJob>(32);
        std::thread::Builder::new()
            .name("clipboard-send".into())
            .spawn(move || {
                let mut pending: Vec<SendJob> = Vec::new();
                loop {
                    if pending.is_empty() {
                        let Ok(job) = rx.recv() else { break };
                        pending.push(job);
                    }
                    pending.extend(rx.try_iter().take(32 - pending.len()));
                    pending.retain_mut(|job| Instant::now() < job.deadline && job.progress());
                    if !pending.is_empty() {
                        let mut fds: Vec<_> = pending
                            .iter()
                            .map(|job| PollFd::new(&job.fd, PollFlags::OUT))
                            .collect();
                        let _ = poll(
                            &mut fds,
                            Some(&Duration::from_millis(10).try_into().unwrap()),
                        );
                    }
                }
            })?;
        Ok(Self(tx))
    }

    pub fn send(&self, formats: Arc<FormatData>, mime: String, fd: OwnedFd) {
        if fcntl_getfl(&fd)
            .and_then(|flags| fcntl_setfl(&fd, flags | OFlags::NONBLOCK))
            .is_err()
        {
            return;
        }
        let job = SendJob {
            fd,
            formats,
            mime,
            offset: 0,
            deadline: Instant::now() + Duration::from_secs(5),
        };
        if self.0.try_send(job).is_err() {
            tracing::warn!("Clipboard receiver queue full or disconnected");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::{Origin, SourceId};
    use std::io::Write;
    use std::thread;

    #[test]
    fn foreign_change_interrupts_a_blocked_pipe_before_the_writer_finishes() {
        let shared = Arc::new(Shared::new().unwrap());
        let id = SourceId(9);
        shared.supersede(id);
        shared.drain_wake();
        let (reader, mut writer) = io::pipe().unwrap();
        writer.write_all(b"partial B").unwrap();
        let capture = Capture {
            source: Source {
                id,
                expected: 10,
                origin: Origin::Wayland,
            },
            streams: vec![("text/plain".into(), reader)],
            deadline: Instant::now() + Duration::from_secs(5),
        };
        let gate = shared.clone();
        let (tx, rx) = mpsc::channel();
        let handle = thread::spawn(move || tx.send(capture.read(&gate)).unwrap());
        shared.changed("ours", "ours", 11);
        shared.changed("ours", "other", 10);
        assert!(matches!(
            rx.recv_timeout(Duration::from_millis(35)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        shared.changed("ours", "other", 11);
        assert!(rx
            .recv_timeout(Duration::from_millis(500))
            .unwrap()
            .is_none());
        handle.join().unwrap();
        assert_eq!(
            writer.write(b"late B").unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
    }

    #[test]
    fn partial_or_zero_byte_transfers_do_not_confirm_a_copy() {
        let shared = Shared::new().unwrap();
        let id = SourceId(1);
        shared.supersede(id);
        for stalled in [false, true] {
            let (reader, mut writer) = io::pipe().unwrap();
            if stalled {
                writer.write_all(b"incomplete").unwrap()
            } else {
                drop(writer);
            }
            let capture = Capture {
                source: Source {
                    id,
                    expected: 0,
                    origin: Origin::X11,
                },
                streams: vec![("text/plain".into(), reader)],
                deadline: Instant::now() + Duration::from_millis(35),
            };
            assert!(capture.read(&shared).is_none());
        }
    }
}
