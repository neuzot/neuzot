//! Exercise the real daemon over a private bus. Never inherit a user bus or home.
use neuzot_proto::{BUS_CLIPBOARD, IFACE_CLIPBOARD, PATH_CLIPBOARD};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read},
    os::{fd::OwnedFd, unix::fs::DirBuilderExt},
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use zbus::{
    blocking::{Proxy, connection::Builder},
    zvariant::OwnedFd as BusFd,
};

struct PrivateBus {
    root: PathBuf,
    children: Vec<Child>,
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        for child in self.children.iter_mut().rev() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn a_late_commit_from_one_dbus_client_cannot_replace_another_clients_selection() {
    let root = std::env::temp_dir().join(format!("nz-clipboard-ipc-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    let mut sandbox = PrivateBus {
        root: root.clone(),
        children: Vec::new(),
    };
    sandbox.children.push(
        Command::new("dbus-daemon")
            .env_clear()
            .args(["--session", "--nofork", "--nopidfile", "--print-address=1"])
            .arg(format!("--address=unix:path={}/bus", root.display()))
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut address = String::new();
    BufReader::new(sandbox.children[0].stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    assert!(address.starts_with(&format!("unix:path={}/bus", root.display())));
    let address = address.trim();
    sandbox.children.push(
        Command::new(env!("CARGO_BIN_EXE_neuzot-store"))
            .arg("serve")
            .env_clear()
            .env("HOME", &root)
            .env("XDG_STATE_HOME", &root)
            .env("XDG_RUNTIME_DIR", &root)
            .env("DBUS_SESSION_BUS_ADDRESS", address)
            .current_dir(&root)
            .spawn()
            .unwrap(),
    );
    let connect = || {
        Builder::address(address)
            .unwrap()
            .method_timeout(Duration::from_secs(3))
            .build()
            .unwrap()
    };
    let a = connect();
    let b = connect();
    let adapter = Proxy::new(&a, BUS_CLIPBOARD, PATH_CLIPBOARD, IFACE_CLIPBOARD).unwrap();
    let other = Proxy::new(&b, BUS_CLIPBOARD, PATH_CLIPBOARD, IFACE_CLIPBOARD).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    let (token, registered): (String, u64) = loop {
        match adapter.call("RegisterSessionWithRevision", &()) {
            Ok(id) => break id,
            Err(e) if Instant::now() >= until => panic!("private broker: {e}"),
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    let payload = |bytes: &[u8]| {
        let path = root.join("payload");
        fs::write(&path, bytes).unwrap();
        let file = File::open(&path).unwrap();
        fs::remove_file(path).unwrap();
        BusFd::from(OwnedFd::from(file))
    };
    let mime = "text/plain";
    let commit = |client: &Proxy<'_>, base: u64, data: &[u8]| {
        client.call::<_, _, u64>(
            "CommitCurrent",
            &(
                token.as_str(),
                base,
                vec![(mime, data.len() as u64, payload(data))],
            ),
        )
    };
    assert_eq!(registered, 0);
    assert_eq!(commit(&adapter, registered, b"A").unwrap(), 1);
    let (second, before): (String, u64) = other.call("RegisterSessionWithRevision", &()).unwrap();
    assert_eq!(before, 1);
    let legacy: String = other.call("RegisterSession", &()).unwrap();
    let (base, origin, _): (u64, String, Vec<(String, u64)>) =
        adapter.call("GetSnapshot", &(token.as_str(),)).unwrap();
    assert_eq!(origin, token);
    assert!(
        commit(&other, base, b"spoof")
            .unwrap_err()
            .to_string()
            .contains("InvalidSession")
    );
    // A separate connection selects C while the adapter is still collecting B.
    let rev: u64 = other
        .call("SetCurrent", &(vec![(mime, payload(b"C"))],))
        .unwrap();
    assert_eq!(rev, base + 1);
    let (fresh, _, _): (u64, String, Vec<(String, u64)>) =
        other.call("GetSnapshot", &(second.as_str(),)).unwrap();
    assert_eq!((before, fresh), (1, 2));
    assert!(
        other
            .call::<_, _, u64>("ClearFromSession", &(legacy.as_str(),))
            .unwrap_err()
            .to_string()
            .contains("StaleRevision")
    );
    for result in [
        adapter.call::<_, _, u64>(
            "ImportCurrent",
            &(token.as_str(), vec![(mime, payload(b"B"))]),
        ),
        adapter.call::<_, _, u64>("ClearFromSession", &(token.as_str(),)),
    ] {
        assert!(result.unwrap_err().to_string().contains("StaleRevision"));
    }
    assert!(
        commit(&adapter, base, b"B")
            .unwrap_err()
            .to_string()
            .contains("StaleRevision")
    );
    let (after, owner, _): (u64, String, Vec<(String, u64)>) =
        adapter.call("GetSnapshot", &(token.as_str(),)).unwrap();
    assert_eq!(after, rev);
    assert_eq!(owner, "");
    let fd: BusFd = other.call("ReadCurrent", &(after, mime)).unwrap();
    let mut bytes = Vec::new();
    File::from(OwnedFd::from(fd))
        .read_to_end(&mut bytes)
        .unwrap();
    assert_eq!(bytes, b"C");
    let repeated: u64 = other
        .call("SetCurrent", &(vec![(mime, payload(b"C"))],))
        .unwrap();
    assert_eq!(repeated, after + 1);
    assert!(
        commit(&adapter, after, b"late")
            .unwrap_err()
            .to_string()
            .contains("StaleRevision")
    );
    let (current, _): (u64, Vec<(String, u64)>) = other.call("GetCurrent", &()).unwrap();
    assert_eq!(current, repeated);
    adapter
        .call::<_, _, ()>("UnregisterSession", &(token.as_str(),))
        .unwrap();
    assert!(
        commit(&adapter, after, b"old")
            .unwrap_err()
            .to_string()
            .contains("InvalidSession")
    );
}
