//! The personal vault is explicitly opened by the user. It never exports the
//! Secret Service object tree, claims the portal name, or reads system credentials.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use vault::{PersonalVault, Records};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Previous {
    pub replaced: u64,
    pub expires: u64,
    pub sealed: Vec<u8>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct PersonalItem {
    pub entry: credentials::Entry,
    pub sealed: Vec<u8>,
    #[serde(default)]
    pub previous: BTreeMap<u64, Previous>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PersonalData {
    pub last_id: u64,
    pub items: BTreeMap<u64, PersonalItem>,
    pub api_keys: BTreeMap<String, Vec<u8>>,
}

impl Records for PersonalData {
    const HEADER: &'static [u8] = vault::PERSONAL_MAGIC;
    const PERSONAL: bool = true;

    fn keys(&self) -> &BTreeMap<String, Vec<u8>> {
        &self.api_keys
    }
    fn keys_mut(&mut self) -> &mut BTreeMap<String, Vec<u8>> {
        &mut self.api_keys
    }
    fn check(&self) -> io::Result<()> {
        if self.items.len() > 16384
            || self.items.iter().any(|(&id, item)| {
                id == 0
                    || id > self.last_id
                    || id != item.entry.id
                    || item.entry.revision == 0
                    || !api::personal::valid(&item.entry)
                    || !item.previous.is_empty() && item.entry.kind != "password"
                    || item.previous.iter().any(|(&rev, p)| {
                        rev == 0
                            || rev >= item.entry.revision
                            || !(1..=365 * 86400).contains(&p.expires.saturating_sub(p.replaced))
                    })
            })
        {
            return Err(crypto::invalid());
        }
        Ok(())
    }
}
use neuzot_shell_common::{
    config::UiLanguage,
    keyhub::credentials::{self, MAX_KEY, PERSONAL_BUS},
};
use std::{
    fs::{self, File},
    io::{IsTerminal, Read, Write},
    net::Shutdown,
    os::{
        fd::{AsFd, OwnedFd},
        unix::{fs::DirBuilderExt, net::UnixStream},
    },
    path::Path as FilePath,
    process::{Command, Stdio},
    time::Duration,
};

fn fail(message: &'static str) -> io::Error {
    io::Error::other(message)
}

fn valid_password(bytes: &[u8]) -> bool {
    (1..=MAX_KEY).contains(&bytes.len()) && !bytes.iter().any(|v| matches!(v, 0 | b'\n' | b'\r'))
}

pub(super) fn check_new_password(bytes: &[u8]) -> io::Result<()> {
    if std::str::from_utf8(bytes).is_ok_and(neuzot_keyhub::valid_new_passphrase) {
        Ok(())
    } else {
        Err(fail(
            "Enter a nonempty vault passphrase without Hangul or whitespace",
        ))
    }
}

fn read_password(stdin: bool, create: bool) -> io::Result<Bytes> {
    let lang = UiLanguage::current();
    let password = if stdin && !io::stdin().is_terminal() {
        let mut bytes = Zeroizing::new(Vec::with_capacity(MAX_KEY + 2));
        io::stdin()
            .take((MAX_KEY + 2) as u64)
            .read_to_end(&mut bytes)?;
        if bytes.last() == Some(&b'\n') {
            bytes.pop();
        }
        bytes
    } else if !stdin {
        let form = if create {
            dialog::Form::Create {
                title: lang.pick("개인 금고 만들기", "Create personal vault"),
            }
        } else {
            dialog::Form::Password {
                title: lang.pick("개인 금고 열기", "Unlock personal vault"),
            }
        };
        form.open(None)?.secret()?
    } else {
        return Err(crypto::invalid());
    };
    if !valid_password(&password) {
        return Err(fail("Invalid vault passphrase"));
    }
    if create {
        check_new_password(&password)?;
    }
    Ok(password)
}

// Stage and authenticate the entire encrypted database before publishing its
// directory. A failed import must leave the existing AI credential route intact.
fn install(
    password: &[u8],
    seed: impl FnOnce(&FilePath) -> io::Result<()>,
    verify: impl FnOnce(&PersonalVault) -> io::Result<()>,
) -> io::Result<()> {
    if !valid_password(password) || credentials::personal_configured()? {
        return Err(fail("Cannot replace an existing personal vault"));
    }
    let dir = credentials::personal_dir()?;
    let parent = dir.parent().ok_or_else(crypto::invalid)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)?;
    let stage = tempfile::Builder::new()
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir_in(parent)?;
    seed(stage.path())?;
    let mut candidate = PersonalVault::load(stage.path().to_owned(), password)?;
    for id in candidate.data().api_keys.keys() {
        let value = candidate.api_key(id)?.ok_or_else(crypto::invalid)?;
        if !credentials::valid_key(&value)
            || !neuzot_shell_common::services::ai_backend::is_supported_backend(id)
        {
            return Err(crypto::invalid());
        }
    }
    let now = vault::now();
    candidate.purge_expired(now)?;
    for (&id, item) in &candidate.data().items {
        candidate.personal_value(id, None, now)?;
        for &rev in item.previous.keys() {
            candidate.personal_value(id, Some(rev), now)?;
        }
    }
    verify(&candidate)?;
    File::open(stage.path())?.sync_all()?;
    rustix::fs::renameat_with(
        rustix::fs::CWD,
        stage.path(),
        rustix::fs::CWD,
        &dir,
        rustix::fs::RenameFlags::NOREPLACE,
    )?;
    File::open(parent)?.sync_all()
}

