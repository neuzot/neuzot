//! Exercise Mouse against the real socket framing without a display, evdev or uinput.
use std::time::{Duration, Instant};

use neuzot_bindings::gesture::Limits;
use neuzot_mouse::right_press::{NativeButton, NativeButton::*, RightPress};
use neuzot_proto::pingdial::{Link, Message, Message::*};

const LIMITS: Option<Limits> = Some(Limits {
    open_px: 47,
    hold_ms: 150,
});

fn connected() -> (RightPress, Link, Instant) {
    let (client, peer) = Link::pair().unwrap();
    let mut mouse = RightPress::default();
    mouse.attach(client);
    (mouse, peer, Instant::now())
}

fn unexpected(event: NativeButton) {
    panic!("unexpected native event {event:?}");
}

fn next(peer: &mut Link) -> Message {
    peer.recv().unwrap().expect("expected a message")
}

fn prepare(mouse: &mut RightPress, peer: &mut Link, now: Instant, id: u64) {
    mouse.begin(now, LIMITS, unexpected);
    assert!(matches!(next(peer), Prepare { id: n, pressed_at_ns } if n == id && pressed_at_ns > 0));
}

fn open(mouse: &mut RightPress, peer: &mut Link, now: Instant) {
    prepare(mouse, peer, now, 1);
    assert_eq!(mouse.motion(now, 47., 0.), None);
    assert!(
        matches!(next(peer), Open { id: 1, dx: 47., dy: 0., recognized_ns } if recognized_ns > 0)
    );
}

fn native_drag(mouse: &mut RightPress, now: Instant, limits: Option<Limits>) {
    let mut events = Vec::new();
    mouse.begin(now, limits, |event| events.push(event));
    assert_eq!(events, [Down]);
    assert_eq!(mouse.motion(now, 100., 0.), None);
    assert_eq!(mouse.release(now), Some(Up));
    assert_eq!(mouse.interrupt(), None);
}

#[test]
fn absent_or_disabled_peer_preserves_native_drag_and_shutdown_release() {
    let mut mouse = RightPress::default();
    let now = Instant::now();
    native_drag(&mut mouse, now, LIMITS);
    let (client, mut peer) = Link::pair().unwrap();
    mouse.attach(client);
    native_drag(&mut mouse, now, None);
    mouse.begin(now, None, |event| assert_eq!(event, Down));
    assert_eq!(mouse.interrupt(), Some(Up));
    assert_eq!(mouse.release(now), None);
    assert_eq!(peer.recv().unwrap(), None);
}

#[test]
fn consecutive_short_clicks_need_no_reply_and_ignore_late_decisions() {
    let (mut mouse, mut peer, now) = connected();
    for id in 1..=2 {
        prepare(&mut mouse, &mut peer, now, id);
        assert_eq!(mouse.release(now), Some(Tap));
        assert_eq!(next(&mut peer), Abort { id });
    }
    for id in [2, 1] {
        peer.send(Native { id }).unwrap();
        peer.send(Selected { id }).unwrap();
    }
    assert_eq!(mouse.poll(now), None);
    assert_eq!(mouse.interrupt(), None);
    assert_eq!(peer.recv().unwrap(), None);
}

#[test]
fn early_refusal_or_disconnect_before_open_pairs_down_with_up_even_after_reconnect() {
    for refusal in [false, true] {
        let (mut mouse, mut peer, now) = connected();
        prepare(&mut mouse, &mut peer, now, 1);
        if refusal {
            peer.send(Native { id: 1 }).unwrap();
        }
        drop(peer);
        assert_eq!(mouse.poll(now), Some(Down));
        assert_eq!(mouse.poll(now), None);
        let (client, mut replacement) = Link::pair().unwrap();
        mouse.attach(client);
        assert_eq!(mouse.motion(now, 80., 0.), None);
        assert_eq!(mouse.release(now), Some(Up));
        assert_eq!(replacement.recv().unwrap(), None);
        prepare(&mut mouse, &mut replacement, now, 1);
        assert_eq!(mouse.release(now), Some(Tap));
    }
}

