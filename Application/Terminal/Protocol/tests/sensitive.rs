use neuzot_terminal_protocol::{
    Action, Event, Frame, Request, address, decode, encode, view::TermSnapshot,
};
use std::os::linux::net::SocketAddrExt;

#[test]
fn positional_wire_format_uses_v2_socket() {
    let socket = address().unwrap();
    assert!(
        socket
            .as_abstract_name()
            .unwrap()
            .starts_with(b"neuzot-terminal-v2-")
    );
}

#[test]
fn frame_sensitivity_reaches_the_snapshot() {
    assert!(!Frame::default().sensitive);
    assert!(!TermSnapshot::default().sensitive);
    for sensitive in [false, true] {
        let frame = Frame {
            sensitive,
            selected: 17,
            cols: 80,
            ..Frame::default()
        };
        let packet = encode(&Event::Output(9, frame)).unwrap();
        let Event::Output(9, frame) = decode(&packet[4..]).unwrap() else {
            panic!("expected output on the same epoch");
        };
        assert_eq!(frame.sensitive, sensitive);
        let snapshot = TermSnapshot::from(frame);
        assert_eq!(snapshot.sensitive, sensitive);
        assert_eq!((snapshot.active_session, snapshot.cols), (17, 80));
    }
}

#[test]
fn probe_and_reply_preserve_epoch_and_nonce() {
    let request = Request {
        epoch: 13,
        id: 4,
        cols: 80,
        rows: 24,
        action: Action::Probe(u64::MAX),
    };
    let packet = encode(&request).unwrap();
    let request: Request = decode(&packet[4..]).unwrap();
    assert_eq!((request.epoch, request.id), (13, 4));
    assert!(matches!(request.action, Action::Probe(u64::MAX)));

    for sensitive in [false, true] {
        let packet = encode(&Event::Sensitive(13, u64::MAX, sensitive)).unwrap();
        assert!(matches!(decode(&packet[4..]).unwrap(),
            Event::Sensitive(13, u64::MAX, value) if value == sensitive));
    }
}
