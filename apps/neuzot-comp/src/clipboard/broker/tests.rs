//! Drive the actual compositor worker through a deterministic lost CAS.
//! The peer commits C just before receiving B and withholds CurrentChanged.
use super::*;
use crate::clipboard::Origin;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

struct PrivateBus(Child);
impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Race {
    Serial,
    AfterRegistration,
    DuringDisconnect,
    LostCommitReply,
    ForeignArchive,
    BeforeRefresh,
    DuringRefresh,
}

struct Trace {
    control: Arc<Shared>,
    race: Race,
    winner_snapshots: AtomicU64,
    revision: AtomicU64,
    registrations: AtomicU64,
    attempts: Mutex<Vec<(u64, Vec<u8>)>>,
}

struct RacingPeer(Arc<Trace>);

#[zbus::interface(name = "org.neuzot.Clipboard")]
impl RacingPeer {
    fn register_session(&self) -> String {
        let num = self.0.registrations.fetch_add(1, Ordering::Relaxed);
        format!("adapter-{num}")
    }

    fn register_session_with_revision(&self) -> (String, u64) {
        (
            self.register_session(),
            self.0.revision.load(Ordering::Acquire),
        )
    }

    fn unregister_session(&self, _session: &str) {}

    fn get_snapshot(&self, session: &str) -> zbus::fdo::Result<Metadata> {
        if self.0.race == Race::DuringDisconnect && session == "adapter-0" {
            // The first connection is lost. A commit occurs before the
            // second registration, whose baseline will already be 2.
            self.0.revision.store(2, Ordering::Release);
            return Err(zbus::fdo::Error::Failed("Disconnected".into()));
        }
        if matches!(self.0.race, Race::AfterRegistration | Race::ForeignArchive) {
            // The new session has already been registered at 1. Another
            // client changes the selection before we take the first snapshot.
            self.0.revision.store(2, Ordering::Release);
        }
        let revision = self.0.revision.load(Ordering::Acquire);
        if revision == 2 && self.0.race != Race::Serial {
            if self.0.winner_snapshots.fetch_add(1, Ordering::Relaxed) == 0 {
                if self.0.race == Race::DuringRefresh {
                    // The reply containing C has not left the server yet.
                    self.0.control.supersede(SourceId(2));
                }
            } else {
                // A second refresh proves the worker finished handling C.
                self.0.control.stopped.store(true, Ordering::Release);
            }
            self.0.control.notify_broker();
        }
        let origin = match revision {
            1 => "old-registration",
            2 if self.0.race == Race::LostCommitReply => "adapter-0",
            2 if self.0.race == Race::ForeignArchive => "other",
            2 => "",
            _ => session,
        };
        Ok((revision, origin.into(), vec![("text/plain".into(), 1)]))
    }

    fn read_current(&self, revision: u64, mime: &str) -> BusFd {
        assert_eq!(revision, 2);
        let mut files = commit_files(&vec![(mime.into(), b"C".to_vec())]).unwrap();
        files.pop().unwrap().2
    }

    fn commit_current(
        &self,
        _session: &str,
        expected: u64,
        mut formats: Vec<(String, u64, BusFd)>,
    ) -> zbus::fdo::Result<u64> {
        let mut bytes = Vec::new();
        File::from(OwnedFd::from(formats.pop().unwrap().2))
            .read_to_end(&mut bytes)
            .unwrap();
        self.0.attempts.lock().unwrap().push((expected, bytes));
        if self.0.revision.load(Ordering::Acquire) == 1 {
            // The competing client wins between GetSnapshot and CommitCurrent.
            self.0.revision.store(2, Ordering::Release);
            if self.0.race == Race::LostCommitReply {
                // B was committed, but no successful response made it back.
                self.0.control.owner_gone(SourceId(1));
                return Err(zbus::fdo::Error::Failed("ReplyLost".into()));
            }
            if self.0.race == Race::BeforeRefresh {
                // D starts while the error reply for B is in flight.
                self.0.control.supersede(SourceId(2));
            }
            return Err(zbus::fdo::Error::Failed("StaleRevision".into()));
        }
        assert_eq!(expected, 2);
        self.0.revision.store(3, Ordering::Release);
        self.0.control.stopped.store(true, Ordering::Release);
        Ok(3)
    }
}

