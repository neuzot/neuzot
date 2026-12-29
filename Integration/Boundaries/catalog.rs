//! Public host adapter on a private bus with no activation paths.
use neuzot_explorer_core::apps::{
    AppMetadata,
    host::{Catalog, SenderIdentity},
};
use neuzot_explorer_protocol::{BUS, CATALOG_PATH, CATALOG_VERSION};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use std::{fs, path::PathBuf, sync::mpsc, time::Duration};
use zbus::{
    blocking::{connection::Builder, fdo::DBusProxy},
    fdo,
    message::Header,
};

const WAIT: Duration = Duration::from_secs(5);
const LOCAL: &str = "nz.local.fixture";

fn local_entry() -> PathBuf {
    let dir = PathBuf::from(".local/share/applications");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{LOCAL}.desktop"));
    fs::write(
        &path,
        "[Desktop Entry]\nName=Local\nExec=/usr/bin/touch launched\n",
    )
    .unwrap();
    path
}

struct Owner(mpsc::Sender<(String, Option<String>)>);

#[zbus::interface(name = "org.neuzot.Explorer.Catalog1")]
impl Owner {
    fn snapshot(&self, version: u32, #[zbus(header)] header: Header<'_>) -> Vec<AppMetadata> {
        assert_eq!(version, CATALOG_VERSION);
        self.0
            .send((header.sender().unwrap().to_string(), None))
            .unwrap();
        vec![AppMetadata {
            id: "nz.Remote".into(),
            name: "Remote".into(),
            icon: "fixture".into(),
            launchable: true,
            ..Default::default()
        }]
    }

    fn launch(
        &self,
        version: u32,
        id: &str,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        assert_eq!(version, CATALOG_VERSION);
        self.0
            .send((header.sender().unwrap().to_string(), Some(id.to_owned())))
            .unwrap();
        if id == LOCAL {
            return Err(fdo::Error::ServiceUnknown("owner refusal".into()));
        }
        Ok(())
    }
}

#[test]
fn snapshot_and_notification_are_one_shot_and_do_not_read_desktop_entries() {
    if !crate::in_temp_home(
        "catalog::snapshot_and_notification_are_one_shot_and_do_not_read_desktop_entries",
        true,
    ) {
        return;
    }
    let path = local_entry();
    let reads = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK).unwrap();
    inotify::add_watch(&reads, &path, WatchFlags::OPEN).unwrap();
    let (calls, events) = mpsc::channel();
    let owner = Builder::session()
        .unwrap()
        .serve_at(CATALOG_PATH, Owner(calls))
        .unwrap()
        .name(BUS)
        .unwrap()
        .build()
        .unwrap();
    let daemon = DBusProxy::new(&owner).unwrap();
    let check_call = |target: Option<&str>| {
        let (peer, actual) = events.recv_timeout(WAIT).unwrap();
        assert_eq!(actual.as_deref(), target);
        let deadline = std::time::Instant::now() + WAIT;
        while daemon
            .name_has_owner(peer.as_str().try_into().unwrap())
            .unwrap()
        {
            assert!(
                std::time::Instant::now() < deadline,
                "catalog connection still open"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let (tx, rx) = mpsc::channel();
    Catalog::watch(move |apps| tx.send(apps).is_ok());
    let snapshot = rx.recv_timeout(WAIT).unwrap();
    assert!(snapshot.window_app(LOCAL).is_none());
    assert_eq!(snapshot.window_app("nz.Remote").unwrap().icon(), "fixture");
    check_call(None);

    snapshot
        .notification(SenderIdentity::new("nz.Remote.desktop", ""))
        .unwrap()
        .launcher()
        .unwrap()
        .start()
        .unwrap();
    check_call(Some("nz.Remote"));

    // After the directory change, the host requests a fresh snapshot only.
    fs::write(
        path.with_file_name("another.desktop"),
        "[Desktop Entry]\nName=Another\nExec=false\n",
    )
    .unwrap();
    rx.recv_timeout(WAIT).unwrap();
    check_call(None);
    assert_eq!(
        rustix::io::read(&reads, &mut [0u8; 512][..]),
        Err(rustix::io::Errno::AGAIN)
    );
}

#[test]
fn missing_service_allows_local_launch_but_an_owner_refusal_does_not() {
    if !crate::in_temp_home(
        "catalog::missing_service_allows_local_launch_but_an_owner_refusal_does_not",
        true,
    ) {
        return;
    }
    local_entry();
    let snapshot = Catalog::load().unwrap();
    let local = || {
        snapshot
            .notification(SenderIdentity::new(LOCAL, ""))
            .unwrap()
            .launcher()
            .unwrap()
    };
    let (calls, events) = mpsc::channel();
    let owner = Builder::session()
        .unwrap()
        .serve_at(CATALOG_PATH, Owner(calls))
        .unwrap()
        .name(BUS)
        .unwrap()
        .build()
        .unwrap();
    assert!(local().start().is_err());
    assert_eq!(events.recv_timeout(WAIT).unwrap().1.as_deref(), Some(LOCAL));
    assert!(!std::path::Path::new("launched").exists());
    owner.release_name(BUS).unwrap();
    local().start().unwrap();
    let deadline = std::time::Instant::now() + WAIT;
    while !std::path::Path::new("launched").exists() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
}

struct Retiring(bool);

#[zbus::interface(name = "org.neuzot.Explorer.Catalog1")]
impl Retiring {
    fn snapshot(&mut self, _version: u32) -> fdo::Result<Vec<AppMetadata>> {
        if std::mem::take(&mut self.0) {
            return Err(fdo::Error::Disconnected("retired".into()));
        }
        Ok(vec![AppMetadata {
            id: "recovered".into(),
            ..Default::default()
        }])
    }
}

#[test]
fn initial_snapshot_recovers_from_idle_shutdown_without_a_directory_change() {
    if !crate::in_temp_home(
        "catalog::initial_snapshot_recovers_from_idle_shutdown_without_a_directory_change",
        true,
    ) {
        return;
    }
    let _owner = Builder::session()
        .unwrap()
        .serve_at(CATALOG_PATH, Retiring(true))
        .unwrap()
        .name(BUS)
        .unwrap()
        .build()
        .unwrap();
    let (tx, rx) = mpsc::channel();
    Catalog::watch(move |snapshot| {
        tx.send(snapshot).unwrap();
        false
    });
    assert!(
        rx.recv_timeout(WAIT)
            .unwrap()
            .window_app("recovered")
            .is_some()
    );
}
