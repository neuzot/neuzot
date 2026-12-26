//! Right button routing. Only the device thread owns an active press.
//! Hit testing and selection live at the other end of the nonblocking link.

use std::os::fd::{AsFd, BorrowedFd};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use neuzot_bindings::gesture::{Limits, Trigger};
use neuzot_proto::pingdial::{Link, Message, monotonic_ns};

// Provisional until the session latency measurements are available.
// This is a reply deadline, not the first-frame performance target.
const REPLY_LIMIT: Duration = Duration::from_millis(250);

#[derive(Debug, PartialEq, Eq)]
pub enum NativeButton {
    Down,
    Up,
    Tap,
}

enum Display {
    Preparing,
    Requested(Instant),
    Shown,
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    NativeDown,
    Held {
        trigger: Trigger,
        dx: f32,
        dy: f32,
        display: Display,
    },
    Released(Instant),
}

#[derive(Default)]
pub struct RightPress {
    link: Option<Link>,
    id: u64,
    phase: Phase,
}

impl RightPress {
    pub fn attach(&mut self, link: Link) {
        // A new connection cannot acquire an in-progress native drag.
        assert!(self.link.is_none());
        self.link = Some(link);
        self.id = 0;
    }

    pub(crate) fn socket(&self) -> Option<BorrowedFd<'_>> {
        self.link.as_ref().map(AsFd::as_fd)
    }

    fn send(&mut self, message: Message) -> bool {
        if self
            .link
            .as_mut()
            .is_some_and(|link| link.send(message).is_ok())
        {
            true
        } else {
            // A partial frame is never dispatched. Do not retry it, even on a
            // fresh connection, or let later frames complete it.
            self.link = None;
            false
        }
    }

    pub fn begin(
        &mut self,
        now: Instant,
        limits: Option<Limits>,
        mut emit: impl FnMut(NativeButton),
    ) {
        let pressed_at_ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        // Two presses can arrive in one evdev batch. Finish a queued reply
        // first, then explicitly cancel any remaining unresolved request.
        if let Some(event) = self.poll(now) {
            emit(event);
        }
        if let Some(event) = self.interrupt() {
            emit(event);
        }
        if let Some(limits) = limits
            && self.link.is_some()
            && let Some(id) = self.id.checked_add(1)
            && self.send(Message::Prepare { id, pressed_at_ns })
        {
            self.id = id;
            self.phase = Phase::Held {
                trigger: Trigger::begin(now, limits),
                dx: 0.,
                dy: 0.,
                display: Display::Preparing,
            };
        } else {
            if self.id == u64::MAX {
                self.link = None;
            }
            self.phase = Phase::NativeDown;
            emit(NativeButton::Down);
        }
    }

    /// A zero delta checks the hold deadline without duplicating movement.
    pub fn motion(&mut self, now: Instant, delta_x: f32, delta_y: f32) -> Option<NativeButton> {
        let Phase::Held {
            trigger,
            dx,
            dy,
            display,
        } = &mut self.phase
        else {
            return None;
        };
        *dx += delta_x;
        *dy += delta_y;
        let id = self.id;
        if trigger.advance(now, *dx, *dy) {
            let open = Message::Open {
                id,
                dx: *dx,
                dy: *dy,
                recognized_ns: monotonic_ns(),
            };
            if !self.send(open) {
                return self.disconnect();
            }
            if let Phase::Held { display, .. } = &mut self.phase {
                *display = Display::Requested(now + REPLY_LIMIT);
            }
        } else if !matches!(display, Display::Preparing) && (delta_x != 0. || delta_y != 0.) {
            let movement = Message::Move {
                id,
                dx: *dx,
                dy: *dy,
            };
            if !self.send(movement) {
                return self.disconnect();
            }
        }
        None
    }

    pub fn release(&mut self, now: Instant) -> Option<NativeButton> {
        // The hold deadline may have passed since the previous polling tick.
        if self.motion(now, 0., 0.) == Some(NativeButton::Down) {
            self.phase = Phase::Idle;
            return Some(NativeButton::Tap);
        }
        match &self.phase {
            Phase::Idle | Phase::Released(_) => None,
            Phase::NativeDown => {
                self.phase = Phase::Idle;
                Some(NativeButton::Up)
            }
            Phase::Held {
                display: Display::Preparing,
                ..
            } => {
                self.interrupt();
                Some(NativeButton::Tap)
            }
            Phase::Held { trigger, .. } => {
                let before_hold = trigger.before_hold(now);
                self.phase = Phase::Released(now + REPLY_LIMIT);
                if !self.send(Message::Release {
                    id: self.id,
                    before_hold,
                }) {
                    self.phase = Phase::Idle;
                }
                None
            }
        }
    }

    pub fn interrupt(&mut self) -> Option<NativeButton> {
        match std::mem::take(&mut self.phase) {
            Phase::NativeDown => return Some(NativeButton::Up),
            Phase::Held { .. } | Phase::Released(_) => {
                self.send(Message::Abort { id: self.id });
            }
            Phase::Idle => {}
        }
        None
    }

    fn disconnect(&mut self) -> Option<NativeButton> {
        self.link = None;
        match self.phase {
            Phase::Held {
                display: Display::Preparing,
                ..
            } => {
                self.phase = Phase::NativeDown;
                Some(NativeButton::Down)
            }
            // Once Open might have arrived, never replay an uncertain click.
            Phase::Held { .. } | Phase::Released(_) => {
                self.phase = Phase::Idle;
                None
            }
            Phase::Idle | Phase::NativeDown => None,
        }
    }

    pub fn poll(&mut self, now: Instant) -> Option<NativeButton> {
        if let Phase::Held {
            display: Display::Requested(deadline),
            ..
        }
        | Phase::Released(deadline) = self.phase
            && now >= deadline
        {
            self.interrupt();
            self.link = None;
            return None;
        }

        // Bound work per turn so a noisy peer cannot starve physical events.
        for _ in 0..32 {
            let reply = match self.link.as_mut()?.recv() {
                Ok(Some(reply)) if reply.id() != self.id => continue,
                Ok(Some(reply)) => reply,
                Ok(None) => break,
                Err(_) => return self.disconnect(),
            };
            match (&mut self.phase, reply) {
                (
                    Phase::Held {
                        display: display @ Display::Requested(_),
                        ..
                    },
                    Message::Shown { .. },
                ) => {
                    *display = Display::Shown;
                }
                (
                    Phase::Held {
                        display: Display::Preparing | Display::Requested(_),
                        ..
                    },
                    Message::Native { .. },
                ) => {
                    self.interrupt();
                    self.phase = Phase::NativeDown;
                    return Some(NativeButton::Down);
                }
                (Phase::Released(_), Message::Native { .. }) => {
                    self.interrupt();
                    return Some(NativeButton::Tap);
                }
                (Phase::Released(_), Message::Selected { id }) => {
                    self.phase = Phase::Idle;
                    self.send(Message::Commit { id });
                }
                (Phase::Held { .. } | Phase::Released(_), Message::Cancel { .. }) => {
                    self.interrupt();
                }
                _ => {}
            }
        }
        None
    }
}

