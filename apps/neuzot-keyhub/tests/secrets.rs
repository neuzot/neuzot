//! Never run these clients on the desktop session bus.
use std::{
    collections::HashMap,
    env, fs,
    io::{Read, Write},
    os::unix::{fs::OpenOptionsExt, net::UnixStream},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use zbus::{
    blocking::{Connection, Proxy, connection::Builder, fdo::DBusProxy},
    zvariant::{OwnedFd, OwnedObjectPath as Path, OwnedValue, Value},
};

const BIN: &str = env!("CARGO_BIN_EXE_neuzot-keyhub");
const BUS: &str = "org.freedesktop.secrets";
const ROOT: &str = "/org/freedesktop/secrets";
const DEFAULT: &str = "/org/freedesktop/secrets/aliases/default";
const COLLECTION: &str = "org.freedesktop.Secret.Collection";
const SERVICE: &str = "org.freedesktop.Secret.Service";
const ITEM: &str = "org.freedesktop.Secret.Item";
type Secret = (Path, Vec<u8>, Vec<u8>, String);
type Properties = HashMap<String, OwnedValue>;

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn conn() -> Connection {
    Builder::session()
        .unwrap()
        .method_timeout(Duration::from_secs(4))
        .build()
        .unwrap()
}
fn proxy<'a>(conn: &Connection, path: &'a str, iface: &'static str) -> Proxy<'a> {
    Proxy::new(conn, BUS, path, iface).unwrap()
}
fn start(c: &Connection) -> Process {
    let bus = DBusProxy::new(c).unwrap();
    let mut process = Process(
        Command::new("./neuzot-keyhub")
            .arg("secrets")
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        assert!(
            process.0.try_wait().unwrap().is_none(),
            "service quit before ready"
        );
        if let Ok(pid) = bus.get_connection_unix_process_id(BUS.try_into().unwrap())
            && pid == process.0.id()
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "service did not acquire its private name"
        );
        thread::sleep(Duration::from_millis(20));
    }
    process
}

