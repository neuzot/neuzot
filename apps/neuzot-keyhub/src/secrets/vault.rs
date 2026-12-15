//! One encrypted, versioned vault per desktop user. The session collection is
//! excluded from persistence. Item bodies stay sealed even while browsing metadata.
use super::crypto::{self, Bytes, Key, invalid};
use base64::{Engine, engine::general_purpose::STANDARD};
use openssl::sha::sha256;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env,
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

const MAGIC: &[u8] = b"Neuzot KeyHub\x00\x01";
pub(super) const PERSONAL_MAGIC: &[u8] = b"Neuzot Personal Vault\x00\x01";
const MAX_FILE: usize = 64 * 1024 * 1024;
const MAX_SESSION: usize = 8 * 1024 * 1024;
pub const CREDENTIAL: &str = "neuzot-keyhub.password";
pub const SESSION: u64 = 0;
pub const LOGIN: u64 = 1;
pub type Attributes = std::collections::HashMap<String, String>;

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn directory() -> io::Result<PathBuf> {
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".local/share"))
        })
        .ok_or_else(invalid)?;
    Ok(data.join("neuzot/keyhub"))
}

pub(crate) fn check_owner(meta: &fs::Metadata) -> io::Result<()> {
    if meta.uid() != rustix::process::geteuid().as_raw() || meta.mode() & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

pub(crate) fn private_file(path: &Path, create: bool) -> io::Result<File> {
    let f = File::options()
        .read(true)
        .write(create)
        .create(create)
        .mode(0o600)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)?;
    let meta = f.metadata()?;
    check_owner(&meta)?;
    if !meta.is_file() || meta.nlink() != 1 {
        return Err(invalid());
    }
    Ok(f)
}

