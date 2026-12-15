//! Offline oo7 import. Only the packaged reader sees the old unlock credential.
//! It operates inside a throwaway home and an activation-free private bus.
use super::{
    crypto::{self, Key, invalid},
    vault::Collection,
    *,
};
use std::{
    collections::{BTreeMap, HashSet},
    env, fs,
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path as FilePath, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use zbus::blocking::{
    Connection as BlockingConnection, Proxy, connection::Builder, fdo::DBusProxy,
};
use zvariant::serialized::{Context, Data, Format};

const READER: &str = "/usr/libexec/oo7-daemon";
const HEADER: &[u8] = b"GnomeKeyring\n\r\0\n\x01\x00";
const MAX_INPUT: usize = 64 * 1024 * 1024;
type EncryptedRecords = Vec<(HashMap<String, Vec<u8>>, Vec<u8>)>;
type FileBody = (u32, Vec<u8>, u32, u64, u32, EncryptedRecords);
type Counts = BTreeMap<String, usize>;

// Inspect only the outer envelope, never reimplement oo7's decryption. A wrong
// credential or a damaged item must not turn into a successful empty import.
fn record_count(bytes: &[u8]) -> io::Result<usize> {
    let body = bytes.strip_prefix(HEADER).ok_or_else(invalid)?;
    let data = Data::new(body, Context::new(Format::GVariant, zvariant::LE, 0));
    let ((n, salt, rounds, _, _, records), size) =
        data.deserialize::<FileBody>().map_err(|_| invalid())?;
    if size != body.len()
        || n as usize != salt.len()
        || n == 0
        || rounds == 0
        || records
            .iter()
            .any(|(_, blob)| blob.len() < 64 || !blob.len().is_multiple_of(16))
    {
        return Err(invalid());
    }
    Ok(records.len())
}

fn snapshot(source: &FilePath, backup: &FilePath, copy: &FilePath) -> io::Result<Counts> {
    let uid = rustix::process::geteuid().as_raw();
    for dir in [source.parent().ok_or_else(invalid)?, source] {
        let meta = dir.symlink_metadata()?;
        if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o022 != 0 {
            return Err(invalid());
        }
    }
    fs::create_dir_all(copy)?;
    let mut counts = Counts::new();
    let mut remaining = MAX_INPUT;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let name = entry.file_name().into_string().map_err(|_| invalid())?;
        let id = name
            .strip_suffix(".keyring")
            .filter(|s| !s.is_empty())
            .ok_or_else(invalid)?;
        if id == "session" || counts.len() >= 256 {
            return Err(invalid());
        }
        let src = fs::File::options()
            .read(true)
            .custom_flags(
                (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
            )
            .open(entry.path())?;
        let meta = src.metadata()?;
        if !meta.is_file() || meta.uid() != uid || meta.nlink() != 1 || meta.mode() & 0o022 != 0 {
            return Err(invalid());
        }
        let mut bytes = Vec::new();
        src.take(remaining as u64 + 1).read_to_end(&mut bytes)?;
        remaining = remaining.checked_sub(bytes.len()).ok_or_else(invalid)?;
        counts.insert(id.to_owned(), record_count(&bytes)?);
        for dest in [backup, copy] {
            let mut file = fs::File::options()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(dest.join(&name))?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
    }
    if !counts.contains_key("login") {
        return Err(invalid());
    }
    fs::File::open(backup)?.sync_all()?;
    Ok(counts)
}

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn command(bin: &str, home: &FilePath) -> Command {
    let mut cmd = Command::new(bin);
    cmd.env_clear()
        .current_dir(home)
        .env("HOME", home)
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_RUNTIME_DIR", home)
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "C.UTF-8")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

fn wait_for(process: &mut Process, ready: impl Fn() -> bool) -> io::Result<()> {
    let end = Instant::now() + Duration::from_secs(10);
    while !ready() {
        if process.0.try_wait()?.is_some() || Instant::now() > end {
            return Err(io::Error::other("Private oo7 reader unavailable"));
        }
        thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}

fn read_snapshot(home: &FilePath, counts: Counts, db: &mut Database, key: &Key) -> io::Result<()> {
    let address = format!("unix:path={}/bus", home.display());
    let config = home.join("bus.conf");
    fs::write(
        &config,
        format!(
            r#"<busconfig>
      <type>session</type><listen>{address}</listen><auth>EXTERNAL</auth>
      <policy context="default"><allow own="*"/><allow send_destination="*"/>
      <allow receive_sender="*"/></policy></busconfig>"#
        ),
    )?;
    let mut daemon = Process(
        command("/usr/bin/dbus-daemon", home)
            .arg("--nofork")
            .arg("--config-file")
            .arg(&config)
            .spawn()?,
    );
    wait_for(&mut daemon, || home.join("bus").exists())?;
    let conn = Builder::address(address.as_str())
        .and_then(|builder| builder.method_timeout(Duration::from_secs(5)).build())
        .map_err(|_| invalid())?;
    let bus = DBusProxy::new(&conn).map_err(|_| invalid())?;
    let creds = env::var_os("CREDENTIALS_DIRECTORY").ok_or_else(invalid)?;
    if !FilePath::new(&creds)
        .join("oo7.keyring-encryption-password")
        .is_file()
    {
        return Err(io::Error::other("Missing oo7 unlock credential"));
    }
    let mut reader = Process(
        command(READER, home)
            .env("DBUS_SESSION_BUS_ADDRESS", address)
            .env("CREDENTIALS_DIRECTORY", creds)
            .spawn()?,
    );
    let pid = reader.0.id();
    wait_for(&mut reader, || {
        bus.get_connection_unix_process_id(BUS.try_into().unwrap())
            .ok()
            == Some(pid)
    })?;
    let name = bus
        .get_name_owner(BUS.try_into().unwrap())
        .map_err(|_| invalid())?;
    if bus
        .get_connection_unix_process_id(name.as_ref().into())
        .ok()
        != Some(pid)
    {
        return Err(invalid());
    }
    transfer(&conn, name.as_str(), counts, db, key)
        .map_err(|_| io::Error::other("Incomplete or locked oo7 snapshot"))
}

fn transfer(
    conn: &BlockingConnection,
    sender: &str,
    mut counts: Counts,
    db: &mut Database,
    key: &Key,
) -> Result<()> {
    let service = Proxy::new(conn, sender, ROOT, SERVICE)?;
    let default: Path = service.call("ReadAlias", &("default",))?;
    let all: Vec<Path> = service.get_property("Collections")?;
    let (exchange, public) = crypto::Exchange::new().map_err(|_| Error::Failed)?;
    let (peer, session): (OwnedValue, Path) =
        service.call("OpenSession", &(crypto::DH, Value::from(public)))?;
    let cipher = exchange.agree(&Vec::<u8>::try_from(peer).map_err(|_| Error::Failed)?)?;
    let mut default_id = None;
    let mut visited = HashSet::new();
    for path in all {
        if path == collection_path(SESSION) {
            continue;
        }
        let collection = Proxy::new(conn, sender, &path, COLLECTION)?;
        let label: String = collection.get_property("Label")?;
        let name = path.as_str().rsplit('/').next().ok_or(Error::Failed)?;
        let expected = counts
            .remove(name)
            .or_else(|| counts.remove(&label))
            .ok_or(Error::Failed)?;
        let items: Vec<Path> = collection.get_property("Items")?;
        if expected != items.len()
            || collection.get_property::<bool>("Locked")?
            || label.len() > 4096
        {
            return Err(Error::Failed);
        }
        let cid = if path == collection_path(LOGIN) {
            LOGIN
        } else {
            db.next()?
        };
        if path == default {
            default_id = Some(cid);
        }
        let mut next = Collection::new(label);
        next.created = collection.get_property("Created")?;
        next.modified = collection.get_property("Modified")?;
        for item_path in items {
            if !visited.insert(item_path.clone()) {
                return Err(Error::Failed);
            }
            let proxy = Proxy::new(conn, sender, &item_path, ITEM)?;
            let label: String = proxy.get_property("Label")?;
            let attrs: Attributes = proxy.get_property("Attributes")?;
            if !valid_attrs(&attrs) || label.len() > 4096 || proxy.get_property::<bool>("Locked")? {
                return Err(Error::Failed);
            }
            let ((returned, iv, ciphertext, mime),): (WireSecret,) =
                proxy.call("GetSecret", &(&session,))?;
            if session != returned || mime.len() > 1024 {
                return Err(Error::Failed);
            }
            let value = cipher.decode(&iv, Zeroizing::new(ciphertext))?;
            let id = db.next()?;
            let mut item = vault::Item::new(id, key, label, attrs, mime, &value)?;
            item.imported_content_type = item.attrs.contains_key("xdg:content-type");
            item.created = proxy.get_property("Created")?;
            item.modified = proxy.get_property("Modified")?;
            if !openssl::memcmp::eq(&item.value(id, key)?, &value) {
                return Err(Error::Failed);
            }
            next.items.insert(id, item);
        }
        db.collections.insert(cid, next);
    }
    if !counts.is_empty() {
        return Err(Error::Failed);
    }
    db.aliases
        .insert("default".into(), default_id.ok_or(Error::Failed)?);
    Ok(())
}

pub(super) fn import(dir: PathBuf, password: &[u8]) -> io::Result<()> {
    let source = neuzot_shell_common::paths::data_home().join("keyrings/v1");
    let backup = dir.join("oo7-backup");
    if backup.try_exists()? {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let vault = Vault::create(dir.clone(), password, |db, key| {
        let saved = tempfile::tempdir_in(&dir)?;
        // Fixed parent avoids environment-controlled D-Bus address syntax.
        let scratch = tempfile::tempdir_in("/tmp")?;
        let counts = snapshot(
            &source,
            saved.path(),
            &scratch.path().join("data/keyrings/v1"),
        )?;
        read_snapshot(scratch.path(), counts, db, key)?;
        portal::separate_legacy_tokens(db, key)?;
        rustix::fs::renameat_with(
            rustix::fs::CWD,
            saved.path(),
            rustix::fs::CWD,
            &backup,
            rustix::fs::RenameFlags::NOREPLACE,
        )?;
        Ok(())
    })?;
    let total = vault
        .data()
        .collections
        .values()
        .map(|c| c.items.len())
        .sum::<usize>()
        + vault.data().portal_keys.len();
    println!("Imported {total} persistent items from an encrypted oo7 snapshot");
    Ok(())
}