fn client(command: &str, args: &[&str], stdin: &[u8]) -> Vec<u8> {
    let mut child = Command::new("timeout")
        .args(["8", command])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{} {:?} failed: {}",
        command,
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

#[test]
fn private_secret_service() {
    if env::var_os("KEYHUB_PRIVATE_BUS_TEST").is_some() {
        // The parent clears the environment and sets HOME to a new test-only directory.
        assert!(
            env::var("DBUS_SESSION_BUS_ADDRESS")
                .unwrap()
                .starts_with("unix:")
        );
        let home = std::path::PathBuf::from(env::var_os("HOME").unwrap());
        assert!(home.starts_with(env::temp_dir()) && home.join("test-only").exists());
        private_bus();
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    fs::copy(BIN, home.join("neuzot-keyhub")).unwrap();
    fs::copy(env::current_exe().unwrap(), home.join("neuzot-drawer")).unwrap();
    fs::copy(env::current_exe().unwrap(), home.join("neuzot-comp")).unwrap();
    fs::write(home.join("test-only"), b"").unwrap();
    fs::File::options()
        .mode(0o600)
        .create_new(true)
        .write(true)
        .open(home.join("neuzot-keyhub.password"))
        .unwrap()
        .write_all(b"fixture-stub-credential")
        .unwrap();
    let status = Command::new("/usr/bin/dbus-run-session")
        .arg("--")
        .arg(home.join("neuzot-comp"))
        .args(["--exact", "private_secret_service", "--nocapture"])
        .env_clear()
        .current_dir(home)
        .env("KEYHUB_PRIVATE_BUS_TEST", "1")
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

fn screen(response: &'static [u8], connections: usize) -> std::sync::mpsc::Receiver<UnixStream> {
    let listener = std::os::unix::net::UnixListener::bind("neuzot-comp.sock").unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        for _ in 0..connections {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = [0; 14];
            stream.read_exact(&mut request).unwrap();
            assert_eq!(&request, b"hold-unlocked\n");
            stream.write_all(response).unwrap();
            tx.send(stream).unwrap();
        }
    });
    rx
}

fn private_bus() {
    // A previous desktop version rejects the new IPC. Even an explicit stdin
    // creation must leave no vault directory or changed AI provider route.
    let legacy = screen(b"unknown command\n", 1);
    let mut create = Command::new("./neuzot-keyhub")
        .args(["vault", "create", "--stdin"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    create
        .stdin
        .take()
        .unwrap()
        .write_all(b"synthetic-old-screen-password")
        .unwrap();
    let output = create.wait_with_output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("updated desktop"));
    drop(legacy.recv_timeout(Duration::from_secs(3)).unwrap());
    assert!(!std::path::Path::new("data/neuzot/keyhub-personal").exists());
    fs::remove_file("neuzot-comp.sock").unwrap();
    let a = conn();
    let b = conn();
    assert!(Command::new(BIN).arg("init").status().unwrap().success());
    let server = start(&a);
    assert!(
        !Command::new(BIN)
            .arg("secrets")
            .output()
            .unwrap()
            .status
            .success()
    );
    let root = proxy(&a, ROOT, SERVICE);
    let login: Path = root.call("ReadAlias", &("default",)).unwrap();
    assert_eq!(login.as_str(), "/org/freedesktop/secrets/collection/login");
    let inserted = b"example-only-value";
    client(
        "secret-tool",
        &["store", "--label=Fake App", "test-scope", "fake"],
        inserted,
    );
    for _ in 0..24 {
        assert_eq!(
            client("secret-tool", &["lookup", "test-scope", "fake"], b""),
            inserted
        );
    }
    if std::path::Path::new("/usr/bin/oo7-cli").exists() {
        assert_eq!(
            String::from_utf8(client(
                "oo7-cli",
                &["lookup", "--secret-only", "test-scope=fake"],
                b""
            ))
            .unwrap()
            .trim(),
            "example-only-value"
        );
        eprintln!("PASS independent oo7 client");
    }
    let query = HashMap::from([("test-scope", "fake")]);
    let (found, locked): (Vec<Path>, Vec<Path>) = root.call("SearchItems", &(&query,)).unwrap();
    assert_eq!(found.len(), 1);
    assert!(locked.is_empty());
    let item = proxy(&a, found[0].as_str(), ITEM);
    assert_eq!(item.get_property::<String>("Label").unwrap(), "Fake App");
    let (_, session): (OwnedValue, Path) = root
        .call("OpenSession", &("plain", Value::from("")))
        .unwrap();
    let (wire,): (Secret,) = item.call("GetSecret", &(&session,)).unwrap();
    assert_eq!(wire.2, inserted);
    let foreign = proxy(&b, found[0].as_str(), ITEM);
    assert!(foreign.call_method("GetSecret", &(&session,)).is_err());
    assert!(
        proxy(&b, session.as_str(), "org.freedesktop.Secret.Session")
            .call_method("Close", &())
            .is_err()
    );
    let new: Secret = (
        session.clone(),
        vec![],
        vec![0, 1, 255],
        "application/octet-stream".into(),
    );
    item.call::<_, _, ()>("SetSecret", &(&new,)).unwrap();
    let secrets: HashMap<Path, Secret> = root.call("GetSecrets", &(&found, &session)).unwrap();
    assert_eq!(secrets[&found[0]], new);
    item.set_property("Label", "Updated").unwrap();
    assert_eq!(foreign.get_property::<String>("Label").unwrap(), "Updated");
    let col = proxy(&a, DEFAULT, COLLECTION);
    let props: Properties = HashMap::from([
        (
            "org.freedesktop.Secret.Item.Label".into(),
            Value::from("Replaced").try_into_owned().unwrap(),
        ),
        (
            "org.freedesktop.Secret.Item.Attributes".into(),
            OwnedValue::from(query.clone()),
        ),
    ]);
    let (same_id, prompt): (Path, Path) = col.call("CreateItem", &(&props, &new, true)).unwrap();
    assert_eq!(same_id, found[0]);
    assert_eq!(prompt.as_str(), "/");
    let (other, _): (Path, Path) = col.call("CreateItem", &(&props, &new, false)).unwrap();
    assert_ne!(other, same_id);
    proxy(&a, other.as_str(), ITEM)
        .call::<_, _, Path>("Delete", &())
        .unwrap();
    let (custom, _): (Path, Path) = root
        .call("CreateCollection", &(Properties::new(), "custom"))
        .unwrap();
    let (again, _): (Path, Path) = root
        .call("CreateCollection", &(Properties::new(), "custom"))
        .unwrap();
    assert_eq!(custom, again);
    root.call::<_, _, ()>("SetAlias", &("another", &custom))
        .unwrap();
    let aliased = proxy(&a, "/org/freedesktop/secrets/aliases/another", COLLECTION);
    aliased.set_property("Label", "Renamed").unwrap();
    assert_eq!(
        proxy(&a, custom.as_str(), COLLECTION)
            .get_property::<String>("Label")
            .unwrap(),
        "Renamed"
    );
    aliased.call::<_, _, Path>("Delete", &()).unwrap();
    assert_eq!(
        root.call::<_, _, Path>("ReadAlias", &("custom",))
            .unwrap()
            .as_str(),
        "/"
    );
    proxy(&a, session.as_str(), "org.freedesktop.Secret.Session")
        .call::<_, _, ()>("Close", &())
        .unwrap();
    assert!(item.call_method("GetSecret", &(&session,)).is_err());
    client(
        "secret-tool",
        &[
            "store",
            "--label=Personal fixture",
            "neuzot-kind",
            "token",
            "name",
            "sample",
        ],
        b"dummy value",
    );
    verify_management(&a, &root);
    let portal = verify_portal(&a, &b);
    let _: (Vec<Path>, Path) = root.call("Lock", &(&found,)).unwrap();
    run_consumer("locked");
    assert!(
        proxy(&b, DEFAULT, COLLECTION)
            .get_property::<bool>("Locked")
            .unwrap()
    );
    assert!(item.set_property("Label", "blocked").is_err());
    assert!(item.call_method("Delete", &()).is_err());
    let (readable, locked): (Vec<Path>, Vec<Path>) = root.call("SearchItems", &(&query,)).unwrap();
    assert!(readable.is_empty());
    assert_eq!(locked, found);
    let (unlocked, prompt): (Vec<Path>, Path) = root.call("Unlock", &(&found,)).unwrap();
    assert!(unlocked.is_empty() && prompt.as_str() != "/");
    let prompt_iface = "org.freedesktop.Secret.Prompt";
    assert!(
        proxy(&b, prompt.as_str(), prompt_iface)
            .call_method("Dismiss", &())
            .is_err()
    );
    proxy(&a, prompt.as_str(), prompt_iface)
        .call::<_, _, ()>("Dismiss", &())
        .unwrap();
    assert!(col.get_property::<bool>("Locked").unwrap());
    drop(server);
    run_consumer("unavailable");
    let restart = start(&a);
    run_consumer("locked");
    client(
        "./neuzot-keyhub",
        &["keyring", "unlock", "--stdin"],
        b"fixture-stub-credential",
    );
    run_consumer("ready");
    client("./neuzot-keyhub", &["api", "delete", "codex", "--yes"], b"");
    run_consumer("removed");
    assert_eq!(portal_token(&a, "org.example.First").unwrap(), portal);
    // secret-tool lookup accepts text only. Check arbitrary bytes and MIME
    // with an independent client connection after restarting the daemon.
    let fresh = conn();
    let (_, session): (OwnedValue, Path) = proxy(&fresh, ROOT, SERVICE)
        .call("OpenSession", &("plain", Value::from("")))
        .unwrap();
    let (reopened,): (Secret,) = proxy(&fresh, found[0].as_str(), ITEM)
        .call("GetSecret", &(&session,))
        .unwrap();
    assert_eq!(reopened.2, [0, 1, 255]);
    assert_eq!(reopened.3, "application/octet-stream");
    client("secret-tool", &["clear", "test-scope", "fake"], b"");
    assert!(
        proxy(&a, DEFAULT, COLLECTION)
            .call::<_, _, Vec<Path>>("SearchItems", &(query,))
            .unwrap()
            .is_empty()
    );
    eprintln!("PASS libsecret, private sessions, lock, aliases, portal and encrypted restart");
    let manager = "./neuzot-keyhub";
    let inspect = |name: &'static str| {
        Proxy::new(
            &a,
            name,
            "/org/neuzot/KeyHub",
            "org.freedesktop.DBus.Introspectable",
        )
        .unwrap()
        .call::<_, _, String>("Introspect", &())
        .unwrap()
    };
    let system = inspect("org.neuzot.KeyHub");
    assert!(!system.contains("StorePersonal") && !system.contains("ListPersonal"));
    assert!(system.contains("org.neuzot.KeyHub.System1"));
    let password = b"fixture-vault-passphrase";
    let old_vault = "data/neuzot/keyhub/vault";
    let old_data = fs::read(old_vault).unwrap();
    let mut empty = Command::new(manager)
        .args(["vault", "create", "--stdin"])
        .stdin(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    empty.stdin.take().unwrap().write_all(password).unwrap();
    assert!(!empty.wait().unwrap().success());
    assert!(!std::path::Path::new("data/neuzot/keyhub-personal").exists());
    run_consumer("removed");
    let current = screen(b"ok\n", 2);
    client(
        manager,
        &["vault", "create", "--import-api", "--stdin"],
        password,
    );
    drop(current.recv_timeout(Duration::from_secs(3)).unwrap());
    let unlocked = current.recv_timeout(Duration::from_secs(3)).unwrap();
    fs::remove_file("neuzot-comp.sock").unwrap();
    client(
        manager,
        &["api", "set", "codex", "--stdin"],
        b"fixture-codex-token",
    );
    client(
        manager,
        &["api", "personal", "add", "token", "--stdin"],
        b"Service\nuser\nexample.invalid\npersonal-fixture-key",
    );
    client(
        manager,
        &["api", "personal", "add", "password", "--stdin"],
        b"Mail\nuser\nexample.invalid\ninitial-fixture-password",
    );
    client(
        manager,
        &[
            "api",
            "personal",
            "edit",
            "2:1",
            "--stdin",
            "--keep-days",
            "7",
        ],
        b"replacement-fixture-password",
    );
    assert_eq!(
        fs::read(old_vault).unwrap(),
        old_data,
        "legacy store changed during opt-in"
    );
    run_consumer("private");
    let private = inspect("org.neuzot.KeyHub.Personal");
    assert!(private.contains("ChangePassphrase") && !system.contains("ChangePassphrase"));
    // Stand in for the sibling GUI on the isolated bus. The manager and
    // service use their real anonymous sockets and authenticated D-Bus calls.
    let mut helper = fs::File::options()
        .create_new(true)
        .write(true)
        .mode(0o700)
        .open("neuzot-keyhub-prompt")
        .unwrap();
    helper
        .write_all(
            br#"#!/bin/sh
IFS= read -r request || exit 1
case "$request" in *'"op":"change"'*) ;; *) exit 1 ;; esac
printf '%s\n' '{"current":"fixture-vault-passphrase","value":"new-fixture"}' >&0
"#,
        )
        .unwrap();
    drop(helper);
    client(manager, &["vault", "change-passphrase"], b"");
    run_consumer("private");
    assert!(private.contains("StorePersonal") && private.contains("ListPersonal"));
    assert!(!private.contains("CreateVault") && !private.contains("org.neuzot.KeyHub.System1"));
    fs::write("neuzot-keyhub-switching", b"").unwrap();
    drop(restart);
    run_consumer("private");
    // Closing the live compositor stream revokes the private service too.
    drop(unlocked);
    let deadline = Instant::now() + Duration::from_secs(3);
    while !String::from_utf8(client(manager, &["vault", "status"], b""))
        .unwrap()
        .contains("\"locked\"")
    {
        assert!(
            Instant::now() < deadline,
            "vault stayed open after screen lock"
        );
        thread::sleep(Duration::from_millis(20));
    }
    run_consumer("private-locked");
    client(manager, &["vault", "unlock", "--stdin"], b"new-fixture");
    run_consumer("private");
    let personal = "data/neuzot/keyhub-personal/vault";
    fs::rename(personal, "missing").unwrap();
    run_consumer("unavailable");
    fs::rename("missing", personal).unwrap();
    assert_eq!(fs::read(old_vault).unwrap(), old_data);
    eprintln!(
        "PASS explicit AI key migration, independent providers, no fallback and no dual writes"
    );
}

