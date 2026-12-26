//! Local provider preferences. The settings socket only handles non-secret data.
pub mod credentials;
use crate::{
    config, paths,
    services::ai_backend::{AI_BACKENDS, is_supported_backend},
};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    io::{self, Read, Write},
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        net::UnixStream,
    },
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub online: bool,
    pub chat: String,
    pub translation: String,
    pub providers: Vec<Provider>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub installed: bool,
}
#[derive(Serialize, Deserialize)]
pub enum Request {
    Status,
    Chat(String),
    Translation(String),
    Login(String),
}

pub fn socket_path() -> io::Result<PathBuf> {
    let path = env::var_os("NEUZOT_KEYHUB_SOCKET")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| paths::runtime_dir().join("neuzot-keyhub.sock"));
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let dir = fs::metadata(parent)?;
    if dir.uid() != fs::metadata("/proc/self")?.uid() || dir.mode() & 0o022 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(path)
}

pub fn config_path() -> PathBuf {
    paths::config_path("keyhub.json")
}

pub fn translation_backend() -> String {
    let saved = fs::read(config_path())
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    saved
        .as_ref()
        .and_then(|v| v["translation"].as_str())
        .filter(|id| is_supported_backend(id))
        .map(str::to_owned)
        .unwrap_or_else(|| {
            let cfg = config::load_app_config();
            cfg.translate
                .legacy_backend
                .filter(|id| is_supported_backend(id))
                .unwrap_or(cfg.ai.backend)
        })
}

pub fn local_snapshot() -> Snapshot {
    let path = env::var_os("PATH").unwrap_or_default();
    let providers = AI_BACKENDS
        .into_iter()
        .map(|(id, name)| {
            let installed = env::split_paths(&path)
                .chain((id == "codex").then(|| paths::data_home().join("fnm/aliases/default/bin")))
                .any(|dir| {
                    fs::metadata(dir.join(id))
                        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                });
            Provider {
                id: id.into(),
                name: name.into(),
                installed,
            }
        })
        .collect();
    Snapshot {
        online: false,
        chat: config::load_app_config().ai.backend,
        translation: translation_backend(),
        providers,
    }
}

fn connect() -> io::Result<UnixStream> {
    let path = socket_path()?;
    match UnixStream::connect(&path) {
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) => {}
        result => return result,
    }
    let mut child = Command::new(env::current_exe()?.with_file_name("neuzot-keyhub"))
        .arg("serve")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    for _ in 0..20 {
        thread::sleep(Duration::from_millis(5));
        if let Ok(s) = UnixStream::connect(&path) {
            return Ok(s);
        }
    }
    Err(io::ErrorKind::TimedOut.into())
}

fn request(req: Request) -> Result<Snapshot, String> {
    let exchange = || -> io::Result<Result<Snapshot, String>> {
        let mut s = connect()?;
        let timeout = Some(Duration::from_millis(180));
        s.set_write_timeout(timeout)?;
        s.set_read_timeout(timeout)?;
        s.write_all(&serde_json::to_vec(&req)?)?;
        s.shutdown(std::net::Shutdown::Write)?;
        Ok(serde_json::from_reader(s.take(8192))?)
    };
    exchange().map_err(|_| "느좃키허브에 연결할 수 없습니다".to_owned())?
}
pub fn snapshot() -> Snapshot {
    request(Request::Status).unwrap_or_else(|_| local_snapshot())
}
pub fn set_chat(id: &str) -> Result<(), String> {
    request(Request::Chat(id.into())).map(drop)
}
pub fn set_translation(id: &str) -> Result<(), String> {
    request(Request::Translation(id.into())).map(drop)
}
pub fn login(id: &str) -> Result<(), String> {
    request(Request::Login(id.into())).map(drop)
}
