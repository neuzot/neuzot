//! Serialize audio and brightness keys away from the Wayland loop. Never retry a mutation.
use neuzot_device_controls::levels::{self, LevelAction, LevelInfo, unavailable};
use smithay_client_toolkit::reexports::calloop::channel;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

pub struct Update {
    pub id: u64,
    pub info: LevelInfo,
}

type Request = (u64, LevelAction, Instant);

const MAX_REPEATS: usize = 8;

pub struct Worker {
    tx: mpsc::SyncSender<Request>,
    pending_repeats: Arc<AtomicUsize>,
}

impl Worker {
    fn channel() -> (Self, mpsc::Receiver<Request>) {
        // Leave space for discrete output and microphone mute keys even
        // when a held volume key saturates the adjustment queue.
        let (tx, rx) = mpsc::sync_channel(MAX_REPEATS + 8);
        (
            Self {
                tx,
                pending_repeats: Arc::default(),
            },
            rx,
        )
    }

    pub fn spawn(events: channel::Sender<Update>) -> Self {
        let (worker, rx) = Self::channel();
        let pending = worker.pending_repeats.clone();
        std::thread::spawn(move || {
            while let Ok((id, action, queued)) = rx.recv() {
                if repeatable(action) {
                    pending.fetch_sub(1, Ordering::Relaxed);
                }
                let info = if expired(action, queued.elapsed()) {
                    unavailable(action)
                } else {
                    execute(action)
                };
                if events.send(Update { id, info }).is_err() {
                    break;
                }
            }
        });
        worker
    }

    pub fn queue(&self, id: u64, action: LevelAction) -> Result<(), Update> {
        let failed = || Update {
            id,
            info: unavailable(action),
        };
        let saturated = repeatable(action)
            && self.pending_repeats.fetch_add(1, Ordering::Relaxed) >= MAX_REPEATS;
        if saturated || self.tx.try_send((id, action, Instant::now())).is_err() {
            if repeatable(action) {
                self.pending_repeats.fetch_sub(1, Ordering::Relaxed);
            }
            return Err(failed());
        }
        Ok(())
    }
}

fn repeatable(action: LevelAction) -> bool {
    !matches!(action, LevelAction::Mute | LevelAction::MicMute)
}

// Drop stale held-key repeats after a stall. A missed toggle would invert the
// meaning of the next mute key, so always attempt each accepted toggle once.
fn expired(action: LevelAction, age: Duration) -> bool {
    repeatable(action) && age > Duration::from_millis(750)
}

pub fn standalone(action: LevelAction) {
    crate::osd::report(execute(action));
}

fn execute(action: LevelAction) -> LevelInfo {
    let info = levels::execute(action);
    if !matches!(action, LevelAction::VolumeShow | LevelAction::BrightnessShow) {
        neuzot_shell_common::desktop::refresh_devices();
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_volume_key_leaves_room_for_discrete_mute_keys() {
        let (worker, rx) = Worker::channel();
        for i in 0..MAX_REPEATS {
            assert!(worker.queue(i as u64, LevelAction::VolumeUp).is_ok());
        }
        assert!(worker.queue(98, LevelAction::VolumeDown).is_err());
        assert!(worker.queue(99, LevelAction::MicMute).is_ok());
        assert!(worker.queue(100, LevelAction::Mute).is_ok());
        let actions = rx
            .try_iter()
            .skip(MAX_REPEATS)
            .map(|v| v.1)
            .collect::<Vec<_>>();
        assert_eq!(actions, [LevelAction::MicMute, LevelAction::Mute]);
    }

    #[test]
    fn a_delayed_mute_is_not_a_held_volume_step() {
        let delay = Duration::from_secs(2);
        assert!(expired(LevelAction::VolumeUp, delay));
        assert!(expired(LevelAction::VolumeDown, delay));
        assert!(expired(LevelAction::BrightnessUp, delay));
        assert!(!expired(LevelAction::Mute, delay));
        assert!(!expired(LevelAction::MicMute, delay));
    }
}