fn portal_token(client: &Connection, id: &str) -> zbus::Result<Vec<u8>> {
    let portal = Proxy::new(
        client,
        "org.freedesktop.impl.portal.desktop.neuzot_keyhub",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.impl.portal.Secret",
    )?;
    let (mut read, write) = UnixStream::pair().unwrap();
    read.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let fd = OwnedFd::from(std::os::fd::OwnedFd::from(write));
    let handle = Path::try_from("/org/freedesktop/portal/desktop/request/1_32/token").unwrap();
    let (result, _): (u32, Properties) =
        portal.call("RetrieveSecret", &(handle, id, fd, Properties::new()))?;
    let mut bytes = vec![];
    read.read_to_end(&mut bytes).unwrap();
    if result != 0 {
        assert!(bytes.is_empty());
        return Err(zbus::Error::Failure("Portal rejected the request".into()));
    }
    Ok(bytes)
}

fn verify_portal(a: &Connection, b: &Connection) -> Vec<u8> {
    a.request_name("org.freedesktop.portal.Desktop").unwrap();
    assert!(portal_token(b, "org.example.First").is_err());
    let bytes = portal_token(a, "org.example.First").unwrap();
    assert_eq!(bytes.len(), 64);
    assert_eq!(portal_token(a, "org.example.First").unwrap(), bytes);
    let second = portal_token(a, "org.example.Second").unwrap();
    assert_ne!(second, bytes);
    let query = HashMap::from([("app_id", "org.example.First")]);
    let (found, locked): (Vec<Path>, Vec<Path>) = proxy(a, ROOT, SERVICE)
        .call("SearchItems", &(query,))
        .unwrap();
    assert!(found.is_empty() && locked.is_empty());
    let service = proxy(a, ROOT, SERVICE);
    let original: Path = service.call("ReadAlias", &("default",)).unwrap();
    let (other, _): (Path, Path) = service
        .call("CreateCollection", &(Properties::new(), "other"))
        .unwrap();
    service
        .call::<_, _, ()>("SetAlias", &("default", &other))
        .unwrap();
    assert_eq!(portal_token(a, "org.example.First").unwrap(), bytes);
    service
        .call::<_, _, ()>("SetAlias", &("default", &original))
        .unwrap();
    client(
        "secret-tool",
        &["store", "--label=Unrelated", "app_id", "org.example.Text"],
        b"ordinary-password",
    );
    assert!(portal_token(a, "org.example.Text").is_err());
    client(
        "secret-tool",
        &[
            "store",
            "--label=Ambiguous",
            "app_id",
            "org.example.Second",
            "other",
            "1",
        ],
        b"other-value",
    );
    // Once assigned, an unrelated app cannot replace or disable the token.
    assert_eq!(portal_token(a, "org.example.Second").unwrap(), second);
    assert!(portal_token(a, "").is_err());
    check_portal_cancellation(a, b);
    bytes
}

