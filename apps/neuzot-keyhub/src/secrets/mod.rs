//! A long-lived Secret Service has its own entry point and lifetime. The drawer
//! settings socket must never start this service or receive credentials.
mod api;
mod collection;
mod crypto;
mod dialog;
mod item;
mod migration;
mod portal;
mod private;
mod prompt;
mod service;
mod session;
pub(crate) mod vault;

use collection::CollectionObject;
use crypto::{Bytes, Transport};
use futures_util::StreamExt;
use item::ItemObject;
use prompt::{Pending, Prompt};
use service::{Service, Session};
use std::{collections::HashMap, io, sync::Arc};
use tokio::sync::Mutex;
use vault::{Attributes, Database, LOGIN, SESSION, Vault};
use zbus::{
    Connection, DBusError, fdo, interface,
    message::Header,
    object_server::SignalEmitter,
    zvariant::{OwnedObjectPath as Path, OwnedValue, Value},
};
use zeroize::Zeroizing;

const BUS: &str = "org.freedesktop.secrets";
const ROOT: &str = "/org/freedesktop/secrets";
const COLLECTION: &str = "org.freedesktop.Secret.Collection";
const ITEM: &str = "org.freedesktop.Secret.Item";
const SERVICE: &str = "org.freedesktop.Secret.Service";
const API: &str = "org.neuzot.KeyHub";
const PORTAL: &str = "org.freedesktop.impl.portal.desktop.neuzot_keyhub";
type Props = HashMap<String, OwnedValue>;
type WireSecret = (Path, Vec<u8>, Vec<u8>, String);
type Shared<D = Database> = Arc<Mutex<State<D>>>;
type Result<T> = std::result::Result<T, Error>;

// Messages deliberately exclude caller-supplied labels, attributes and values.
#[derive(Debug)]
enum Error {
    IsLocked,
    NoSession,
    NoSuchObject,
    InvalidArgs,
    NotSupported,
    AccessDenied,
    LimitsExceeded,
    Failed,
}

// Always include a human-readable string body for GDBus/libsecret.
impl DBusError for Error {
    fn name(&self) -> zbus::names::ErrorName<'_> {
        match self {
            Self::IsLocked => "org.freedesktop.Secret.Error.IsLocked",
            Self::NoSession => "org.freedesktop.Secret.Error.NoSession",
            Self::NoSuchObject => "org.freedesktop.Secret.Error.NoSuchObject",
            Self::InvalidArgs => "org.freedesktop.DBus.Error.InvalidArgs",
            Self::NotSupported => "org.freedesktop.DBus.Error.NotSupported",
            Self::AccessDenied => "org.freedesktop.DBus.Error.AccessDenied",
            Self::LimitsExceeded => "org.freedesktop.DBus.Error.LimitsExceeded",
            Self::Failed => "org.freedesktop.DBus.Error.Failed",
        }
        .try_into()
        .expect("static D-Bus error name")
    }

    fn description(&self) -> Option<&str> {
        Some(match self {
            Self::IsLocked => "Keyring is locked",
            Self::NoSession => "No session for this connection",
            Self::NoSuchObject => "Unknown keyring object",
            Self::InvalidArgs => "Invalid keyring request",
            Self::NotSupported => "Unsupported session algorithm",
            Self::AccessDenied => "Keyring access denied",
            Self::LimitsExceeded => "Keyring limit reached",
            Self::Failed => "KeyHub operation failed",
        })
    }

    fn create_reply(&self, call: &Header<'_>) -> zbus::Result<zbus::Message> {
        zbus::Message::error(call, self.name())?.build(&self.description().unwrap_or_default())
    }
}

impl From<io::Error> for Error {
    fn from(_: io::Error) -> Self {
        Self::Failed
    }
}
impl From<zbus::Error> for Error {
    fn from(_: zbus::Error) -> Self {
        Self::Failed
    }
}

impl From<Error> for fdo::Error {
    fn from(e: Error) -> Self {
        match e {
            Error::IsLocked | Error::AccessDenied => Self::AccessDenied("Keyring locked".into()),
            Error::InvalidArgs => Self::InvalidArgs("Invalid property".into()),
            Error::NoSuchObject => Self::UnknownObject("Unknown object".into()),
            _ => Self::Failed("KeyHub operation failed".into()),
        }
    }
}

fn owner<'a>(h: &'a Header<'_>) -> Result<&'a str> {
    h.sender().map(|n| n.as_str()).ok_or(Error::AccessDenied)
}