pub(super) fn create(password: &[u8], legacy: Option<&Vault>) -> io::Result<()> {
    check_new_password(password)?;
    install(
        password,
        |path| {
            PersonalVault::create(path.to_owned(), password, |db, key| {
                if let Some(source) = legacy {
                    for id in source.data().api_keys.keys() {
                        let value = source.api_key(id)?.ok_or_else(crypto::invalid)?;
                        let sealed = crypto::seal(key, format!("api-key:{id}").as_bytes(), &value)?;
                        db.api_keys.insert(id.clone(), sealed);
                    }
                }
                Ok(())
            })?;
            Ok(())
        },
        |candidate| {
            if let Some(source) = legacy {
                if candidate.data().api_keys.len() != source.data().api_keys.len() {
                    return Err(crypto::invalid());
                }
                for id in source.data().api_keys.keys() {
                    let original = source.api_key(id)?.ok_or_else(crypto::invalid)?;
                    let copied = candidate.api_key(id)?.ok_or_else(crypto::invalid)?;
                    if original.len() != copied.len() || !openssl::memcmp::eq(&original, &copied) {
                        return Err(crypto::invalid());
                    }
                }
            }
            Ok(())
        },
    )
}

// No timer per item and no extra daemon. Recompute the next absolute
// deadline on edits and on unlock. Reads also enforce the deadline.
async fn expire_passwords(shared: Shared<PersonalData>, changed: Arc<tokio::sync::Notify>) {
    loop {
        let next = shared.lock().await.vault.next_expiry();
        let Some(at) = next else {
            changed.notified().await;
            continue;
        };
        tokio::select! {
            _ = changed.notified() => continue,
            _ = tokio::time::sleep(Duration::from_secs(at.saturating_sub(vault::now()))) => {}
        }
        let mut state = shared.lock().await;
        if state.vault.purge_expired(vault::now()).is_err() {
            let _ = state.seal();
        }
    }
}

fn backup(source: &FilePath, target: &FilePath) -> io::Result<()> {
    if !target.is_absolute() || target.try_exists()? {
        return Err(crypto::invalid());
    }
    let dir = target.parent().ok_or_else(crypto::invalid)?;
    let input = vault::private_file(source, false)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    let limit = 64 * 1024 * 1024;
    let size = io::copy(&mut input.take(limit + 1), &mut file)?;
    if !(1..=limit).contains(&size) {
        return Err(crypto::invalid());
    }
    file.as_file().sync_all()?;
    file.persist_noclobber(target).map_err(|e| e.error)?;
    File::open(dir)?.sync_all()
}