fn check_portal_cancellation(a: &Connection, b: &Connection) {
    const NAME: &str = "org.freedesktop.impl.portal.desktop.neuzot_keyhub";
    const HANDLE: &str = "/org/freedesktop/portal/desktop/request/1_32/close";
    const REQUEST: &str = "org.freedesktop.impl.portal.Request";
    // Hold a private socket full so cancellation happens during the write.
    let (_receiver, mut sender) = UnixStream::pair().unwrap();
    sender.set_nonblocking(true).unwrap();
    let error = sender.write_all(&vec![0; 4 * 1024 * 1024]).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
    let request = Proxy::new(a, NAME, HANDLE, REQUEST).unwrap();
    let foreign = Proxy::new(b, NAME, HANDLE, REQUEST).unwrap();
    let frontend = a.clone();
    let exchange = thread::spawn(move || {
        let api = Proxy::new(
            &frontend,
            NAME,
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.impl.portal.Secret",
        )
        .unwrap();
        let fd = OwnedFd::from(std::os::fd::OwnedFd::from(sender));
        let handle = Path::try_from(HANDLE).unwrap();
        let (result, _): (u32, Properties) = api
            .call(
                "RetrieveSecret",
                &(handle, "org.example.First", fd, Properties::new()),
            )
            .unwrap();
        result
    });
    let end = Instant::now() + Duration::from_secs(1);
    loop {
        let result = foreign.call_method("Close", &());
        if matches!(&result, Err(zbus::Error::MethodError(name,Some(reason),_))
            if name.as_str() == "org.freedesktop.DBus.Error.AccessDenied" && reason == "Keyring access denied")
        {
            break;
        }
        assert!(
            result.is_err() && Instant::now() < end,
            "request did not become cancellable"
        );
        thread::sleep(Duration::from_millis(10));
    }
    request.call::<_, _, ()>("Close", &()).unwrap();
    assert_eq!(exchange.join().unwrap(), 1);
    assert!(request.call_method("Close", &()).is_err());
}

