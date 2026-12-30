//! Exercise the Explorer binary on a private, activation-free bus.
use neuzot_explorer::apps::AppMetadata;
use neuzot_explorer_protocol::{
    BUS, CATALOG_IFACE, CATALOG_PATH, CATALOG_VERSION, LAUNCH, SNAPSHOT,
};
use std::{
    fs,
    io::{BufRead, BufReader},
    os::unix::fs::symlink,
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};
use tokio::time::{sleep, timeout};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn private_bus(root: &Path) -> Result<(Process, Process, zbus::Connection)> {
    let address = format!("unix:path={}/bus", root.display());
    fs::write(
        root.join("bus.conf"),
        format!(
            r#"<busconfig>
        <type>session</type><listen>{address}</listen>
        <policy context="default">
            <allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/>
        </policy></busconfig>"#
        ),
    )?;
    let mut daemon = Process(
        Command::new("/usr/bin/dbus-daemon")
            .env_clear()
            .current_dir(root)
            .args(["--nofork", "--config-file=bus.conf", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()?,
    );
    let mut ready = String::new();
    BufReader::new(daemon.0.stdout.take().unwrap()).read_line(&mut ready)?;
    assert_eq!(ready.trim_end().split(',').next(), Some(address.as_str()));
    let bus = zbus::connection::Builder::address(address.as_str())?
        .method_timeout(Duration::from_secs(5))
        .build()
        .await?;
    let service = Process(
        Command::new(env!("CARGO_BIN_EXE_neuzot-explorer"))
            .env_clear()
            .current_dir(root)
            .env("PATH", root)
            .env("HOME", root)
            .env("XDG_DATA_HOME", root.join("data"))
            .env("XDG_DATA_DIRS", root.join("system"))
            .env("XDG_RUNTIME_DIR", root)
            .env("DBUS_SESSION_BUS_ADDRESS", &address)
            .spawn()?,
    );
    timeout(
        Duration::from_secs(5),
        neuzot_bus::wait_for_owner(&bus, BUS),
    )
    .await??;
    Ok((daemon, service, bus))
}

fn assert_rejected(reply: zbus::Result<zbus::Message>, reason: &str) {
    let Err(zbus::Error::MethodError(name, ..)) = reply else {
        panic!("expected {reason}, got {reply:?}");
    };
    assert_eq!(
        name.as_str(),
        format!("org.freedesktop.DBus.Error.{reason}")
    );
}

#[tokio::test]
async fn catalog_only_exports_metadata_and_launches_current_ids() -> Result<()> {
    let home = tempfile::tempdir_in("/tmp")?;
    let root = home.path();
    let apps = root.join("data/applications");
    fs::create_dir_all(&apps)?;
    fs::create_dir(root.join("system"))?;
    let entry = apps.join("nz-catalog-fixture.desktop");
    fs::write(
        &entry,
        "[Desktop Entry]\nName=Fixture\nName[ko]=시험\nIcon=fixture\n\
        StartupWMClass=FixtureWindow\nExec=/usr/bin/env TOKEN=\"part private-canary\" /usr/bin/touch private-argument\n",
    )?;
    // A mistaken desktop-file fallback would successfully spawn this fake gio.
    symlink("/usr/bin/true", root.join("gio"))?;

    let (_daemon, _service, bus) = private_bus(root).await?;
    let proxy = zbus::Proxy::new(&bus, BUS, CATALOG_PATH, CATALOG_IFACE).await?;
    let id = "nz-catalog-fixture";
    // Files2 and View1 remain separate, reachable owners of their original paths.
    use neuzot_explorer_protocol::{FILES_IFACE, FILES_PATH, FILES_VERSION, OPEN_FILES};
    use neuzot_proto::view::{INTERFACE, PATH};
    let files = zbus::Proxy::new(&bus, BUS, FILES_PATH, FILES_IFACE).await?;
    let channel: zbus::zvariant::OwnedFd = files.call(OPEN_FILES, &(FILES_VERSION,)).await?;
    drop(channel);
    let view = zbus::Proxy::new(&bus, BUS, PATH, INTERFACE).await?;
    let open = r#"{"major":1,"minor":0,"name":"explorer","slot":"drawer","query":"Fixture"}"#;
    let page: String = view.call("Open", &(open,)).await?;
    let page: serde_json::Value = serde_json::from_str(&page)?;
    let frame = &page["frame"];
    assert!(
        frame["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == id)
    );
    let close = serde_json::json!({"view":frame["view"],"known":frame["rev"]});
    let _: String = view.call("Close", &(close.to_string(),)).await?;

    let invalid = CATALOG_VERSION + 1;
    assert_rejected(
        proxy.call_method(SNAPSHOT, &(invalid,)).await,
        "NotSupported",
    );
    let reply = proxy.call_method(SNAPSHOT, &(CATALOG_VERSION,)).await?;
    let body = reply.body();
    assert_eq!(body.signature().to_string(), "a(ssssssb)");
    let raw = String::from_utf8_lossy(body.data().bytes());
    for private in [
        "private-canary",
        "private-argument",
        "/usr/bin/",
        root.to_str().unwrap(),
    ] {
        assert!(!raw.contains(private));
    }
    let snapshot: Vec<AppMetadata> = body.deserialize()?;
    let app = snapshot
        .iter()
        .find(|app| app.id == id)
        .expect("missing valid fixture");
    assert_eq!(app.name, "Fixture");
    assert_eq!(app.local_name, "시험");
    assert_eq!(app.icon, "fixture");
    assert_eq!(app.startup_wm_class, "FixtureWindow");
    assert_eq!(app.exec_bin, "touch");
    assert!(app.launchable);
    let missing = root.file_name().unwrap().to_str().unwrap();
    assert!(!snapshot.iter().any(|app| app.id == missing));
    assert_rejected(
        proxy.call_method(LAUNCH, &(invalid, id)).await,
        "NotSupported",
    );
    assert_rejected(
        proxy.call_method(LAUNCH, &(CATALOG_VERSION, missing)).await,
        "InvalidArgs",
    );

    let launch = (CATALOG_VERSION, id);
    proxy.call::<_, _, ()>(LAUNCH, &launch).await?;
    timeout(Duration::from_secs(5), async {
        while !root.join("private-argument").exists() {
            sleep(Duration::from_millis(20)).await;
        }
        // Replace the entry without changing its ID. An old snapshot must
        // neither authorize stale argv nor allow the desktop-file fallback.
        let replacement = apps.join("new-entry");
        fs::write(
            &replacement,
            "[Desktop Entry]\nName=Malformed\nExec=broken \"unterminated\n",
        )?;
        fs::rename(replacement, entry)?;
        loop {
            let next: Vec<AppMetadata> = proxy.call(SNAPSHOT, &(CATALOG_VERSION,)).await?;
            if let Some(updated) = next
                .iter()
                .find(|app| app.id == id && app.name == "Malformed")
            {
                assert!(!updated.launchable);
                assert!(updated.exec_bin.is_empty());
                break;
            }
            sleep(Duration::from_millis(50)).await;
        }
        Result::Ok(())
    })
    .await??;
    assert_rejected(proxy.call_method(LAUNCH, &launch).await, "InvalidArgs");
    Ok(())
}
