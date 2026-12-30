use neuzot_proto::{
    framing::{recv, send},
    transport::sealed,
    view::{DRAWER, MAX_COMMAND, MAX_QUERY, Manifest, Open},
};
use std::io::ErrorKind;

#[test]
fn view_revisions_do_not_downgrade_private_requests() {
    let public: Manifest = serde_json::from_value(serde_json::json!({
        "bus": "org.neuzot.Example", "name": "example", "title": "보기",
        "slots": [DRAWER], "major": 1, "minor": 0
    })).unwrap();
    let private = Manifest { private: true, minor: 1, ..public.clone() };
    let legacy = public.open(DRAWER, String::new()).unwrap();
    assert_eq!((legacy.major, legacy.minor), (1, 0));
    assert!(public.accepts(&legacy));
    assert!(!private.accepts(&legacy));
    assert!(!public.same_view(&private));

    let query = "가".repeat(MAX_QUERY / 3) + &"a".repeat(MAX_QUERY % 3);
    let request = private.open(DRAWER, query.clone()).unwrap();
    let json = serde_json::to_string(&request).unwrap();
    let fd = sealed::encode(&json, MAX_COMMAND).unwrap();
    let wire = sealed::decode(fd, MAX_COMMAND).unwrap();
    let mut request: Open = serde_json::from_str(&wire).unwrap();
    assert_eq!((request.major, request.minor), (1, 1));
    assert_eq!(request.query, query);
    assert!(private.accepts(&request));
    assert!(!public.accepts(&request));
    request.query.push('x');
    assert!(!private.accepts(&request));
    assert!(private.open(DRAWER, request.query).is_none());
    for (major, minor, private) in [(1, 0, true), (1, 1, false), (1, 2, true), (2, 0, false)] {
        let invalid = Manifest { major, minor, private, ..public.clone() };
        assert!(!invalid.supports(DRAWER));
    }
}

#[test]
fn framing_counts_json_bytes_and_rejects_bad_headers_and_bodies() {
    let mut bytes = Vec::new();
    send(&mut bytes, &"한", 5).unwrap();
    assert_eq!(&bytes[..4], &5u32.to_be_bytes());
    assert_eq!(recv::<String>(&mut bytes.as_slice(), 5).unwrap(), "한");
    let mut rejected = Vec::new();
    assert_eq!(send(&mut rejected, &"한", 4).unwrap_err().kind(), ErrorKind::InvalidData);
    assert!(rejected.is_empty());

    for invalid in [0u32, 6, u32::MAX] {
        let header = invalid.to_be_bytes();
        let err = recv::<serde_json::Value>(&mut header.as_slice(), 5).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidData);
    }
    for (mut input, kind) in [
        (&b"\0\0\0\x01{"[..], ErrorKind::InvalidData),
        (&b"\0\0\0\x03{}0"[..], ErrorKind::InvalidData),
        (&b"\0\0\0\x02{"[..], ErrorKind::UnexpectedEof),
    ] {
        assert_eq!(recv::<serde_json::Value>(&mut input, 5).unwrap_err().kind(), kind);
    }
}