fn verify_management(a: &Connection, root: &Proxy<'_>) {
    let manager = "./neuzot-keyhub";
    let vault = std::path::Path::new("data/neuzot/keyhub");
    let search = || {
        root.call::<_, _, (Vec<Path>, Vec<Path>)>(
            "SearchItems",
            &(HashMap::<String, String>::new(),),
        )
        .unwrap()
    };
    let before = search();
    let bad = Command::new(manager)
        .args(["api", "set", "unknown", "--stdin"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    client(
        manager,
        &["api", "set", "codex", "--stdin"],
        b"fixture-obsolete-key",
    );
    for name in ["codex", "agy", "claude", "gemini"] {
        let value = format!("fixture-{name}-token");
        assert!(client(manager, &["api", "set", name, "--stdin"], value.as_bytes()).is_empty());
        assert!(
            !fs::read(vault.join("vault"))
                .unwrap()
                .windows(value.len())
                .any(|w| w == value.as_bytes())
        );
    }
    let status = client(manager, &["api", "status"], b"");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&status).unwrap(),
        serde_json::json!({"locked": false, "configured":["agy","claude","codex","gemini"]})
    );
    assert_eq!(search(), before);
    let api = Proxy::new(
        a,
        "org.neuzot.KeyHub",
        "/org/neuzot/KeyHub",
        "org.neuzot.KeyHub1",
    )
    .unwrap();
    let (mut read, writer) = UnixStream::pair().unwrap();
    let fd = OwnedFd::from(std::os::fd::OwnedFd::from(writer));
    assert!(api.call_method("Provide", &("codex", fd)).is_err());
    assert_eq!(read.read(&mut [0]).unwrap(), 0);
    assert!(api.call_method("Remove", &("codex",)).is_err());
    run_consumer("inactive");
    fs::write(vault.join("enabled"), b"").unwrap();
    run_consumer("ready");
    run_consumer("unsafe-path");
    eprintln!("PASS API key isolation, replacement, client checks and selected provider routing");
}

