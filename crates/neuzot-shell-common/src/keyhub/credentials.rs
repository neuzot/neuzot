//! Optional keyring integration. All calls run on workers, never the UI thread.
//! Keep credentials out of serializable settings, command specs and D-Bus bodies.
use crate::{paths, services::ai_backend::is_supported_backend};
use std::{
    env, fs,
    io::{self, Read, Write},
    os::{
        fd::OwnedFd,
        unix::{
            fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
            net::UnixStream,
        },
    },
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use zbus::blocking::{Proxy, connection::Builder, fdo::DBusProxy};
use zeroize::Zeroizing;

pub const BUS: &str = "org.neuzot.KeyHub";
pub const OBJECT: &str = "/org/neuzot/KeyHub";
const IFACE: &str = "org.neuzot.KeyHub1";
pub const MAX_KEY: usize = 4096;
const TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum Status {
    #[default]
    Inactive,
    Unavailable,
    Locked,
    Ready(Vec<String>),
}

impl Status {
    pub fn contains(&self, provider: &str) -> bool {
        matches!(self, Self::Ready(ids) if ids.iter().any(|id| id == provider))
    }
}

fn enabled() -> io::Result<bool> {
    if paths::runtime_dir()
        .join("neuzot-keyhub-switching")
        .try_exists()?
    {
        return Err(denied());
    }
    paths::data_home()
        .join("neuzot/keyhub/enabled")
        .try_exists()
}

fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}

/// Pin the *unique* owner of both service names for the entire exchange. A
/// replacement daemon must be rechecked before it can receive another request.
pub fn endpoint() -> io::Result<Proxy<'static>> {
    let conn = Builder::session()
        .map_err(|_| denied())?
        .method_timeout(TIMEOUT)
        .build()
        .map_err(|_| denied())?;
    let bus = DBusProxy::new(&conn).map_err(|_| denied())?;
    let owner = bus
        .get_name_owner(BUS.try_into().unwrap())
        .map_err(|_| denied())?;
    let secrets = bus
        .get_name_owner("org.freedesktop.secrets".try_into().unwrap())
        .map_err(|_| denied())?;
    if owner != secrets {
        return Err(denied());
    }
    let pid = bus
        .get_connection_unix_process_id(owner.as_ref().into())
        .map_err(|_| denied())?;
    if !peer_matches(pid, "neuzot-keyhub")? {
        return Err(denied());
    }
    Proxy::new_owned(conn, owner, OBJECT, IFACE).map_err(|_| denied())
}

pub fn peer_matches(pid: u32, sibling: &str) -> io::Result<bool> {
    let expected = fs::metadata(env::current_exe()?.with_file_name(sibling))?;
    let actual = fs::metadata(format!("/proc/{pid}/exe"))?;
    Ok(expected.ino() == actual.ino() && expected.dev() == actual.dev())
}

pub fn status() -> Status {
    match enabled() {
        Ok(false) => return Status::Inactive,
        Err(_) => return Status::Unavailable,
        Ok(true) => {}
    }
    match endpoint().and_then(|p| {
        p.call::<_, _, (bool, Vec<String>)>("Status", &())
            .map_err(|_| denied())
    }) {
        Ok((true, _)) => Status::Locked,
        Ok((false, ids)) => Status::Ready(ids),
        Err(_) => Status::Unavailable,
    }
}

pub fn send_value(proxy: &Proxy<'_>, method: &str, id: &str, value: &[u8]) -> io::Result<()> {
    if value.is_empty() || value.len() > MAX_KEY {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let (mut source, destination) = UnixStream::pair()?;
    source.set_write_timeout(Some(TIMEOUT))?;
    source.write_all(value)?;
    source.shutdown(std::net::Shutdown::Write)?;
    let fd = zbus::zvariant::OwnedFd::from(OwnedFd::from(destination));
    proxy.call(method, &(id, fd)).map_err(|_| denied())
}

fn fetch(id: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    if !is_supported_backend(id) || !enabled()? {
        return Ok(None);
    }
    let (reader, writer) = UnixStream::pair()?;
    reader.set_read_timeout(Some(TIMEOUT))?;
    let fd = zbus::zvariant::OwnedFd::from(OwnedFd::from(writer));
    let present: bool = endpoint()?
        .call("Provide", &(id, fd))
        .map_err(|_| denied())?;
    if !present {
        return Ok(None);
    }
    let mut buf = Zeroizing::new(Vec::with_capacity(MAX_KEY + 1));
    reader.take(MAX_KEY as u64 + 1).read_to_end(&mut buf)?;
    if !valid_key(&buf) {
        return Err(denied());
    }
    Ok(Some(buf))
}

pub fn valid_key(value: &[u8]) -> bool {
    !value.is_empty() && value.len() <= MAX_KEY && value.iter().all(u8::is_ascii_graphic)
}

/// Use an independent home for API mode so the user's OAuth profile is untouched.
fn api_home(id: &str, relative: &str, settings: &str) -> io::Result<PathBuf> {
    let home = paths::rice_data_file(&format!("{id}-api-home"));
    let path = home.join(relative);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path.parent().unwrap())?;
    match fs::File::options()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&path)
    {
        Ok(mut file) => file.write_all(settings.as_bytes())?,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            if !path.symlink_metadata()?.is_file() {
                return Err(denied());
            }
            let current: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
            let field = if id == "agy" {
                "/modelProvider"
            } else {
                "/security/auth/selectedType"
            };
            let wanted: serde_json::Value = serde_json::from_str(settings)?;
            if current.pointer(field) != wanted.pointer(field) {
                return Err(denied());
            }
        }
        Err(e) => return Err(e),
    }
    Ok(home)
}