fn run_interleaving(race: Race) {
    let mut bus = PrivateBus(
        Command::new("dbus-daemon")
            .env_clear()
            .args([
                "--session",
                "--nofork",
                "--nopidfile",
                "--print-address=1",
                "--address=unix:tmpdir=/tmp",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut address = String::new();
    BufReader::new(bus.0.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    let address = address.trim();
    assert!(address.starts_with("unix:"));
    let shared = Arc::new(Shared::new().unwrap());
    let trace = Arc::new(Trace {
        control: shared.clone(),
        race,
        revision: AtomicU64::new(1),
        registrations: AtomicU64::new(0),
        winner_snapshots: AtomicU64::new(0),
        attempts: Mutex::default(),
    });
    let _server = Builder::address(address)
        .unwrap()
        .name(BUS_CLIPBOARD)
        .unwrap()
        .serve_at(PATH_CLIPBOARD, RacingPeer(trace.clone()))
        .unwrap()
        .build()
        .unwrap();
    let client = Builder::address(address)
        .unwrap()
        .method_timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    let offer = |id, expected, bytes: &[u8]| {
        shared.supersede(SourceId(id));
        shared.archive(Collected {
            source: Source {
                id: SourceId(id),
                expected,
                origin: Origin::Wayland,
            },
            formats: Arc::new(vec![("text/plain".into(), bytes.to_vec())]),
        });
        shared.notify_broker();
    };
    if !matches!(
        race,
        Race::AfterRegistration | Race::DuringDisconnect | Race::ForeignArchive
    ) {
        offer(1, 1, b"B");
    }
    let (tx, rx) = mpsc::sync_channel(1);
    let control = shared.clone();
    let reconnect = matches!(race, Race::DuringDisconnect | Race::LostCommitReply);
    let address = address.to_owned();
    let worker = thread::spawn(move || {
        let mut cursor = Cursor::default();
        let result = registered(&client, &control, &tx, &mut cursor);
        let _ = client.close();
        if !reconnect {
            return result;
        }
        let err = result.unwrap_err();
        assert!(err.contains(if race == Race::DuringDisconnect {
            "Disconnected"
        } else {
            "ReplyLost"
        }));
        let next = Builder::address(address.as_str())
            .unwrap()
            .method_timeout(Duration::from_secs(2))
            .build()
            .unwrap();
        let result = registered(&next, &control, &tx, &mut cursor);
        let _ = next.close();
        result
    });
    if race != Race::Serial {
        let first = rx.recv_timeout(Duration::from_secs(3));
        worker.join().unwrap().unwrap();
        assert_eq!(trace.winner_snapshots.load(Ordering::Acquire), 2);
        assert_eq!(
            trace.registrations.load(Ordering::Acquire),
            if reconnect { 2 } else { 1 }
        );
        if matches!(race, Race::AfterRegistration | Race::DuringDisconnect) {
            let Request::Select(_, revision, winner) =
                first.expect("lost the change between registration and first snapshot")
            else {
                panic!("expected C")
            };
            assert_eq!(revision, 2);
            assert_eq!(winner[0].1, b"C");
            assert!(trace.attempts.lock().unwrap().is_empty());
        } else if race == Race::ForeignArchive {
            assert!(matches!(first, Err(mpsc::RecvTimeoutError::Disconnected)));
            assert_eq!(shared.external(), 2);
            assert!(trace.attempts.lock().unwrap().is_empty());
        } else {
            if race == Race::LostCommitReply {
                assert_eq!(shared.ended.load(Ordering::Acquire), 1);
            } else {
                assert_eq!(shared.source.load(Ordering::Acquire), 2);
            }
            assert!(
                matches!(first, Err(mpsc::RecvTimeoutError::Disconnected)),
                "a delayed response was sent to the wrong seat owner"
            );
            assert_eq!(*trace.attempts.lock().unwrap(), [(1, b"B".to_vec())]);
        }
        assert_eq!(shared.observed(), 2);
        assert!(rx.try_recv().is_err());
        return;
    }
    let Request::Select(_, revision, winner) = rx.recv_timeout(Duration::from_secs(3)).unwrap()
    else {
        panic!("expected C")
    };
    assert_eq!(revision, 2);
    assert_eq!(winner[0].1, b"C");
    offer(2, 2, b"D");
    // Successful archiving is not a seat update.
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(3)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    ));
    assert_eq!(shared.observed(), 3);
    worker.join().unwrap().unwrap();
    assert_eq!(trace.registrations.load(Ordering::Relaxed), 1);
    assert_eq!(
        *trace.attempts.lock().unwrap(),
        [(1, b"B".to_vec()), (2, b"D".to_vec())]
    );
}

#[test]
fn stale_commit_reloads_the_winner_without_retrying_or_reconnecting() {
    run_interleaving(Race::Serial);
}

#[test]
fn a_commit_after_registration_is_not_swallowed_by_the_first_snapshot() {
    run_interleaving(Race::AfterRegistration);
}

#[test]
fn a_new_local_source_before_the_stale_refresh_keeps_the_seat() {
    run_interleaving(Race::BeforeRefresh);
}

#[test]
fn a_new_local_source_during_the_stale_refresh_keeps_the_seat() {
    run_interleaving(Race::DuringRefresh);
}

#[test]
fn reconnect_detects_an_external_copy_made_before_reregistration() {
    run_interleaving(Race::DuringDisconnect);
}

#[test]
fn reconnect_does_not_echo_an_unacknowledged_commit_from_the_old_session() {
    run_interleaving(Race::LostCommitReply);
}

#[test]
fn another_sessions_archive_never_takes_the_local_seat() {
    run_interleaving(Race::ForeignArchive);
}