#[test]
fn failed_open_write_is_safe_to_forward_as_a_drag() {
    let (mut mouse, mut peer, now) = connected();
    prepare(&mut mouse, &mut peer, now, 1);
    drop(peer);
    assert_eq!(mouse.motion(now, 47., 0.), Some(Down));
    assert_eq!(mouse.release(now), Some(Up));
    assert_eq!(mouse.interrupt(), None);
}

#[test]
fn disconnect_after_open_cancels_the_current_input_only() {
    for shown in [false, true] {
        for released in [false, true] {
            let (mut mouse, mut peer, now) = connected();
            open(&mut mouse, &mut peer, now);
            if shown {
                peer.send(Shown { id: 1 }).unwrap();
                assert_eq!(mouse.poll(now), None);
            }
            if released {
                assert_eq!(mouse.release(now), None);
                assert!(matches!(next(&mut peer), Release { id: 1, .. }));
            }
            drop(peer);
            assert_eq!(mouse.poll(now), None);
            assert_eq!(mouse.release(now), None);
            native_drag(&mut mouse, now, LIMITS);
        }
    }
}

#[test]
fn returning_to_center_preserves_the_motion_order_even_with_delayed_hit_testing() {
    let (mut mouse, mut peer, now) = connected();
    mouse.begin(now, LIMITS, unexpected);
    assert_eq!(mouse.motion(now, 47., 0.), None);
    assert_eq!(mouse.motion(now, -47., 0.), None);
    assert_eq!(mouse.release(now), None);
    assert!(matches!(next(&mut peer), Prepare { id: 1, .. }));
    assert!(matches!(
        next(&mut peer),
        Open {
            id: 1,
            dx: 47.,
            dy: 0.,
            ..
        }
    ));
    assert_eq!(
        next(&mut peer),
        Move {
            id: 1,
            dx: 0.,
            dy: 0.
        }
    );
    assert_eq!(
        next(&mut peer),
        Release {
            id: 1,
            before_hold: true
        }
    );
    peer.send(Cancel { id: 1 }).unwrap();
    peer.send(Native { id: 1 }).unwrap();
    peer.send(Selected { id: 1 }).unwrap();
    assert_eq!(mouse.poll(now), None);
    assert_eq!(next(&mut peer), Abort { id: 1 });
    assert_eq!(peer.recv().unwrap(), None);
}

#[test]
fn quick_unselected_release_honors_the_queued_reply_before_the_next_press() {
    let (mut mouse, mut peer, now) = connected();
    mouse.begin(
        now,
        Some(Limits {
            open_px: 1,
            hold_ms: 150,
        }),
        unexpected,
    );
    assert_eq!(mouse.motion(now, 1., 0.), None);
    assert_eq!(mouse.release(now), None);
    assert!(matches!(next(&mut peer), Prepare { id: 1, .. }));
    assert!(matches!(next(&mut peer), Open { id: 1, dx: 1., .. }));
    assert_eq!(
        next(&mut peer),
        Release {
            id: 1,
            before_hold: true
        }
    );
    peer.send(Shown { id: 1 }).unwrap();
    peer.send(Native { id: 1 }).unwrap();
    let mut events = Vec::new();
    mouse.begin(now, LIMITS, |event| events.push(event));
    assert_eq!(events, [Tap]);
    assert_eq!(next(&mut peer), Abort { id: 1 });
    assert!(matches!(next(&mut peer), Prepare { id: 2, .. }));
    assert_eq!(mouse.release(now), Some(Tap));
    assert_eq!(next(&mut peer), Abort { id: 2 });
}

#[test]
fn unanswered_release_is_aborted_before_the_next_press() {
    let (mut mouse, mut peer, now) = connected();
    open(&mut mouse, &mut peer, now);
    assert_eq!(mouse.release(now), None);
    assert!(matches!(next(&mut peer), Release { id: 1, .. }));
    mouse.begin(now, LIMITS, unexpected);
    assert_eq!(next(&mut peer), Abort { id: 1 });
    assert!(matches!(next(&mut peer), Prepare { id: 2, .. }));
    peer.send(Selected { id: 1 }).unwrap();
    peer.send(Native { id: 1 }).unwrap();
    assert_eq!(mouse.poll(now), None);
    assert_eq!(mouse.release(now), Some(Tap));
    assert_eq!(next(&mut peer), Abort { id: 2 });
    assert_eq!(peer.recv().unwrap(), None);
}