fn path(s: impl AsRef<str>) -> Path {
    // Only fixed literals, validated aliases and unsigned IDs reach this function.
    Path::try_from(s.as_ref()).expect("valid internal object path")
}
fn none() -> Path {
    path("/")
}
fn collection_path(id: u64) -> Path {
    let name = match id {
        LOGIN => "login".into(),
        SESSION => "session".into(),
        n => format!("c{n}"),
    };
    path(format!("{ROOT}/collection/{name}"))
}
fn item_path(cid: u64, id: u64) -> Path {
    path(format!("{}/{id}", collection_path(cid)))
}
fn alias_path(alias: &str) -> Path {
    path(format!("{ROOT}/aliases/{alias}"))
}

fn valid_alias(alias: &str) -> bool {
    !alias.is_empty()
        && alias.len() <= 128
        && alias
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn valid_attrs(attrs: &Attributes) -> bool {
    attrs.len() <= 256
        && attrs
            .iter()
            .all(|(name, value)| name.len() <= 1024 && value.len() <= 16384)
        && attrs
            .iter()
            .map(|(name, value)| name.len() + value.len())
            .sum::<usize>()
            <= 65536
}

fn label(props: &mut Props, iface: &str) -> Result<Option<String>> {
    let value = props.remove(&format!("{iface}.Label"));
    value
        .map(|v| {
            String::try_from(v)
                .ok()
                .filter(|s| s.len() <= 4096)
                .ok_or(Error::InvalidArgs)
        })
        .transpose()
}

fn collection_id(db: &Database, p: &Path) -> Option<u64> {
    if let Some(alias) = p.as_str().strip_prefix("/org/freedesktop/secrets/aliases/") {
        return db.alias(alias);
    }
    db.all()
        .map(|(id, _)| id)
        .find(|&id| collection_path(id) == *p)
}
fn item_id(db: &Database, p: &Path) -> Option<(u64, u64)> {
    let (collection, number) = p.as_str().rsplit_once('/')?;
    let cid = collection_id(db, &Path::try_from(collection).ok()?)?;
    let id = number.parse().ok()?;
    (db.get(cid)?.items.contains_key(&id) && item_path(cid, id) == *p).then_some((cid, id))
}

fn search(col: &vault::Collection, cid: u64, attrs: &Attributes) -> Vec<Path> {
    col.items
        .iter()
        .filter(|(_, item)| item.matches(attrs))
        .map(|(&id, _)| item_path(cid, id))
        .collect()
}

struct Client {
    owner: String,
    transport: Transport,
}
struct State<D: vault::Records = Database> {
    vault: vault::Encrypted<D>,
    serial: u64,
    sessions: HashMap<Path, Client>,
    prompts: HashMap<Path, Pending>,
    generation: u64,
    access: tokio::sync::watch::Sender<bool>,
}

impl<D: vault::Records> State<D> {
    fn new(vault: vault::Encrypted<D>) -> Self {
        Self {
            vault,
            serial: 0,
            sessions: HashMap::new(),
            prompts: HashMap::new(),
            generation: 0,
            access: tokio::sync::watch::channel(false).0,
        }
    }
    fn next(&mut self, kind: &str) -> Path {
        self.serial += 1;
        path(format!("{ROOT}/{kind}/{}", self.serial))
    }
    fn unlocked(&self) -> Result<()> {
        if self.vault.locked() {
            Err(Error::IsLocked)
        } else {
            Ok(())
        }
    }
}

impl State {
    fn session(&self, p: &Path, owner: &str) -> Result<&Transport> {
        self.sessions
            .get(p)
            .filter(|session| session.owner == owner)
            .map(|s| &s.transport)
            .ok_or(Error::NoSession)
    }
    fn decode(&self, secret: WireSecret, sender: &str) -> Result<(String, Bytes)> {
        let (session, iv, data, mime) = secret;
        let data = Zeroizing::new(data);
        if mime.len() > 1024 {
            return Err(Error::InvalidArgs);
        }
        let plaintext = self
            .session(&session, sender)?
            .decode(&iv, data)
            .map_err(|_| Error::InvalidArgs)?;
        Ok((mime, plaintext))
    }
    fn encode(&self, cid: u64, id: u64, p: &Path, sender: &str) -> Result<WireSecret> {
        let transport = self.session(p, sender)?;
        self.unlocked()?;
        let item = self
            .vault
            .data()
            .get(cid)
            .and_then(|col| col.items.get(&id))
            .ok_or(Error::NoSuchObject)?;
        let (iv, data) = transport.encode(&self.vault.value(cid, id)?)?;
        Ok((p.clone(), iv, data, item.mime.clone()))
    }
}

// Invalidate cached properties without rebroadcasting lookup metadata.
async fn invalidate(conn: &Connection, p: &Path, interface: &str, fields: &[&str]) {
    let _ = conn
        .emit_signal(
            None::<&str>,
            p,
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &(interface, HashMap::<&str, Value<'_>>::new(), fields),
        )
        .await;
}

async fn disconnect(conn: &Connection, shared: &Shared, sender: &str) {
    let mut state = shared.lock().await;
    let closed: Vec<_> = state
        .sessions
        .iter()
        .filter(|(_, s)| s.owner == sender)
        .map(|(p, _)| p.clone())
        .collect();
    let dismissed: Vec<_> = state
        .prompts
        .iter()
        .filter(|(_, p)| p.owner == sender)
        .map(|(p, _)| p.clone())
        .collect();
    for p in closed {
        state.sessions.remove(&p);
        let _ = conn.object_server().remove::<Session, _>(p).await;
    }
    for p in dismissed {
        state.prompts.remove(&p);
        let _ = conn.object_server().remove::<Prompt, _>(p).await;
    }
}

async fn request_name(conn: &Connection, name: &'static str) -> Result<()> {
    use fdo::{RequestNameFlags, RequestNameReply};
    let reply = conn
        .request_name_with_flags(name, RequestNameFlags::DoNotQueue.into())
        .await?;
    if !matches!(reply, RequestNameReply::PrimaryOwner) {
        return Err(Error::Failed);
    }
    Ok(())
}

async fn run(vault: Vault) -> Result<()> {
    let conn = Connection::session().await?;
    let shared = Arc::new(Mutex::new(State::new(vault)));
    session::start(&conn, &shared).await?;
    let bus = fdo::DBusProxy::new(&conn).await?;
    let mut changes = bus.receive_name_owner_changed().await?;
    let server = conn.object_server();
    server.at(ROOT, Service(shared.clone())).await?;
    server
        .at(
            neuzot_shell_common::keyhub::credentials::OBJECT,
            api::Manager(shared.clone()),
        )
        .await?;
    server
        .at(
            neuzot_shell_common::keyhub::credentials::OBJECT,
            api::System(shared.clone()),
        )
        .await?;
    server
        .at(portal::DESKTOP, portal::Portal(shared.clone()))
        .await?;
    {
        let state = shared.lock().await;
        for (cid, col) in state.vault.data().all() {
            CollectionObject::register(&conn, &shared, cid).await?;
            for &id in col.items.keys() {
                ItemObject::register(&conn, &shared, cid, id).await?;
            }
        }
        for name in state
            .vault
            .data()
            .aliases
            .keys()
            .map(String::as_str)
            .chain(["session"])
        {
            CollectionObject::register_alias(&conn, &shared, name).await?;
        }
    }
    request_name(&conn, API).await?;
    request_name(&conn, PORTAL).await?;
    request_name(&conn, BUS).await?;
    while let Some(change) = changes.next().await {
        let args = change.args()?;
        if args.name.as_str().starts_with(':') && args.new_owner.is_none() {
            disconnect(&conn, &shared, args.name.as_str()).await;
        }
    }
    Err(Error::Failed)
}

pub fn command(args: &[String]) -> io::Result<()> {
    if args.first().is_some_and(|arg| arg == "api") {
        return api::command(&args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "vault") {
        return private::command(&args[1..]);
    }
    if args.first().is_some_and(|arg| arg == "keyring") {
        return private::system_command(&args[1..]);
    }
    if args == ["personal-service"] {
        return private::service();
    }
    let dir = vault::directory()?;
    let password = vault::credential()?;
    match args.first().map(String::as_str) {
        Some("init") if args.len() == 1 => {
            Vault::create(dir, &password, |_, _| Ok(()))?;
            Ok(())
        }
        Some("init") if args == ["init", "--from-oo7"] => migration::import(dir, &password),
        Some("verify") if args.len() == 1 => {
            let vault = Vault::load(dir, &password)?;
            let mut count = 0;
            for (cid, col) in vault.data().all() {
                for &id in col.items.keys() {
                    vault.value(cid, id)?;
                    count += 1;
                }
            }
            for app in vault.data().portal_keys.keys() {
                vault.portal_key(app)?;
                count += 1;
            }
            for id in vault.data().api_keys.keys() {
                vault.api_key(id)?;
            }
            println!(
                "Verified {count} persistent items and {} provider keys",
                vault.data().api_keys.len()
            );
            Ok(())
        }
        Some("secrets") if args.len() == 1 => {
            let vault = Vault::load(dir, &password)?;
            drop(password);
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()?
                .block_on(run(vault))
                .map_err(|_| io::Error::other("KeyHub Secret Service unavailable"))
        }
        _ => Err(io::ErrorKind::InvalidInput.into()),
    }
}