fn start(password: &[u8]) -> io::Result<()> {
    let (mut parent, child) = UnixStream::pair()?;
    parent.set_read_timeout(Some(Duration::from_secs(10)))?;
    parent.set_write_timeout(Some(Duration::from_secs(2)))?;
    let mut service = Command::new(std::env::current_exe()?)
        .arg("personal-service")
        .env_remove("CREDENTIALS_DIRECTORY")
        .stdin(Stdio::from(OwnedFd::from(child)))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut marker = [0; 1];
    let ready = parent
        .write_all(password)
        .and_then(|_| parent.shutdown(Shutdown::Write))
        .and_then(|_| parent.read_exact(&mut marker));
    if ready.is_err() || marker != [1] {
        let _ = service.kill();
        let _ = service.wait();
        return Err(fail("Could not open the personal vault"));
    }
    Ok(())
}

pub(super) fn service() -> io::Result<()> {
    let fd = io::stdin().as_fd().try_clone_to_owned()?;
    let peer = rustix::net::sockopt::socket_peercred(&fd)?;
    if peer.uid != rustix::process::geteuid()
        || !credentials::peer_matches(peer.pid.as_raw_pid() as u32, "neuzot-keyhub")?
    {
        return Err(crypto::invalid());
    }
    let mut socket = UnixStream::from(fd);
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    let mut password = Zeroizing::new(Vec::with_capacity(MAX_KEY + 1));
    (&socket)
        .take((MAX_KEY + 1) as u64)
        .read_to_end(&mut password)?;
    if !valid_password(&password) {
        return Err(crypto::invalid());
    }
    let mut vault = PersonalVault::load(credentials::personal_dir()?, &password)?;
    vault.purge_expired(vault::now())?;
    drop(password);
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?
        .block_on(async {
            let conn = Connection::session().await?;
            let shared = Arc::new(Mutex::new(State::new(vault)));
            session::start(&conn, &shared).await?;
            let changed = Arc::new(tokio::sync::Notify::new());
            tokio::spawn(expire_passwords(shared.clone(), changed.clone()));
            conn.object_server()
                .at(credentials::OBJECT, api::Manager(shared.clone()))
                .await?;
            conn.object_server()
                .at(credentials::OBJECT, api::Personal(shared.clone(), changed))
                .await?;
            let bus = fdo::DBusProxy::new(&conn).await?;
            let mut stream = bus.receive_name_owner_changed().await?;
            request_name(&conn, PERSONAL_BUS).await?;
            socket.write_all(&[1])?;
            drop(socket);
            while let Some(change) = stream.next().await {
                let args = change.args()?;
                if args.name.as_str() == PERSONAL_BUS && args.new_owner.is_none() {
                    break;
                }
            }
            Ok::<_, Error>(())
        })
        .map_err(|_| fail("Personal vault unavailable"))
}

fn unlock(proxy: &zbus::blocking::Proxy<'_>, stdin: bool, personal: bool) -> io::Result<()> {
    let api = zbus::blocking::Proxy::new(
        proxy.connection(),
        proxy.destination().clone(),
        credentials::OBJECT,
        "org.neuzot.KeyHub1",
    )
    .map_err(|_| crypto::invalid())?;
    let epoch: u64 = api.call("Epoch", &()).map_err(|_| crypto::invalid())?;
    let password = if personal || stdin {
        read_password(stdin, false)?
    } else {
        dialog::Form::Password {
            title: UiLanguage::current().pick("앱 키링 열기", "Unlock app keyring"),
        }
        .open(Some(proxy))?
        .secret()?
    };
    credentials::send_value(proxy, "UnlockVault", &epoch.to_string(), &password)
}

fn change_passphrase() -> io::Result<()> {
    let api = credentials::api_endpoint()?;
    let revision: u64 = api
        .call("Revision", &())
        .map_err(|_| fail("Unlock the personal vault first"))?;
    let proxy = credentials::personal_manager(&api)?;
    let mut answer = dialog::Form::Change {
        title: UiLanguage::current().pick("개인 금고 암호 변경", "Change vault passphrase"),
    }
    .open_checked(Some(&proxy), Some(revision), None)?;
    let current = answer.current_secret()?;
    let new = answer.secret()?;
    check_new_password(&new)?;
    let send = |value: &[u8]| -> io::Result<zbus::zvariant::OwnedFd> {
        let (mut source, destination) = UnixStream::pair()?;
        source.set_write_timeout(Some(Duration::from_secs(2)))?;
        source.write_all(value)?;
        source.shutdown(Shutdown::Write)?;
        Ok(OwnedFd::from(destination).into())
    };
    proxy
        .call(
            "ChangePassphrase",
            &(revision, send(&current)?, send(&new)?),
        )
        .map_err(|_| {
            fail("Could not change vault passphrase. Check the current passphrase and vault status")
        })
}

