//! Sleep on a mailbox and an absolute wall-clock deadline, including suspend.
use super::observer::Message;
use rustix::{
    event::{EventfdFlags, PollFd, PollFlags, eventfd, poll},
    fd::OwnedFd,
    io::{Errno, read, write},
    time::{
        Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
        timerfd_settime,
    },
};
use std::sync::{Arc, mpsc};

#[derive(Clone)]
pub(super) struct Sender(mpsc::Sender<Message>, Arc<OwnedFd>);
pub(super) struct Receiver(mpsc::Receiver<Message>, Arc<OwnedFd>, OwnedFd);
pub(super) fn channel() -> rustix::io::Result<(Sender, Receiver)> {
    let (tx, rx) = mpsc::channel();
    let bell = Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?);
    let timer = timerfd_create(
        TimerfdClockId::Realtime,
        TimerfdFlags::CLOEXEC | TimerfdFlags::NONBLOCK,
    )?;
    Ok((Sender(tx, bell.clone()), Receiver(rx, bell, timer)))
}
impl Sender {
    pub fn send(&self, msg: Message) {
        if self.0.send(msg).is_ok() {
            while write(&*self.1, &1u64.to_ne_bytes()) == Err(Errno::INTR) {}
        }
    }
}
impl Receiver {
    pub fn wait(&self, at: Option<u64>) -> rustix::io::Result<mpsc::TryIter<'_, Message>> {
        timerfd_settime(
            &self.2,
            TimerfdTimerFlags::ABSTIME,
            &Itimerspec {
                it_interval: Timespec::default(),
                it_value: Timespec {
                    tv_sec: at.unwrap_or(0) as i64,
                    tv_nsec: 0,
                },
            },
        )?;
        let mut fds = [
            PollFd::new(&*self.1, PollFlags::IN),
            PollFd::new(&self.2, PollFlags::IN),
        ];
        loop {
            match poll(&mut fds, None) {
                Err(Errno::INTR) => continue,
                result => {
                    result?;
                    break;
                }
            }
        }
        let mut buf = [0; 8];
        let _ = read(&*self.1, &mut buf);
        let _ = read(&self.2, &mut buf);
        Ok(self.0.try_iter())
    }
}
