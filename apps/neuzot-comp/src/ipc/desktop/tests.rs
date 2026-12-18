use std::io::Read;

use neuzot_proto::desktop::OpenWindow;
use smithay::reexports::{calloop::EventLoop, wayland_server::Display};

use super::*;
use crate::layout::LayoutMode;

fn fixture() -> (
    Display<NeuzotCompState>,
    EventLoop<'static, NeuzotCompState>,
    NeuzotCompState,
) {
    let display = Display::new().unwrap();
    let events = EventLoop::try_new().unwrap();
    let state = NeuzotCompState::new(
        display.handle(),
        events.handle(),
        "neuzot-test".into(),
        (800, 600).into(),
        Some(LayoutMode::Tile),
    );
    (display, events, state)
}

fn wayland(state: &mut NeuzotCompState) -> UnixStream {
    let (server, client) = UnixStream::pair().unwrap();
    state.insert_wayland_client(server).unwrap();
    client
}

fn subscribe(state: &mut NeuzotCompState, display: &str) -> UnixStream {
    let (server, client) = UnixStream::pair().unwrap();
    server.set_nonblocking(true).unwrap();
    client.set_nonblocking(true).unwrap();
    state.watch_desktop(display, &server);
    client
}

fn read_frame(client: &mut UnixStream) -> Workspace {
    let mut bytes = [0; 1024];
    let len = client.read(&mut bytes).unwrap();
    assert_eq!(bytes[..len].last(), Some(&b'\n'));
    serde_json::from_slice(&bytes[..len]).unwrap()
}

#[test]
fn new_subscribers_get_one_current_snapshot_then_only_changes() {
    let (_display, mut events, mut state) = fixture();
    let _wayland = wayland(&mut state);
    let mut first = subscribe(&mut state, "neuzot-test");
    state.finish_client_dispatch();
    assert_eq!(
        read_frame(&mut first),
        Workspace {
            workspace: 1,
            layout: "tile".into(),
            clients: vec![],
        }
    );
    state.switch_workspace(4);
    state.switch_workspace(8);
    state.set_layout(LayoutMode::Scroller);
    let mut second = subscribe(&mut state, "neuzot-test");
    state.finish_client_dispatch();
    let current = read_frame(&mut first);
    assert_eq!(current.workspace, 9);
    assert_eq!(current.layout, "scroller");
    assert_eq!(read_frame(&mut second), current);
    state.retile();
    state.finish_client_dispatch();
    state.finish_client_dispatch();
    assert_eq!(
        first.read(&mut [0]).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    drop(first);
    events.dispatch(Duration::ZERO, &mut state).unwrap();
    for _ in 0..=MAX_WATCHERS {
        let mut temporary = subscribe(&mut state, "neuzot-test");
        state.finish_client_dispatch();
        assert_eq!(read_frame(&mut temporary), current);
        drop(temporary);
        events.dispatch(Duration::ZERO, &mut state).unwrap();
    }
    state.switch_workspace(5);
    state.finish_client_dispatch();
    assert_eq!(read_frame(&mut second).workspace, 6);
    state.locked = true;
    state.finish_client_dispatch();
    assert_eq!(second.read(&mut [0]).unwrap(), 0);
}

#[test]
fn unauthorized_or_expired_connections_receive_no_window_data() {
    let (mut display, _events, mut state) = fixture();
    let mut outsider = subscribe(&mut state, "neuzot-test");
    let first = wayland(&mut state);
    let second = wayland(&mut state);
    let mut other_display = subscribe(&mut state, "neuzot-other");
    let mut valid = subscribe(&mut state, "neuzot-test");
    state.finish_client_dispatch();
    assert_eq!(outsider.read(&mut [0]).unwrap(), 0);
    assert_eq!(other_display.read(&mut [0]).unwrap(), 0);
    assert_eq!(read_frame(&mut valid).workspace, 1);

    drop(first);
    display.dispatch_clients(&mut state).unwrap();
    state.switch_workspace(1);
    state.finish_client_dispatch();
    assert_eq!(read_frame(&mut valid).workspace, 2);
    drop(second);
    display.dispatch_clients(&mut state).unwrap();
    // Even a new connection from the same PID cannot revive the old socket.
    let _replacement = wayland(&mut state);
    let mut fresh = subscribe(&mut state, "neuzot-test");
    state.switch_workspace(2);
    state.finish_client_dispatch();
    assert_eq!(valid.read(&mut [0]).unwrap(), 0);
    assert_eq!(read_frame(&mut fresh).workspace, 3);
}

#[test]
fn a_matching_display_and_uid_do_not_authorize_another_pid() {
    use smithay::reexports::rustix::process::Pid;

    let (_display, _events, mut state) = fixture();
    let connection = wayland(&mut state);
    let mut peer = socket_peercred(&connection).unwrap();
    let lease = state.desktop.clients.remove(&peer).unwrap();
    peer.pid = Pid::from_raw(peer.pid.as_raw_pid() + 1).unwrap();
    state.desktop.clients.insert(peer, lease);
    state.desktop.publish(&Workspace {
        workspace: 1,
        layout: "tile".into(),
        clients: vec![OpenWindow {
            title: "private".into(),
            ..Default::default()
        }],
    });
    let mut outsider = subscribe(&mut state, "neuzot-test");
    state.finish_client_dispatch();
    assert_eq!(outsider.read(&mut [0]).unwrap(), 0);
}

#[test]
fn a_partial_frame_finishes_before_the_latest_one_and_a_stall_expires() {
    let mut out = Output::default();
    let first = Arc::new(b"123\n".to_vec());
    let next = Arc::new(b"456\n".to_vec());
    let latest = Arc::new(b"789\n".to_vec());
    let mut prefix = [0; 2];
    assert!(out.advance(&first, &mut prefix[..]));
    let mut bytes = prefix.to_vec();
    assert!(out.advance(&next, &mut bytes));
    assert!(out.advance(&latest, &mut bytes));
    assert_eq!(bytes, b"123\n789\n");
    assert!(out.sent(&latest));

    struct Blocked;
    impl Write for Blocked {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::WouldBlock.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    assert!(out.advance(&next, Blocked));
    out.blocked_since = Some(Instant::now() - Duration::from_secs(6));
    assert!(!out.advance(&first, Blocked));
}

#[test]
fn frame_limit_counts_escaped_titles_and_the_newline() {
    let mut desktop = Desktop::default();
    let mut view = Workspace {
        workspace: 1,
        layout: "tile".into(),
        clients: vec![OpenWindow {
            title: "line\ntwo".into(),
            ..Default::default()
        }],
    };
    desktop.publish(&view);
    let frame = desktop.latest.as_ref().unwrap();
    assert_eq!(frame.iter().filter(|&&b| b == b'\n').count(), 1);
    assert_eq!(serde_json::from_slice::<Workspace>(frame).unwrap(), view);
    view.clients[0]
        .title
        .push_str(&"x".repeat(MAX_FRAME - frame.len()));
    desktop.publish(&view);
    assert_eq!(desktop.latest.as_ref().unwrap().len(), MAX_FRAME);
    view.clients[0].title.push('x');
    desktop.publish(&view);
    assert!(desktop.latest.is_none());
}
