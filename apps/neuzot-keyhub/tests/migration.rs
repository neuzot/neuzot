//! Interoperate with the packaged oo7 daemon on throwaway data only.
use std::{
    env, fs,
    io::{Read, Write},
    os::unix::{fs::OpenOptionsExt, net::UnixStream},
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use zbus::{
    blocking::{Proxy, connection::Builder, fdo::DBusProxy},
    zvariant::OwnedObjectPath,
};

const OO7: &str = "/usr/libexec/oo7-daemon";
const BIN: &str = env!("CARGO_BIN_EXE_neuzot-keyhub");
const BUS: &str = "org.freedesktop.secrets";
const SERVICE: &str = "org.freedesktop.Secret.Service";
const ROOT: &str = "/org/freedesktop/secrets";

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn credential(path: &Path, value: &[u8]) {
    fs::File::options()
        .mode(0o600)
        .create_new(true)
        .write(true)
        .open(path)
        .unwrap()
        .write_all(value)
        .unwrap();
}

#[test]
fn encrypted_oo7_copy() {
    if env::var_os("KEYHUB_MIGRATION_FIXTURE").is_some() {
        assert!(env::current_dir().unwrap().starts_with(env::temp_dir()));
        assert!(Path::new("migration-only").is_file());
        return private_migration();
    }
    if !Path::new(OO7).is_file() {
        eprintln!("SKIP oo7-daemon is not installed");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    fs::write(home.join("migration-only"), b"").unwrap();
    credential(
        &home.join("oo7.keyring-encryption-password"),
        b"synthetic-oo7-password",
    );
    credential(
        &home.join("neuzot-keyhub.password"),
        b"synthetic-keyhub-password",
    );
    let status = Command::new("/usr/bin/dbus-run-session")
        .arg("--")
        .arg(env::current_exe().unwrap())
        .args(["--exact", "encrypted_oo7_copy", "--nocapture"])
        .env_clear()
        .current_dir(home)
        .env("KEYHUB_MIGRATION_FIXTURE", "1")
        .env("HOME", home)
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("CREDENTIALS_DIRECTORY", home)
        .env("XDG_RUNTIME_DIR", home)
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "C.UTF-8")
        .status()
        .unwrap();
    assert!(status.success());
}

fn manager(args: &[&str], input: &[u8], success: bool) -> Vec<u8> {
    let mut child = Command::new("timeout")
        .arg("12")
        .arg(BIN)
        .args(args)
        .env_remove("CREDENTIALS_DIRECTORY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let out = child.wait_with_output().unwrap();
    assert_ne!(out.status.code(), Some(124), "manager timed out");
    assert_eq!(
        out.status.success(),
        success,
        "command {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    if !input.is_empty() {
        for stream in [&out.stdout, &out.stderr] {
            assert!(!stream.windows(input.len()).any(|w| w == input));
        }
    }
    out.stdout
}

const PRIVATE_PASSWORD: &[u8] = b"lab-fixture";
const PERSONAL: &str = "data/neuzot/keyhub-personal/vault";

fn private_migration() {
    let conn = Builder::session()
        .unwrap()
        .method_timeout(Duration::from_secs(4))
        .build()
        .unwrap();
    let bus = DBusProxy::new(&conn).unwrap();
    let mut daemon = Process(
        Command::new(OO7)
            .stderr(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        assert!(daemon.0.try_wait().unwrap().is_none(), "oo7 exited");
        if let Ok(pid) = bus.get_connection_unix_process_id(BUS.try_into().unwrap())
            && pid == daemon.0.id()
        {
            break;
        }
        assert!(Instant::now() < deadline, "oo7 did not start");
        thread::sleep(Duration::from_millis(30));
    }
    let private_bus = neuzot_shell_common::keyhub::credentials::PERSONAL_BUS;
    assert!(!bus.name_has_owner(private_bus.try_into().unwrap()).unwrap());
    assert!(!Path::new(PERSONAL).exists());
    let status = manager(&["vault", "status"], b"", true);
    assert!(String::from_utf8(status).unwrap().contains("unconfigured"));
    assert!(!bus.name_has_owner(private_bus.try_into().unwrap()).unwrap());
    assert!(!Path::new(PERSONAL).exists());
    for invalid in ["", "한글암호", "bad password"] {
        manager(&["vault", "create", "--stdin"], invalid.as_bytes(), false);
        assert!(!Path::new(PERSONAL).exists());
    }
    manager(&["vault", "create", "--stdin"], PRIVATE_PASSWORD, true);
    let private_pid = bus
        .get_connection_unix_process_id(private_bus.try_into().unwrap())
        .unwrap();
    let personal = |args: &[&str], input: &[u8]| manager(args, input, true);
    let check_personal = || {
        let status = personal(&["api", "status"], b"");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&status).unwrap(),
            serde_json::json!({"locked":false,"configured":["codex"]})
        );
        assert_eq!(
            bus.get_connection_unix_process_id(private_bus.try_into().unwrap())
                .unwrap(),
            private_pid
        );
    };
    personal(&["api", "set", "codex", "--stdin"], b"mock-codex-private");
    let add = ["api", "personal", "add", "password", "--stdin"];
    let input = "개인 메일\naccount-fixture\nexample.invalid\n  fixture password  ".as_bytes();
    personal(&add, input);
    manager(&add, input, false);
    let edit = |target: &str, retention: &str, ok: bool| {
        manager(
            &[
                "api",
                "personal",
                "edit",
                target,
                "--stdin",
                "--keep-days",
                retention,
            ],
            b"new-private-fixture-password",
            ok,
        );
    };
    edit("1:1", "7", true);
    let changed = fs::read(PERSONAL).unwrap();
    edit("1:1", "0", false);
    edit("1:2", "366", false);
    assert_eq!(fs::read(PERSONAL).unwrap(), changed);
    manager(&["vault", "create", "--stdin"], PRIVATE_PASSWORD, false);
    manager(
        &["api", "personal", "add", "token", "--stdin"],
        b"site\n\n\nline\nline",
        false,
    );
    let before = fs::read(PERSONAL).unwrap();
    for private in [
        "개인 메일",
        "account-fixture",
        "example.invalid",
        "fixture password",
        "new-private-fixture-password",
        "mock-codex-private",
        "lab-fixture",
    ] {
        assert!(
            !before
                .windows(private.len())
                .any(|v| v == private.as_bytes())
        );
    }
    assert!(!Path::new("data/neuzot/keyhub/vault").exists());
    let backup = env::current_dir().unwrap().join("encrypted-copy");
    let backup = backup.to_str().unwrap();
    personal(&["vault", "backup", backup], b"");
    manager(&["vault", "backup", backup], b"", false);
    assert_eq!(fs::read(backup).unwrap(), before);
    let recovered = env::current_dir().unwrap().join("new-device");
    let restore = |path: &str, passphrase: &[u8]| {
        let mut child = Command::new(BIN)
            .args(["vault", "restore", path, "--stdin"])
            .env("XDG_DATA_HOME", &recovered)
            .env_remove("CREDENTIALS_DIRECTORY")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(passphrase).unwrap();
        child.wait().unwrap().success()
    };
    let target = recovered.join("neuzot/keyhub-personal/vault");
    assert!(!restore(backup, b"wrong-recovery-passphrase"));
    assert!(!target.exists());
    let damaged = env::current_dir().unwrap().join("damaged");
    credential(&damaged, &before[..before.len() - 1]);
    assert!(!restore(damaged.to_str().unwrap(), PRIVATE_PASSWORD));
    assert!(!target.exists());
    assert!(restore(backup, PRIVATE_PASSWORD));
    assert_eq!(fs::read(&target).unwrap(), before);
    assert!(!restore(backup, PRIVATE_PASSWORD));
    assert_eq!(fs::read(&target).unwrap(), before);
    eprintln!("PASS recovery on a new data root, rejected damage, wrong password and overwrite");
    personal(&["vault", "lock"], b"");
    manager(&["api", "set", "codex", "--stdin"], b"blocked", false);
    manager(
        &["vault", "unlock", "--stdin"],
        b"incorrect-passphrase",
        false,
    );
    assert!(
        String::from_utf8(personal(&["vault", "status"], b""))
            .unwrap()
            .contains(r#""locked""#)
    );
    personal(&["vault", "unlock", "--stdin"], PRIVATE_PASSWORD);
    check_personal();
    let private = Proxy::new(
        &conn,
        private_bus,
        "/org/neuzot/KeyHub",
        "org.neuzot.KeyHub1",
    )
    .unwrap();
    assert!(private.call_method("ListPersonal", &()).is_err());
    assert!(private.call_method("LockVault", &()).is_err());
    let impostor = Proxy::new(&conn, private_bus, ROOT, SERVICE).unwrap();
    assert!(impostor.call_method("ReadAlias", &("default",)).is_err());
    assert_eq!(
        bus.get_connection_unix_process_id(BUS.try_into().unwrap())
            .unwrap(),
        daemon.0.id()
    );
    eprintln!(
        "PASS personal vault with real oo7, private metadata, rejection, explicit lock and backup"
    );
    let service = Proxy::new(&conn, BUS, ROOT, SERVICE).unwrap();
    let alias: OwnedObjectPath = service.call("ReadAlias", &("default",)).unwrap();
    let all: Vec<OwnedObjectPath> = service.get_property("Collections").unwrap();
    assert!(all.contains(&alias));
    let mut c = Command::new("timeout")
        .args([
            "6",
            "secret-tool",
            "store",
            "--label=Test application",
            "example",
            "portable",
        ])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin
        .take()
        .unwrap()
        .write_all(b"synthetic-value-only")
        .unwrap();
    assert!(c.wait().unwrap().success());
    // Only binary-capable clients can create a token beginning with NUL.
    use zbus::zvariant::{OwnedValue, Value};
    let (_, session): (OwnedValue, OwnedObjectPath) = service
        .call("OpenSession", &("plain", Value::from("")))
        .unwrap();
    let login = Proxy::new(&conn, BUS, &alias, "org.freedesktop.Secret.Collection").unwrap();
    let props = Props::from([
        (
            "org.freedesktop.Secret.Item.Label".into(),
            Value::from("Secret Portal token for org.example.Migrated")
                .try_into_owned()
                .unwrap(),
        ),
        (
            "org.freedesktop.Secret.Item.Attributes".into(),
            OwnedValue::from(std::collections::HashMap::from([(
                "app_id",
                "org.example.Migrated",
            )])),
        ),
    ]);
    let portal_value = (0..64u8).collect::<Vec<_>>();
    let raw = (
        session,
        Vec::<u8>::new(),
        portal_value.clone(),
        "application/octet-stream",
    );
    let (item, prompt): (OwnedObjectPath, OwnedObjectPath) =
        login.call("CreateItem", &(props, raw, true)).unwrap();
    assert_eq!(prompt.as_str(), "/");
    let metadata: std::collections::HashMap<String, String> =
        Proxy::new(&conn, BUS, &item, "org.freedesktop.Secret.Item")
            .unwrap()
            .get_property("Attributes")
            .unwrap();
    assert_eq!(metadata.get("app_id").unwrap(), "org.example.Migrated");
    eprintln!("oo7 fixture attribute names: {:?}", metadata.keys());
    let source = "data/keyrings/v1/login.keyring";
    let saved = fs::read(source).unwrap();
    let vault = Path::new("data/neuzot/keyhub");
    let migrate = || {
        Command::new(BIN)
            .args(["init", "--from-oo7"])
            .output()
            .unwrap()
    };
    let old_cred = "oo7.keyring-encryption-password";
    fs::write(old_cred, b"wrong-synthetic-password").unwrap();
    assert!(!migrate().status.success());
    assert!(!vault.join("vault").exists() && !vault.join("oo7-backup").exists());
    fs::write(old_cred, b"synthetic-oo7-password").unwrap();
    fs::write(source, &saved[..saved.len() / 2]).unwrap();
    assert!(!migrate().status.success());
    assert!(!vault.join("vault").exists() && !vault.join("oo7-backup").exists());
    fs::write(source, &saved).unwrap();
    let result = migrate();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(
        String::from_utf8(result.stdout)
            .unwrap()
            .contains("Imported 2 persistent")
    );
    assert_eq!(
        bus.get_connection_unix_process_id(BUS.try_into().unwrap())
            .unwrap(),
        daemon.0.id()
    );
    assert_eq!(fs::read(source).unwrap(), saved);
    assert_eq!(
        fs::read(vault.join("oo7-backup/login.keyring")).unwrap(),
        saved
    );
    let encrypted = fs::read(vault.join("vault")).unwrap();
    assert!(!encrypted.windows(20).any(|w| w == b"synthetic-value-only"));
    assert!(!migrate().status.success());
    assert_eq!(fs::read(vault.join("vault")).unwrap(), encrypted);
    assert!(Command::new(BIN).arg("verify").status().unwrap().success());
    let competing = Command::new("timeout")
        .args(["6", BIN, "secrets"])
        .output()
        .unwrap();
    assert!(!competing.status.success() && competing.status.code() != Some(124));
    assert_eq!(
        bus.get_connection_unix_process_id(BUS.try_into().unwrap())
            .unwrap(),
        daemon.0.id()
    );
    assert!(
        !bus.name_has_owner("org.neuzot.KeyHub".try_into().unwrap())
            .unwrap()
    );
    check_personal();
    drop(daemon);
    let mut keyhub = Process(Command::new(BIN).arg("secrets").spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(8);
    while bus
        .get_connection_unix_process_id(BUS.try_into().unwrap())
        .ok()
        != Some(keyhub.0.id())
    {
        assert!(keyhub.0.try_wait().unwrap().is_none() && Instant::now() < deadline);
        thread::sleep(Duration::from_millis(30));
    }
    let read = Command::new("timeout")
        .args(["8", "secret-tool", "lookup", "example", "portable"])
        .output()
        .unwrap();
    assert!(read.status.success());
    assert_eq!(read.stdout, b"synthetic-value-only");
    let mut overwrite = Command::new("timeout")
        .args([
            "8",
            "secret-tool",
            "store",
            "--label=New password",
            "example",
            "portable",
        ])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    overwrite
        .stdin
        .take()
        .unwrap()
        .write_all(b"updated-fixture")
        .unwrap();
    assert!(overwrite.wait().unwrap().success());
    let after = Proxy::new(&conn, BUS, ROOT, SERVICE).unwrap();
    let attrs = std::collections::HashMap::from([("example", "portable")]);
    let (records, _): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) =
        after.call("SearchItems", &(attrs,)).unwrap();
    assert_eq!(
        records.len(),
        1,
        "overwriting an imported secret must update in place"
    );
    let updated = Command::new("timeout")
        .args(["8", "secret-tool", "lookup", "example", "portable"])
        .output()
        .unwrap();
    assert_eq!(updated.stdout, b"updated-fixture");
    let migrated = Proxy::new(&conn, BUS, ROOT, SERVICE).unwrap();
    let query = std::collections::HashMap::from([("app_id", "org.example.Migrated")]);
    let (items, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) =
        migrated.call("SearchItems", &(query,)).unwrap();
    assert!(locked.is_empty());
    assert!(items.is_empty(), "portal keys must not be searchable");
    conn.request_name("org.freedesktop.portal.Desktop").unwrap();
    let portal = Proxy::new(
        &conn,
        "org.freedesktop.impl.portal.desktop.neuzot_keyhub",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.impl.portal.Secret",
    )
    .unwrap();
    let (mut reader, writer) = UnixStream::pair().unwrap();
    reader
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let fd = zbus::zvariant::OwnedFd::from(std::os::fd::OwnedFd::from(writer));
    let handle =
        OwnedObjectPath::try_from("/org/freedesktop/portal/desktop/request/1_32/migration")
            .unwrap();
    type Props = std::collections::HashMap<String, zbus::zvariant::OwnedValue>;
    let (result, _): (u32, Props) = portal
        .call(
            "RetrieveSecret",
            &(handle, "org.example.Migrated", fd, Props::new()),
        )
        .unwrap();
    assert_eq!(result, 0);
    let mut token = Vec::new();
    reader.read_to_end(&mut token).unwrap();
    assert_eq!(token, portal_value);
    eprintln!("PASS encrypted oo7 migration, retained owner, backup and independent lookup");
    conn.release_name("org.freedesktop.portal.Desktop").unwrap();
    check_frontend(&conn);
    let (found, hidden): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = migrated
        .call(
            "SearchItems",
            &(std::collections::HashMap::<String, String>::new(),),
        )
        .unwrap();
    assert_eq!(
        found.len(),
        1,
        "only the one application record is enumerable"
    );
    assert!(hidden.is_empty());
    let _: (Vec<OwnedObjectPath>, OwnedObjectPath) = migrated.call("Lock", &(found,)).unwrap();
    check_personal();
    personal(
        &["api", "set", "codex", "--stdin"],
        b"private-key-after-switch",
    );
    let updated_private = fs::read(PERSONAL).unwrap();
    assert_ne!(updated_private, before);
    drop(keyhub);
    let mut restored = Process(
        Command::new(OO7)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(8);
    while bus
        .get_connection_unix_process_id(BUS.try_into().unwrap())
        .ok()
        != Some(restored.0.id())
    {
        assert!(restored.0.try_wait().unwrap().is_none() && Instant::now() < deadline);
        thread::sleep(Duration::from_millis(30));
    }
    check_personal();
    assert_eq!(fs::read(PERSONAL).unwrap(), updated_private);
    let read = Command::new("timeout")
        .args(["8", "secret-tool", "lookup", "example", "portable"])
        .output()
        .unwrap();
    assert!(read.status.success());
    assert_eq!(read.stdout, b"synthetic-value-only");
    assert_eq!(fs::read(source).unwrap(), saved);
    eprintln!(
        "PASS independent private vault over oo7 -> KeyHub -> oo7 with app edits and app lock"
    );
}

fn check_frontend(conn: &zbus::blocking::Connection) {
    let backend = Path::new("data/xdg-desktop-portal/portals");
    fs::create_dir_all(backend).unwrap();
    fs::write(
        backend.join("neuzot-keyhub.portal"),
        include_bytes!("../activation/neuzot-keyhub.portal"),
    )
    .unwrap();
    fs::create_dir_all("config/xdg-desktop-portal").unwrap();
    fs::write(
        "config/xdg-desktop-portal/neuzot-portals.conf",
        "[preferred]\ndefault=none\norg.freedesktop.impl.portal.Secret=neuzot-keyhub\n",
    )
    .unwrap();
    let bus = DBusProxy::new(conn).unwrap();
    let mut frontend = Process(
        Command::new("/usr/libexec/xdg-desktop-portal")
            .arg("--verbose")
            .env_remove("CREDENTIALS_DIRECTORY")
            .env("XDG_CURRENT_DESKTOP", "neuzot")
            .spawn()
            .unwrap(),
    );
    let end = Instant::now() + Duration::from_secs(10);
    while bus
        .get_connection_unix_process_id("org.freedesktop.portal.Desktop".try_into().unwrap())
        .ok()
        != Some(frontend.0.id())
    {
        assert!(
            frontend.0.try_wait().unwrap().is_none() && Instant::now() < end,
            "private portal frontend did not start"
        );
        thread::sleep(Duration::from_millis(40));
    }
    let front = Proxy::new(
        conn,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Secret",
    )
    .unwrap();
    assert!(front.get_property::<u32>("version").unwrap() >= 1);
    eprintln!("PASS XDG Desktop Portal discovery on a private bus");
}
