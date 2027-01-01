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

struct InputProbe(std::sync::mpsc::Sender<String>);

#[zbus::interface(name = "org.neuzot.View1")]
impl InputProbe {
    fn open(&self, payload: &str) -> String {
        self.0.send(serde_json::from_str::<Open>(payload).unwrap().query).unwrap();
        // Stop at Open. The probe deliberately returns no usable frame.
        String::new()
    }
}

#[test]
fn user_view_input_requires_live_consent() {
    use neuzot_view_host_core::{Host, Update, discover};
    use std::{fs, sync::mpsc, time::Duration};

    if !crate::in_temp_home("protocol::user_view_input_requires_live_consent", true) { return; }
    let data = include_bytes!("../../Shared/ViewProvider/examples/org.example.Notes.json");
    let notes: Manifest = serde_json::from_slice(data).unwrap();
    let (probe, inputs) = mpsc::channel();
    let _service = zbus::blocking::connection::Builder::session().unwrap()
        .name(notes.bus.as_str()).unwrap()
        .serve_at(neuzot_proto::view::PATH, InputProbe(probe)).unwrap()
        .build().unwrap();
    let (tx, rx) = mpsc::channel();
    let mut host = Host::new(DRAWER, move |u| tx.send(u).is_ok());
    let mut submit = |query: &str| {
        assert!(host.refresh(&notes, query));
        assert!(matches!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), Update::Error(_)));
        host.received();
    };
    let file = ".local/share/neuzot/views/org.example.Notes.json";
    let policy = ".config/neuzot/views.json";
    fs::create_dir_all(".local/share/neuzot/views").unwrap();
    fs::create_dir_all(".config/neuzot").unwrap();
    fs::write(file, data).unwrap();
    assert!(!discover(DRAWER).contains(&notes));
    submit("blocked");
    assert!(inputs.try_recv().is_err());

    let grant = r#"[{"bus":"org.example.Notes","name":"notes","private":false}]"#;
    fs::write(policy, grant).unwrap();
    assert!(discover(DRAWER).contains(&notes));
    assert!(inputs.try_recv().is_err());
    submit("allowed");
    assert_eq!(inputs.try_recv().unwrap(), "allowed");

    fs::remove_file(policy).unwrap();
    submit("revoked");
    fs::write(policy, grant).unwrap();
    fs::remove_file(file).unwrap();
    assert!(!discover(DRAWER).contains(&notes));
    submit("unregistered");
    assert!(inputs.try_recv().is_err());
}