#[test]
fn native_click_and_late_hit_test_are_delivered_once() {
    use NativeButton::*;
    let now = Instant::now();
    let limits = Some(Limits {
        open_px: 47,
        hold_ms: 150,
    });
    let (client, mut peer) = Link::pair().unwrap();
    let mut right = RightPress::default();
    right.attach(client);
    let unexpected = |event| panic!("unexpected native event {event:?}");

    right.begin(now, limits, unexpected);
    assert_eq!(right.release(now), Some(Tap));
    right.begin(now, limits, unexpected);
    peer.send(Message::Native { id: 1 }).unwrap();
    assert_eq!(right.poll(now), None);
    peer.send(Message::Native { id: 2 }).unwrap();
    assert_eq!(right.poll(now), Some(Down));
    peer.send(Message::Native { id: 2 }).unwrap();
    assert_eq!(right.poll(now), None);
    assert_eq!(right.release(now), Some(Up));

    right.begin(now, limits, unexpected);
    assert_eq!(right.motion(now, 47., 0.), None);
    assert_eq!(right.release(now), None);
    peer.send(Message::Native { id: 3 }).unwrap();
    peer.send(Message::Native { id: 3 }).unwrap();
    assert_eq!(right.poll(now), Some(Tap));
    assert_eq!(right.poll(now), None);
    assert_eq!(right.interrupt(), None);
}
