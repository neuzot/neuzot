//! Single writer for the opt-in calendar. All secret storage and I/O live on
//! this thread. Only the latest projected event per group and period survives.
mod events;
mod http;
mod oauth;

use super::Event;
use events::{Journal, Scheduled};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub(crate) enum Command {
    Connect,
    Disconnect,
    Publish(Vec<Event>),
}
#[derive(Debug, PartialEq)]
enum Error {
    Setup,
    Auth,
    Keyring,
    Retry,
    Invalid,
    Unavailable,
    Cancelled,
    Storage,
}
type Result<T> = std::result::Result<T, Error>;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(crate) fn spawn(home: PathBuf, status: impl Fn(String) + Send + 'static) -> Sender<Command> {
    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("quota-calendar".into())
        .spawn(move || {
            let location = |var, sub| {
                std::env::var_os(var)
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .unwrap_or_else(|| home.join(sub))
            };
            let client =
                location("XDG_CONFIG_HOME", ".config").join("neuzot/google-calendar-client.json");
            let path =
                location("XDG_STATE_HOME", ".local/state").join("neuzot/quota-calendar.json");
            let Ok(journal) = Journal::load(&path) else {
                status("연결 실패".into());
                return;
            };
            let mut worker = Worker {
                client,
                path,
                journal,
                access: None,
            };
            let mut inbox = Inbox {
                rx,
                next: None,
                events: Vec::new(),
                changed: false,
                closed: false,
            };
            let mut backoff = 15;
            let mut wait = None;
            status(worker.label().into());
            while inbox.wake(wait) {
                inbox.changed = false;
                let result = match inbox.next.take() {
                    Some(Command::Connect) if worker.journal.key.is_none() => {
                        status("인증 중".into());
                        worker.connect(&mut inbox)
                    }
                    Some(Command::Disconnect) => worker.disconnect(),
                    _ => Ok(()),
                }
                .and_then(|_| worker.publish(&mut inbox));
                wait = None;
                let message = match result {
                    Ok(()) => {
                        backoff = 15;
                        worker.label()
                    }
                    Err(Error::Cancelled) => continue,
                    Err(Error::Retry) if worker.journal.key.is_some() => {
                        wait = Some(Duration::from_secs(backoff));
                        backoff = (backoff * 2).min(900);
                        "연결됨 · 재시도 대기"
                    }
                    Err(_) if worker.journal.key.is_some() => {
                        worker.access = None;
                        "연결됨 · 다시 연결 필요"
                    }
                    Err(Error::Setup) => "OAuth 설정 필요",
                    Err(Error::Auth) => "인증 실패",
                    Err(Error::Keyring) => "키링 확인 필요",
                    Err(_) => "연결 실패",
                };
                status(message.into());
            }
        });
    tx
}

struct Inbox {
    rx: Receiver<Command>,
    next: Option<Command>,
    events: Vec<Scheduled>,
    changed: bool,
    closed: bool,
}

impl Inbox {
    fn accept(&mut self, cmd: Command) {
        if let Command::Publish(events) = cmd {
            let mut snapshot = Vec::new();
            for item in events.into_iter().filter_map(Scheduled::from_event) {
                if !snapshot.iter().any(|e| item.same_slot(e)) {
                    snapshot.push(item)
                }
            }
            if snapshot != self.events {
                self.events = snapshot;
                self.changed = true;
            }
        } else {
            self.next = Some(cmd);
        }
    }

    fn active(&mut self) -> bool {
        while self.next.is_none() && !self.closed {
            match self.rx.try_recv() {
                Ok(cmd) => self.accept(cmd),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => self.closed = true,
            }
        }
        self.next.is_none() && !self.closed
    }

    fn wake(&mut self, wait: Option<Duration>) -> bool {
        let start = Instant::now();
        loop {
            self.active();
            if self.closed {
                return false;
            }
            if self.changed || self.next.is_some() {
                return true;
            }
            let cmd = if let Some(wait) = wait {
                match self.rx.recv_timeout(wait.saturating_sub(start.elapsed())) {
                    Ok(c) => c,
                    Err(RecvTimeoutError::Timeout) => return true,
                    Err(_) => return false,
                }
            } else if let Ok(c) = self.rx.recv() {
                c
            } else {
                return false;
            };
            self.accept(cmd);
        }
    }
}

struct Worker {
    client: PathBuf,
    path: PathBuf,
    journal: Journal,
    access: Option<(String, Instant)>,
}

impl Worker {
    fn label(&self) -> &'static str {
        if self.journal.key.is_some() {
            "연결됨"
        } else {
            "연결 안 됨"
        }
    }

    fn connect(&mut self, inbox: &mut Inbox) -> Result<()> {
        let (access, refresh) = oauth::authorize(&self.client, || inbox.active())?;
        if !inbox.active() {
            return Err(Error::Cancelled);
        }
        self.journal.attach(&access, &mut || inbox.active())?;
        self.journal.save(&self.path)?;
        if !inbox.active() {
            return Err(Error::Cancelled);
        }
        let key = oauth::random()?;
        oauth::store(&key, &refresh)?;
        if !inbox.active() {
            oauth::clear(&key)?;
            return Err(Error::Cancelled);
        }
        self.journal.key = Some(key);
        if let Err(e) = self.journal.save(&self.path) {
            if let Some(k) = self.journal.key.take() {
                let _ = oauth::clear(&k);
            }
            return Err(e);
        }
        self.access = Some((access, Instant::now()));
        Ok(())
    }

    fn disconnect(&mut self) -> Result<()> {
        self.access = None;
        if let Some(k) = self.journal.key.take() {
            let saved = self.journal.save(&self.path);
            oauth::clear(&k)?;
            saved?;
        }
        Ok(())
    }

    fn publish(&mut self, inbox: &mut Inbox) -> Result<()> {
        inbox.changed = false;
        let Some(key) = self.journal.key.clone() else {
            return Ok(());
        };
        for event in inbox.events.clone() {
            if !inbox.active() || inbox.changed {
                return Err(Error::Cancelled);
            }
            if !event.due(&self.journal, now()) {
                continue;
            }
            if self
                .access
                .as_ref()
                .is_none_or(|(_, at)| at.elapsed() >= Duration::from_secs(3000))
            {
                self.access = Some((oauth::refresh(&self.client, &key)?, Instant::now()));
            }
            let (access, _) = self.access.as_ref().ok_or(Error::Auth)?;
            event.publish(&mut self.journal, &self.path, access, || {
                inbox.active() && !inbox.changed && event.future(now())
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disconnect_interrupts_auth_and_only_latest_projection_survives() {
        let (tx, rx) = mpsc::channel();
        let mut inbox = Inbox {
            rx,
            next: None,
            events: vec![],
            changed: false,
            closed: false,
        };
        let event = Event {
            group: "Codex",
            period: "주간",
            remaining: None,
            cost_usd: None,
            reset_at: 300,
        };
        tx.send(Command::Publish(vec![event.clone(), event]))
            .unwrap();
        assert!(inbox.active());
        assert_eq!(inbox.events.len(), 1);
        tx.send(Command::Publish(vec![])).unwrap();
        tx.send(Command::Disconnect).unwrap();
        assert!(!inbox.active());
        assert!(inbox.events.is_empty());
        assert!(matches!(inbox.next, Some(Command::Disconnect)));
    }
}