#[test]
fn commit_does_not_wait_for_shown_and_never_replays_after_restart() {
    let (mut mouse, mut peer, now) = connected();
    open(&mut mouse, &mut peer, now);
    peer.send(Selected { id: 1 }).unwrap();
    assert_eq!(mouse.poll(now), None);
    assert_eq!(peer.recv().unwrap(), None);
    assert_eq!(mouse.release(now), None);
    assert_eq!(
        next(&mut peer),
        Release {
            id: 1,
            before_hold: true
        }
    );
    peer.send(Selected { id: 1 }).unwrap();
    peer.send(Selected { id: 1 }).unwrap();
    peer.send(Native { id: 1 }).unwrap();
    assert_eq!(mouse.poll(now), None);
    assert_eq!(next(&mut peer), Commit { id: 1 });
    assert_eq!(peer.recv().unwrap(), None);
    drop(peer);
    assert_eq!(mouse.poll(now), None);
    let (client, mut replacement) = Link::pair().unwrap();
    mouse.attach(client);
    assert_eq!(mouse.poll(now), None);
    assert_eq!(replacement.recv().unwrap(), None);
    prepare(&mut mouse, &mut replacement, now, 1);
    assert_eq!(mouse.release(now), Some(Tap));
}

#[test]
fn hold_preserves_pending_motion_and_shown_has_no_hold_timeout() {
    let (mut mouse, mut peer, now) = connected();
    prepare(&mut mouse, &mut peer, now, 1);
    assert_eq!(mouse.motion(now, 0., -35.), None);
    assert_eq!(mouse.motion(now + Duration::from_millis(149), 0., 0.), None);
    assert_eq!(peer.recv().unwrap(), None);
    let hold = now + Duration::from_millis(150);
    assert_eq!(mouse.motion(hold, 0., 0.), None);
    assert!(matches!(
        next(&mut peer),
        Open {
            id: 1,
            dx: 0.,
            dy: -35.,
            ..
        }
    ));
    peer.send(Shown { id: 1 }).unwrap();
    assert_eq!(mouse.poll(hold), None);
    let later = hold + Duration::from_secs(60);
    assert_eq!(mouse.poll(later), None);
    assert_eq!(mouse.release(later), None);
    assert_eq!(
        next(&mut peer),
        Release {
            id: 1,
            before_hold: false
        }
    );
    peer.send(Selected { id: 1 }).unwrap();
    assert_eq!(mouse.poll(later), None);
    assert_eq!(next(&mut peer), Commit { id: 1 });
}

#[test]
fn reply_timeouts_cancel_instead_of_replaying_clicks() {
    for released in [false, true] {
        let (mut mouse, mut peer, now) = connected();
        open(&mut mouse, &mut peer, now);
        if released {
            peer.send(Shown { id: 1 }).unwrap();
            assert_eq!(mouse.poll(now), None);
            assert_eq!(mouse.release(now), None);
            assert!(matches!(next(&mut peer), Release { id: 1, .. }));
            peer.send(Selected { id: 1 }).unwrap();
        }
        let later = now + Duration::from_secs(2);
        assert_eq!(mouse.poll(later), None);
        assert_eq!(next(&mut peer), Abort { id: 1 });
        assert_eq!(mouse.release(later), None);
        native_drag(&mut mouse, later, LIMITS);
    }
}

#[test]
fn saturated_socket_cancels_the_gesture_without_blocking_or_replaying() {
    let (mut mouse, mut peer, now) = connected();
    open(&mut mouse, &mut peer, now);
    // A deliberately stalled reader. More than 10 MiB of frames exceeds the
    // local stream's send buffer. The client must drop the link on WouldBlock.
    for _ in 0..65536 {
        assert_eq!(mouse.motion(now, 1., 0.), None);
    }
    assert_eq!(mouse.release(now), None);
    native_drag(&mut mouse, now, LIMITS);
}