// Bind the command to a concrete installation. In particular, neither a
// relative PATH entry nor a writable shared directory may supply a keyed CLI.
fn trusted(path: &Path, home: &Path, uid: u32) -> bool {
    let Some(base) = [home, Path::new("/usr"), Path::new("/opt")]
        .into_iter()
        .find(|base| path.starts_with(base))
    else {
        return false;
    };
    for component in path.ancestors() {
        let Ok(meta) = component.metadata() else {
            return false;
        };
        if (meta.uid() != uid && meta.uid() != 0) || meta.mode() & 0o022 != 0 {
            return false;
        }
        if component == base {
            return true;
        }
    }
    false
}

fn managed_command(cmd: &Command, id: &str) -> io::Result<Command> {
    if cmd.get_program() != Path::new("stdbuf") || !cmd.get_args().take(3).eq(["-oL", "-eL", id]) {
        return Err(denied());
    }
    let raw = cmd
        .get_envs()
        .find_map(|(name, value)| {
            if name == "PATH" {
                value.map(|v| v.to_owned())
            } else {
                None
            }
        })
        .or_else(|| env::var_os("PATH"))
        .ok_or_else(denied)?;
    let uid = fs::metadata("/proc/self")?.uid();
    let home = paths::home_dir().canonicalize()?;
    let mut search = Vec::new();
    let mut program = None;
    for dir in env::split_paths(&raw) {
        let path = dir.join(id);
        let found = program.is_none()
            && path
                .metadata()
                .is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0);
        let valid = dir.is_absolute() && dir.canonicalize().is_ok_and(|p| trusted(&p, &home, uid));
        if found {
            let absolute = path.canonicalize()?;
            if !valid || !trusted(&absolute, &home, uid) {
                return Err(denied());
            }
            program = Some(absolute);
        }
        if valid {
            search.push(dir);
        }
    }
    let mut bound = Command::new("/usr/bin/stdbuf");
    bound
        .args(["-oL", "-eL"])
        .arg(program.ok_or_else(denied)?)
        .args(cmd.get_args().skip(3));
    if let Some(dir) = cmd.get_current_dir() {
        bound.current_dir(dir);
    }
    for (name, value) in cmd.get_envs() {
        if let Some(value) = value {
            bound.env(name, value);
        } else {
            bound.env_remove(name);
        }
    }
    bound.env("PATH", env::join_paths(search).map_err(|_| denied())?);
    Ok(bound)
}

pub(crate) fn apply(cmd: &mut Command, id: &str) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    let Some(key) = fetch(id)? else {
        return Ok(None);
    };
    *cmd = managed_command(cmd, id)?;
    let variable = match id {
        "gemini" => {
            cmd.env(
                "HOME",
                api_home(
                    id,
                    ".gemini/settings.json",
                    r#"{"security":{"auth":{"selectedType":"gemini-api-key"}}}"#,
                )?,
            );
            "GEMINI_API_KEY"
        }
        "agy" => {
            cmd.env(
                "HOME",
                api_home(
                    id,
                    ".gemini/antigravity-cli/settings.json",
                    r#"{"modelProvider":"gemini"}"#,
                )?,
            );
            "GEMINI_API_KEY"
        }
        "claude" => "ANTHROPIC_API_KEY",
        "codex" => "CODEX_API_KEY",
        _ => return Err(denied()),
    };
    for name in [
        "GEMINI_API_KEY",
        "GOOGLE_API_KEY",
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "CODEX_API_KEY",
        "OPENAI_API_KEY",
        "OPENAI_BASE_URL",
        "ANTHROPIC_BASE_URL",
        "GOOGLE_GEMINI_BASE_URL",
        "GOOGLE_GENAI_USE_VERTEXAI",
        "CLAUDE_CODE_USE_BEDROCK",
        "CLAUDE_CODE_USE_VERTEX",
        "CLAUDE_CODE_USE_FOUNDRY",
        "LD_PRELOAD",
        "CREDENTIALS_DIRECTORY",
    ] {
        cmd.env_remove(name);
    }
    cmd.env(variable, std::str::from_utf8(&key).map_err(|_| denied())?);
    Ok(Some(key))
}