fn run_consumer(state: &str) {
    let out = Command::new("./neuzot-drawer")
        .args(["--exact", "provider_consumer", "--nocapture"])
        .env("KEYHUB_FIXTURE_STATE", state)
        .env_remove("CREDENTIALS_DIRECTORY")
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", env::current_dir().unwrap().display()),
        )
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{state}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn provider_consumer() {
    use neuzot_shell_common::{
        keyhub::credentials,
        services::{
            ai_backend::AiBackendRegistry,
            process::{ProviderEnv, spawn_streaming_command_with_io},
        },
    };
    use std::{
        os::unix::fs::PermissionsExt,
        sync::{Arc, atomic::AtomicU32, mpsc},
    };
    let Ok(state) = env::var("KEYHUB_FIXTURE_STATE") else {
        return;
    };
    assert_eq!(env::var("KEYHUB_PRIVATE_BUS_TEST").unwrap(), "1");
    assert!(
        std::path::Path::new("test-only").exists()
            && env::current_dir().unwrap().starts_with(env::temp_dir())
    );
    let status = credentials::status();
    match state.as_str() {
        "inactive" => assert_eq!(status, credentials::Status::Inactive),
        "locked" | "private-locked" => assert_eq!(status, credentials::Status::Locked),
        "private" => assert!(
            ["gemini", "agy", "claude", "codex"]
                .iter()
                .all(|id| status.contains(id))
        ),
        "unavailable" => assert_eq!(status, credentials::Status::Unavailable),
        "ready" | "unsafe-path" => assert!(status.contains("codex")),
        "removed" => assert!(!status.contains("codex") && status.contains("agy")),
        _ => panic!("unexpected state"),
    }
    if matches!(state.as_str(), "ready" | "locked") {
        let api = credentials::endpoint().unwrap();
        // Even the drawer cannot classify or mutate arbitrary login entries.
        assert!(api.call_method("ListPersonal", &()).is_err());
    }
    if matches!(state.as_str(), "private" | "private-locked") {
        let p = credentials::personal_endpoint().unwrap();
        let result = p.call::<_, _, Vec<credentials::PersonalSummary>>("ListPersonal", &());
        if state == "private" {
            let entries = result.unwrap();
            assert_eq!(entries.len(), 2);
            assert!(entries[0].previous.is_empty());
            let login = &entries[1];
            assert_eq!(login.entry.revision, 2);
            assert_eq!(login.previous.len(), 1);
            let previous = &login.previous[0];
            assert_eq!(previous.revision, 1);
            assert_eq!(previous.expires - previous.replaced, 7 * 86400);
            let entry = &entries[0].entry;
            assert_eq!(entry.name, "Service");
            assert_eq!(entry.account, "user");
            assert_eq!(entry.site, "example.invalid");
            assert!(p.call_method("RemovePersonal", &(0u64, entry)).is_err());
            let metadata = serde_json::to_string(&(0u64, entry)).unwrap();
            assert!(
                credentials::send_value(&p, "StorePersonal", &metadata, b"not-allowed").is_err()
            );
        } else {
            assert!(result.is_err());
        }
    }
    let registry = AiBackendRegistry::default_registry();
    for id in ["codex", "agy", "gemini", "claude"] {
        let var = match id {
            "codex" => "CODEX_API_KEY",
            "claude" => "ANTHROPIC_API_KEY",
            _ => "GEMINI_API_KEY",
        };
        let target = format!("fixture-{id}-token");
        let managed = status.contains(id);
        let script = if managed {
            format!(
                "#!/bin/sh\nv=${var}\n[ \"$v\" = {target} ] || exit 7\n[ \"$CODEX_API_KEY$GEMINI_API_KEY$ANTHROPIC_API_KEY\" = \"$v\" ] || exit 8\nprintf '%s' \"$v\"\nprintf '%s' \"$v\" >&2\nexit 1\n"
            )
        } else {
            format!("#!/bin/sh\n[ -z \"${var}\" ] || exit 9\necho fallback\n")
        };
        fs::write(id, script).unwrap();
        let mode = if state == "unsafe-path" { 0o722 } else { 0o700 };
        fs::set_permissions(id, fs::Permissions::from_mode(mode)).unwrap();
        let spec = registry
            .resolve(id)
            .build_chat_command("query", None, &ProviderEnv::from_system())
            .unwrap();
        assert!(!format!("{spec:?}").contains(&target));
        let (tx, rx) = mpsc::channel();
        let out = tx.clone();
        spawn_streaming_command_with_io(
            spec,
            None,
            Some(id),
            "test",
            Arc::new(AtomicU32::new(0)),
            None,
            move |s| out.send((false, s)).unwrap(),
            None::<fn(String)>,
            move |ok, err| {
                tx.send((true, err.unwrap_or_else(|| format!("ok={ok}"))))
                    .unwrap()
            },
        );
        let mut all = String::new();
        loop {
            let (done, s) = rx.recv_timeout(Duration::from_secs(6)).unwrap();
            assert!(!s.contains(&target));
            all.push_str(&s);
            if done {
                break;
            }
        }
        if matches!(
            state.as_str(),
            "locked" | "private-locked" | "unavailable" | "unsafe-path"
        ) {
            assert!(
                all.contains("키허브") || all.contains("KeyHub"),
                "{id}: {all}"
            );
            assert!(!all.contains("fallback"));
        } else if managed {
            assert_eq!(all, "[redacted][redacted]", "{id}");
        } else {
            assert_eq!(all, "fallback\nok=true", "{id}");
        }
    }
}