pub(super) fn system_command(args: &[String]) -> io::Result<()> {
    let proxy = credentials::system_manager()?;
    if args == ["lock"] {
        return proxy
            .call("LockVault", &())
            .map_err(|_| fail("System keyring lock failed"));
    }
    if args == ["unlock"] || args == ["unlock", "--stdin"] {
        return unlock(&proxy, args.len() == 2, false);
    }
    Err(crypto::invalid())
}

pub(super) fn command(args: &[String]) -> io::Result<()> {
    use credentials::Status;
    let dir = credentials::personal_dir()?;
    if args == ["status"] {
        let state = match credentials::personal_status() {
            Status::Inactive => "unconfigured",
            Status::Unavailable => "unavailable",
            Status::Locked => "locked",
            Status::Ready(_) => "unlocked",
        };
        println!("{}", serde_json::json!({"personal": state}));
        return Ok(());
    }
    if args == ["change-passphrase"] && credentials::personal_configured()? {
        return change_passphrase();
    }
    if args == ["lock"] {
        if let Status::Locked | Status::Inactive = credentials::personal_status() {
            return Ok(());
        }
        return credentials::personal_endpoint()?
            .call("LockVault", &())
            .map_err(|_| fail("Vault lock failed"));
    }
    if let [op, path] = args
        && op == "backup"
    {
        return backup(&dir.join("vault"), FilePath::new(path));
    }
    let stdin = args.last().is_some_and(|s| s == "--stdin");
    let args = &args[..args.len() - usize::from(stdin)];
    if args == ["unlock"] {
        if matches!(credentials::personal_status(), Status::Ready(_)) {
            return Ok(());
        }
        if !credentials::personal_configured()? {
            return Err(fail("Create a personal vault first"));
        }
        return match credentials::personal_endpoint() {
            Ok(proxy) => unlock(&proxy, stdin, true),
            Err(_) => start(&read_password(stdin, false)?),
        };
    }
    if credentials::personal_configured()? {
        return Err(fail("Personal vault already configured"));
    }
    if let [op, path] = args
        && op == "restore"
        && FilePath::new(path).is_absolute()
    {
        let password = read_password(stdin, false)?;
        install(
            &password,
            |dest| backup(FilePath::new(path), &dest.join("vault")),
            |_| Ok(()),
        )?;
        return Ok(());
    }
    let import = args == ["create", "--import-api"];
    if !import && args != ["create"] {
        return Err(crypto::invalid());
    }
    let system = credentials::system_enabled()?;
    if import && !system {
        return Err(fail("No active legacy KeyHub service"));
    }
    let password = read_password(stdin, true)?;
    // A CLI caller can supply a passphrase without ever opening a window.
    // Check the same unlocked session required by the new service before
    // publishing a vault or changing the credential route.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    // zbus removes the sleep signal match when the lease drops. Keep the
    // reactor entered through cleanup on every return path, including errors.
    let _context = runtime.enter();
    let _lease = runtime.block_on(session::Lease::acquire()).map_err(|_| {
        fail("Cannot observe the unlocked desktop. Log into the updated desktop before creating a vault")
    })?;
    if system {
        let proxy = credentials::system_manager()?;
        let mode = if import { "import" } else { "empty" };
        credentials::send_value(&proxy, "CreateVault", mode, &password).map_err(|_| {
            fail("Unlock the system keyring first. Existing keys require explicit --import-api")
        })?;
    } else {
        create(&password, None)?;
    }
    start(&password)
}

#[cfg(test)]
mod passphrase_tests {
    use super::*;

    #[test]
    fn creation_policy_does_not_lock_out_legacy_vaults() {
        for old in ["old password", "한글네자", "old\tpassword"] {
            assert!(valid_password(old.as_bytes()));
            assert!(check_new_password(old.as_bytes()).is_err());
        }
        assert!(check_new_password(b"x").is_ok());
        assert!(valid_password(b"x"));
        assert!(check_new_password(b"").is_err());
        assert!(check_new_password(b"\xff").is_err());
    }
}