pub fn credential() -> io::Result<Bytes> {
    let dir = env::var_os("CREDENTIALS_DIRECTORY")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(invalid)?;
    let mut buf = Zeroizing::new(Vec::with_capacity(4097));
    private_file(&dir.join(CREDENTIAL), false)?
        .take(4097)
        .read_to_end(&mut buf)?;
    if buf.is_empty() || buf.len() > 4096 || buf.iter().any(|b| matches!(b, 0 | b'\n' | b'\r')) {
        return Err(invalid());
    }
    Ok(buf)
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Item {
    pub label: String,
    pub attrs: Attributes,
    pub mime: String,
    pub created: u64,
    pub modified: u64,
    #[serde(default)]
    pub imported_content_type: bool,
    body: String,
}

impl Item {
    pub fn new(
        id: u64,
        key: &Key,
        label: String,
        attrs: Attributes,
        mime: String,
        value: &[u8],
    ) -> io::Result<Self> {
        let mut item = Self {
            label,
            attrs,
            mime,
            created: now(),
            modified: now(),
            imported_content_type: false,
            body: String::new(),
        };
        item.set(id, key, value)?;
        Ok(item)
    }

    pub fn matches(&self, query: &Attributes) -> bool {
        query.iter().all(|(k, v)| self.attrs.get(k) == Some(v))
    }

    pub fn set(&mut self, id: u64, key: &Key, value: &[u8]) -> io::Result<()> {
        if value.len() > crypto::MAX_SECRET {
            return Err(invalid());
        }
        self.body = STANDARD.encode(crypto::seal(key, &id.to_be_bytes(), value)?);
        self.modified = now();
        Ok(())
    }

    pub fn value(&self, id: u64, key: &Key) -> io::Result<Bytes> {
        let sealed = STANDARD.decode(&self.body).map_err(|_| invalid())?;
        crypto::open(key, &id.to_be_bytes(), &sealed)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Collection {
    pub label: String,
    pub created: u64,
    pub modified: u64,
    pub items: BTreeMap<u64, Item>,
}
impl Collection {
    pub fn new(label: String) -> Self {
        Self {
            label,
            created: now(),
            modified: now(),
            items: BTreeMap::new(),
        }
    }
}

fn session_collection() -> Collection {
    Collection::new("Session".into())
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Database {
    next_id: u64,
    pub collections: BTreeMap<u64, Collection>,
    pub aliases: BTreeMap<String, u64>,
    // Deliberately outside the collections exported by Secret Service.
    #[serde(default)]
    pub api_keys: BTreeMap<String, Vec<u8>>,
    // Neither these tokens nor their app IDs are Secret Service items.
    #[serde(default)]
    pub portal_keys: BTreeMap<String, Vec<u8>>,
    #[serde(default)]
    pub portal_version: u8,
    #[serde(skip, default = "session_collection")]
    session: Collection,
}

impl Default for Database {
    fn default() -> Self {
        Self {
            next_id: LOGIN + 1,
            collections: BTreeMap::from([(LOGIN, Collection::new("Login".into()))]),
            aliases: BTreeMap::from([("default".into(), LOGIN)]),
            api_keys: BTreeMap::new(),
            portal_keys: BTreeMap::new(),
            portal_version: 1,
            session: session_collection(),
        }
    }
}

impl Database {
    fn check_limits(&self) -> io::Result<()> {
        // Session items are excluded from the persisted file size check.
        let count = self
            .collections
            .values()
            .map(|c| c.items.len())
            .sum::<usize>();
        let bytes = self
            .session
            .items
            .values()
            .map(|item| {
                item.body.len()
                    + item.label.len()
                    + item.mime.len()
                    + item
                        .attrs
                        .iter()
                        .map(|(k, v)| k.len() + v.len())
                        .sum::<usize>()
            })
            .sum::<usize>();
        if bytes > MAX_SESSION
            || self.session.items.len() > 1024
            || count + self.portal_keys.len() > 16384
            || self.collections.len() > 256
            || self.aliases.len() > 256
        {
            return Err(invalid());
        }
        Ok(())
    }
    pub fn next(&mut self) -> io::Result<u64> {
        let value = self.next_id;
        self.next_id = value.checked_add(1).ok_or_else(invalid)?;
        Ok(value)
    }

    pub fn all(&self) -> impl Iterator<Item = (u64, &Collection)> {
        self.collections
            .iter()
            .map(|(&id, item)| (id, item))
            .chain(std::iter::once((SESSION, &self.session)))
    }

    pub fn get(&self, id: u64) -> Option<&Collection> {
        if id == SESSION {
            Some(&self.session)
        } else {
            self.collections.get(&id)
        }
    }

    pub fn change(&mut self, id: u64) -> io::Result<&mut Collection> {
        if id == SESSION {
            return Ok(&mut self.session);
        }
        self.collections.get_mut(&id).ok_or_else(invalid)
    }

    pub fn alias(&self, name: &str) -> Option<u64> {
        if name == "session" {
            Some(SESSION)
        } else {
            self.aliases.get(name).copied()
        }
    }

    pub fn put(
        &mut self,
        key: &Key,
        collection: u64,
        item: ItemInput,
        replace: bool,
    ) -> io::Result<(u64, bool)> {
        let col = self.get(collection).ok_or_else(invalid)?;
        let exact = || col.items.iter().find(|(_, v)| v.attrs == item.attrs);
        let existing = if !replace {
            None
        } else if let Some(found) = exact() {
            Some(found)
        } else if !item.attrs.contains_key("xdg:content-type") {
            // oo7 injects its own MIME attribute. An unmodified libsecret
            // client does not send that extra field on its next store.
            let mut compatible = col.items.iter().filter(|(_, v)| {
                v.imported_content_type
                    && v.attrs.len() == item.attrs.len() + 1
                    && v.attrs.contains_key("xdg:content-type")
                    && v.matches(&item.attrs)
            });
            let first = compatible.next();
            if compatible.next().is_some() {
                return Err(invalid());
            }
            first
        } else {
            None
        }
        .map(|(&id, v)| (id, v.created));
        let (id, created) = match existing {
            Some(old) => old,
            None => (self.next()?, now()),
        };
        let mut record = Item::new(id, key, item.label, item.attrs, item.mime, &item.value)?;
        record.created = created;
        let col = self.change(collection)?;
        col.modified = record.modified;
        col.items.insert(id, record);
        Ok((id, existing.is_none()))
    }
}

pub struct ItemInput {
    pub label: String,
    pub attrs: Attributes,
    pub mime: String,
    pub value: Bytes,
}

// The format and its authenticated header are selected by the Rust type.
// A personal vault has no collections, aliases, portal tokens or session items.
pub trait Records:
    Clone + Serialize + serde::de::DeserializeOwned + Default + Send + Sync + 'static
{
    const HEADER: &'static [u8];
    const PERSONAL: bool;
    fn check(&self) -> io::Result<()>;
    fn opened(&mut self, _key: &Key) -> io::Result<()> {
        self.check()
    }
    fn keys(&self) -> &BTreeMap<String, Vec<u8>>;
    fn keys_mut(&mut self) -> &mut BTreeMap<String, Vec<u8>>;
}

impl Records for Database {
    const HEADER: &'static [u8] = MAGIC;
    const PERSONAL: bool = false;
    fn check(&self) -> io::Result<()> {
        self.check_limits()?;
        if self.collections.contains_key(&SESSION)
            || self
                .aliases
                .values()
                .any(|id| !self.collections.contains_key(id))
        {
            return Err(invalid());
        }
        Ok(())
    }
    fn opened(&mut self, key: &Key) -> io::Result<()> {
        self.check()?;
        match self.portal_version {
            0 => super::portal::separate_legacy_tokens(self, key),
            1 => Ok(()),
            _ => Err(invalid()),
        }
    }
    fn keys(&self) -> &BTreeMap<String, Vec<u8>> {
        &self.api_keys
    }
    fn keys_mut(&mut self) -> &mut BTreeMap<String, Vec<u8>> {
        &mut self.api_keys
    }
}

pub type Vault = Encrypted<Database>;
pub(super) type PersonalVault = Encrypted<super::private::PersonalData>;

pub struct Encrypted<D: Records> {
    dir: PathBuf,
    _lock: File,
    digest: [u8; 32],
    salt: [u8; 16],
    key: Option<Key>,
    data: D,
}

fn take_lock(dir: &Path, create: bool) -> io::Result<File> {
    if create {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() {
        return Err(invalid());
    }
    check_owner(&meta)?;
    let lock = private_file(&dir.join("writer.lock"), true)?;
    lock.try_lock()?;
    Ok(lock)
}

fn read_vault(dir: &Path, magic: &[u8]) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    private_file(&dir.join("vault"), false)?
        .take(MAX_FILE as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_FILE || !bytes.starts_with(magic) {
        return Err(invalid());
    }
    Ok(bytes)
}

impl<D: Records> Encrypted<D> {
    pub fn create(
        dir: PathBuf,
        password: &[u8],
        populate: impl FnOnce(&mut D, &Key) -> io::Result<()>,
    ) -> io::Result<Self> {
        let lock = take_lock(&dir, true)?;
        if dir.join("vault").try_exists()? {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let salt = crypto::random()?;
        let key = crypto::derive(password, &salt)?;
        let mut data = D::default();
        populate(&mut data, &key)?;
        data.check()?;
        let mut vault = Self {
            dir,
            _lock: lock,
            digest: [0; 32],
            salt,
            key: Some(key),
            data,
        };
        vault.digest = vault.write(&vault.data, true)?;
        Ok(vault)
    }

    pub fn load(dir: PathBuf, password: &[u8]) -> io::Result<Self> {
        let magic = D::HEADER;
        let lock = take_lock(&dir, false)?;
        let bytes = read_vault(&dir, magic)?;
        let (salt, blob) = bytes[magic.len()..]
            .split_at_checked(16)
            .ok_or_else(invalid)?;
        let salt = salt.try_into().map_err(|_| invalid())?;
        let key = crypto::derive(password, &salt)?;
        let plain = crypto::open(&key, magic, blob)?;
        let mut data: D = serde_json::from_slice(&plain).map_err(|_| invalid())?;
        data.opened(&key)?;
        Ok(Self {
            dir,
            _lock: lock,
            digest: sha256(&bytes),
            salt,
            key: Some(key),
            data,
        })
    }

    pub fn data(&self) -> &D {
        &self.data
    }

    pub fn locked(&self) -> bool {
        self.key.is_none()
    }

    pub fn lock(&mut self) {
        self.key = None;
        if D::PERSONAL {
            self.data = D::default();
        }
    }

    pub fn unlock(&mut self, password: &[u8]) -> io::Result<()> {
        let bytes = read_vault(&self.dir, D::HEADER)?;
        if sha256(&bytes) != self.digest {
            return Err(invalid());
        }
        let key = crypto::derive(password, &self.salt)?;
        let plain = crypto::open(&key, D::HEADER, &bytes[D::HEADER.len() + 16..])?;
        if D::PERSONAL {
            let data: D = serde_json::from_slice(&plain).map_err(|_| invalid())?;
            data.check()?;
            self.data = data;
        }
        self.key = Some(key);
        Ok(())
    }

    pub fn api_key(&self, provider: &str) -> io::Result<Option<Bytes>> {
        let key = self.key.as_ref().ok_or(io::ErrorKind::PermissionDenied)?;
        let Some(sealed) = self.data.keys().get(provider) else {
            return Ok(None);
        };
        crypto::open(key, format!("api-key:{provider}").as_bytes(), sealed).map(Some)
    }

    /// Publish the new view only once the complete sealed file has replaced the old one.
    pub fn edit<T>(
        &mut self,
        persist: bool,
        f: impl FnOnce(&mut D, &Key) -> io::Result<T>,
    ) -> io::Result<T> {
        let key = self.key.as_ref().ok_or(io::ErrorKind::PermissionDenied)?;
        let mut next = self.data.clone();
        let value = f(&mut next, key)?;
        next.check()?;
        if persist {
            self.digest = self.write(&next, false)?;
        }
        self.data = next;
        Ok(value)
    }

    fn write(&self, data: &D, create: bool) -> io::Result<[u8; 32]> {
        let key = self.key.as_ref().ok_or(io::ErrorKind::PermissionDenied)?;
        let digest = self.publish(data, create, &self.salt, key)?;
        // If directory sync fails the digest guard blocks stale writes.
        File::open(&self.dir)?.sync_all()?;
        Ok(digest)
    }

    fn publish(&self, data: &D, create: bool, salt: &[u8; 16], key: &Key) -> io::Result<[u8; 32]> {
        let serialized = Zeroizing::new(serde_json::to_vec(data).map_err(|_| invalid())?);
        if serialized.len() > MAX_FILE - 128 {
            return Err(invalid());
        }
        let blob = crypto::seal(key, D::HEADER, &serialized)?;
        let encrypted = [D::HEADER, salt, &blob].concat();
        let mut temp = tempfile::NamedTempFile::new_in(&self.dir)?;
        temp.write_all(&encrypted)?;
        temp.as_file().sync_all()?;
        let path = self.dir.join("vault");
        if create {
            temp.persist_noclobber(path).map_err(|e| e.error)?;
        } else {
            if sha256(&read_vault(&self.dir, D::HEADER)?) != self.digest {
                return Err(invalid());
            }
            temp.persist(path).map_err(|e| e.error)?;
        }
        Ok(sha256(&encrypted))
    }
}

impl Vault {
    pub fn value(&self, collection: u64, id: u64) -> io::Result<Bytes> {
        let key = self.key.as_ref().ok_or(io::ErrorKind::PermissionDenied)?;
        let item = self
            .data
            .get(collection)
            .and_then(|c| c.items.get(&id))
            .ok_or_else(invalid)?;
        item.value(id, key)
    }

    pub fn portal_key(&self, app: &str) -> io::Result<Option<Bytes>> {
        let key = self.key.as_ref().ok_or(io::ErrorKind::PermissionDenied)?;
        self.data
            .portal_keys
            .get(app)
            .map(|sealed| {
                let bytes = crypto::open(key, format!("portal:{app}").as_bytes(), sealed)?;
                if bytes.len() != 64 {
                    return Err(invalid());
                }
                Ok(bytes)
            })
            .transpose()
    }
}

impl PersonalVault {
    pub(super) fn change_passphrase(&mut self, current: &[u8], new: &[u8]) -> io::Result<()> {
        super::private::check_new_password(new)?;
        self.reauthenticate(current)?;
        let old = self.key.as_ref().ok_or(invalid())?;
        let salt = crypto::random()?;
        let key = crypto::derive(new, &salt)?;
        let reseal = |context: &[u8], sealed: &mut Vec<u8>| -> io::Result<()> {
            let value = crypto::open(old, context, sealed)?;
            *sealed = crypto::seal(&key, context, &value)?;
            Ok(())
        };
        let mut next = self.data.clone();
        for (provider, sealed) in &mut next.api_keys {
            reseal(format!("api-key:{provider}").as_bytes(), sealed)?;
        }
        for (&id, item) in &mut next.items {
            let context = id.to_be_bytes();
            reseal(&context, &mut item.sealed)?;
            for version in item.previous.values_mut() {
                reseal(&context, &mut version.sealed)?;
            }
        }
        next.check()?;
        let dir = File::open(&self.dir)?;
        let digest = self.publish(&next, false, &salt, &key)?;
        // The rename committed. Keep the live key in sync even if fsync fails.
        self.digest = digest;
        self.salt = salt;
        self.key = Some(key);
        self.data = next;
        dir.sync_all()
    }

    pub(super) fn personal_value(
        &self,
        id: u64,
        previous: Option<u64>,
        now: u64,
    ) -> io::Result<Bytes> {
        let key = self.key.as_ref().ok_or(io::ErrorKind::PermissionDenied)?;
        let item = self.data.items.get(&id).ok_or_else(invalid)?;
        let sealed = match previous {
            Some(version) => {
                &item
                    .previous
                    .get(&version)
                    .filter(|p| now < p.expires)
                    .ok_or_else(invalid)?
                    .sealed
            }
            None => &item.sealed,
        };
        crypto::open(key, &id.to_be_bytes(), sealed)
    }

    pub(super) fn next_expiry(&self) -> Option<u64> {
        self.data
            .items
            .values()
            .flat_map(|i| i.previous.values().map(|v| v.expires))
            .min()
    }

    pub(super) fn purge_expired(&mut self, now: u64) -> io::Result<()> {
        if self.next_expiry().is_some_and(|t| t <= now) {
            self.edit(true, |db, _| {
                for item in db.items.values_mut() {
                    item.previous.retain(|_, version| version.expires > now);
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    pub(super) fn reauthenticate(&self, password: &[u8]) -> io::Result<()> {
        let key = self.key.as_ref().ok_or(io::ErrorKind::PermissionDenied)?;
        let check = crypto::derive(password, &self.salt)?;
        if !openssl::memcmp::eq(&key[..], &check[..]) {
            return Err(invalid());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn item(value: &[u8]) -> ItemInput {
        ItemInput {
            label: "test-label-a340".into(),
            attrs: Attributes::from([("test-entry".into(), "test-metadata-061e".into())]),
            mime: "application/octet-stream".into(),
            value: Zeroizing::new(value.to_vec()),
        }
    }

    #[test]
    fn oversized_session_does_not_displace_existing_data() {
        let mut db = Database::default();
        let key = Zeroizing::new([7; 32]);
        for _ in 0..6 {
            db.put(&key, SESSION, item(&vec![42; crypto::MAX_SECRET]), false)
                .unwrap();
        }
        assert!(db.check_limits().is_err());
        assert!(db.get(LOGIN).unwrap().items.is_empty());
    }

    #[test]
    fn atomic_private_storage_lock_session_and_wrong_password() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("keys");
        let password = b"dummy-fixture-passphrase";
        let mut v = Vault::create(dir.clone(), password, |_, _| Ok(())).unwrap();
        let path = dir.join("vault");
        let original = fs::read(&path).unwrap();
        assert!(Vault::load(dir.clone(), password).is_err());
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        let original_value = b"mock-key-37ad";
        let (id, fresh) = v
            .edit(true, |d, key| d.put(key, LOGIN, item(original_value), true))
            .unwrap();
        assert!(fresh);
        let saved = fs::read(&path).unwrap();
        assert_ne!(saved, original);
        for private in [
            "test-label-a340",
            "mock-key-37ad",
            "test-metadata-061e",
            "dummy-fixture-passphrase",
        ] {
            assert!(
                !saved
                    .windows(private.len())
                    .any(|v| v == private.as_bytes())
            );
        }
        let new_value = b"\0\x01\xff";
        assert_eq!(
            v.edit(true, |d, k| d.put(k, LOGIN, item(new_value), true))
                .unwrap(),
            (id, false)
        );
        let (sid, _) = v
            .edit(false, |d, k| d.put(k, SESSION, item(b"temporary"), false))
            .unwrap();
        v.edit(true, |d, _| {
            d.change(LOGIN)?.label = "changed".into();
            Ok(())
        })
        .unwrap();
        v.lock();
        assert!(v.value(LOGIN, id).is_err());
        assert!(v.edit(true, |_, _| Ok(())).is_err());
        assert!(v.unlock(b"wrong").is_err());
        assert!(v.locked());
        v.unlock(password).unwrap();
        assert_eq!(&*v.value(SESSION, sid).unwrap(), b"temporary");
        drop(v);
        assert!(Vault::create(dir.clone(), password, |_, _| Ok(())).is_err());
        assert!(Vault::load(dir.clone(), b"wrong").is_err());
        let mut v = Vault::load(dir.clone(), password).unwrap();
        assert!(v.value(SESSION, sid).is_err());
        assert_eq!(&*v.value(LOGIN, id).unwrap(), new_value);
        let mut corrupt = fs::read(&path).unwrap();
        *corrupt.last_mut().unwrap() ^= 0x10;
        fs::write(&path, &corrupt).unwrap();
        assert!(
            v.edit(true, |d, _| {
                d.collections.clear();
                Ok(())
            })
            .is_err()
        );
        assert!(v.data().get(LOGIN).is_some());
        assert_eq!(fs::read(&path).unwrap(), corrupt);
        drop(v);
        assert!(Vault::load(dir, password).is_err());
    }

    #[test]
    fn no_follow_no_partial_import_no_public_directories() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("keys");
        let password = b"fixture";
        assert!(Vault::create(dir.clone(), password, |_, _| Err(invalid())).is_err());
        assert!(!dir.join("vault").exists());
        let alias = root.path().join("alias");
        symlink(&dir, &alias).unwrap();
        assert!(Vault::create(alias, password, |_, _| Ok(())).is_err());
        symlink("writer.lock", dir.join("vault")).unwrap();
        assert!(Vault::load(dir.clone(), password).is_err());
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(take_lock(&dir, false).is_err());
    }
}
