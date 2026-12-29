use super::*;
use std::{io::Read, sync::Barrier, thread};

const IDLE: Duration = Duration::from_millis(5);

fn age(channels: &Channels) {
    channels.0.lock().unwrap().as_mut().unwrap().last_use = Instant::now() - IDLE;
}

#[test]
fn idle_owner_closes_both_admission_paths() {
    let channels = Arc::new(Channels::new());
    assert!(!channels.retire_if_idle(Duration::from_secs(60)));
    age(&channels);
    assert!(channels.retire_if_idle(IDLE));
    let (server, _client) = UnixStream::pair().unwrap();
    for stream in [Some(&server), None] {
        assert_eq!(
            channels.lease(stream).err().unwrap().kind(),
            io::ErrorKind::ConnectionAborted
        );
    }
}

#[test]
fn review_and_quiet_history_each_prevent_idle_exit_until_the_last_close() {
    let channels = Arc::new(Channels::new());
    let (server, _client) = UnixStream::pair().unwrap();
    let review = channels.lease(Some(&server)).unwrap();
    age(&channels);
    assert!(!channels.retire_if_idle(IDLE));
    let history = channels.lease(None).unwrap();
    drop(review);
    age(&channels);
    assert!(!channels.retire_if_idle(IDLE));
    let before_close = Instant::now();
    drop(history);
    assert!(channels.0.lock().unwrap().as_ref().unwrap().last_use >= before_close);
    assert!(!channels.retire_if_idle(Duration::from_secs(60)));
    age(&channels);
    assert!(channels.retire_if_idle(IDLE));
}

#[test]
fn open_and_idle_retirement_cannot_both_win() {
    let (server, _client) = UnixStream::pair().unwrap();
    for stream in [Some(&server), None] {
        let channels = Arc::new(Channels::new());
        age(&channels);
        let barrier = Barrier::new(2);
        thread::scope(|scope| {
            let opening = scope.spawn(|| {
                barrier.wait();
                channels.lease(stream)
            });
            barrier.wait();
            let retired = channels.retire_if_idle(IDLE);
            let lease = opening.join().unwrap();
            assert_ne!(retired, lease.is_ok());
        });
    }
}

#[test]
fn name_loss_interrupts_every_live_channel_even_with_open_history() {
    let channels = Arc::new(Channels::new());
    let _history = channels.lease(None).unwrap();
    let (first, mut a) = UnixStream::pair().unwrap();
    let (second, mut b) = UnixStream::pair().unwrap();
    let _review = channels.lease(Some(&first)).unwrap();
    let _other = channels.lease(Some(&second)).unwrap();
    channels.retire();
    assert!(channels.lease(Some(&first)).is_err());
    assert!(channels.lease(None).is_err());
    for client in [&mut a, &mut b] {
        client
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        assert_eq!(client.read(&mut [0]).unwrap(), 0);
    }
}
