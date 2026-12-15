//! The short-lived settings socket and the system keyring have separate entry points.
mod secrets;
mod transition;
use neuzot_shell_common::{
    config,
    keyhub::{self, Request, Snapshot},
    paths,
    services::ai_backend::try_spawn_auth_terminal,
};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, Read, Write},
    os::unix::{
        fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    time::{Duration, Instant},
};

fn update(path: PathBuf, change: impl FnOnce(&mut Value) -> io::Result<()>) -> io::Result<()> {
    let mut data = match fs::read(&path) {
        Ok(b) => serde_json::from_slice::<Value>(&b)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e),
    };
    if !data.is_object() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    change(&mut data)?;
    fs::create_dir_all(path.parent().unwrap())?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::File::options()
        .create_new(true)
        .mode(0o600)
        .write(true)
        .open(&temp)?;
    let result = file
        .write_all(&serde_json::to_vec_pretty(&data)?)
        .and_then(|_| fs::rename(&temp, &path));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn handle(req: Request) -> Result<Snapshot, String> {
    let mut state = keyhub::local_snapshot();
    state.online = true;
    let id = match &req {
        Request::Status => return Ok(state),
        Request::Chat(id) | Request::Translation(id) | Request::Login(id) => id,
    };
    if !state.providers.iter().any(|p| p.id == *id && p.installed) {
        return Err("해당 CLI가 설치되어 있지 않습니다".into());
    }
    let save_translation = |id: &str| {
        update(paths::rice_config_file("keyhub.json"), |v| {
            v["translation"] = json!(id);
            Ok(())
        })
    };
    let failed = "설정을 저장할 수 없습니다";
    match &req {
        Request::Chat(_) => {
            // Preserve the previous translation choice when splitting legacy shared settings.
            if !paths::rice_config_file("keyhub.json")
                .try_exists()
                .map_err(|_| failed)?
            {
                save_translation(&state.translation).map_err(|_| failed)?;
            }
            update(config::config_path(), |v| {
                serde_json::from_value::<config::AppConfig>(v.clone())?;
                v.as_object_mut().unwrap().remove("cliBackend");
                v["ai"]["backend"] = json!(id);
                v["ai_backend_legacy"] = json!(id);
                Ok(())
            })
            .map_err(|_| failed)?;
            state.chat = id.clone();
        }
        Request::Translation(_) => {
            save_translation(id).map_err(|_| failed)?;
            state.translation = id.clone();
        }
        Request::Login(_) => {
            try_spawn_auth_terminal(id).map_err(|_| "로그인 터미널을 열 수 없습니다")?
        }
        Request::Status => unreachable!(),
    }
    Ok(state)
}

fn serve_one(mut stream: UnixStream) -> io::Result<()> {
    let timeout = Some(Duration::from_millis(150));
    stream.set_read_timeout(timeout)?;
    stream.set_write_timeout(timeout)?;
    let req = serde_json::from_reader((&stream).take(1024))?;
    stream.write_all(&serde_json::to_vec(&handle(req))?)
}

fn main() -> io::Result<()> {
    let result = command();
    if result
        .as_ref()
        .is_err_and(|e| e.kind() == io::ErrorKind::Interrupted)
    {
        std::process::exit(2);
    }
    result
}

fn command() -> io::Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.is_empty() || args == ["--help"] || args == ["-h"] {
        println!(
            "Neuzot KeyHub
  serve                                   Start the settings socket
  vault status | lock | unlock [--stdin]  Inspect, lock or open the personal vault
  vault create [--import-api] [--stdin]   Create without switching the system keyring
  vault change-passphrase                 Change the unlocked personal vault passphrase
  vault backup PATH                       Copy the encrypted vault to a new absolute path
  vault restore PATH [--stdin]            Verify and restore into an unconfigured profile
  keyring lock | unlock [--stdin]         Manage only the active KeyHub system keyring
  api status | unlock                     Inspect or unlock the selected AI key store
  api set ID [--stdin]                    Store a provider key (masked by default)
  api delete ID [--yes]                   Delete a provider key
  api personal add password|token [--stdin]
  api personal edit ID:REV [--stdin --keep-days DAYS]
  api personal view ID:REV [PREVIOUS_REV]  Reauthenticate before viewing
  api personal remove ID:REV               Confirm deletion in a native window
  transition status                       Inspect the transition journal
  transition prepare [--empty]            Prepare without switching services
  transition refresh --confirm            Archive the old snapshot and re-import
  transition activate --confirm           Switch Secret Service and the portal
  transition rollback --confirm           Restore the previous provider
  transition reseal --confirm             Recover the local encrypted credential

Provider IDs: gemini, agy, claude, codex. Never pass a key as an argument."
        );
        return Ok(());
    }
    if args.first().is_some_and(|arg| arg == "transition") {
        return transition::command(&args[1..]);
    }
    if args != ["serve"] {
        return secrets::command(&args);
    }
    let path = keyhub::socket_path()?;
    let uid = fs::metadata("/proc/self")?.uid();
    let lock = fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path.with_extension("lock"))?;
    lock.try_lock()?;
    if let Ok(meta) = path.symlink_metadata() {
        if !meta.file_type().is_socket() || meta.uid() != uid {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        fs::remove_file(&path)?;
    }
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    let mut last = Instant::now();
    while last.elapsed() < Duration::from_secs(60) && path.exists() {
        // Block on socket activity, periodically checking for profile teardown.
        let mut fds = [PollFd::new(&listener, PollFlags::IN)];
        if poll(
            &mut fds,
            Some(&Timespec {
                tv_sec: 2,
                tv_nsec: 0,
            }),
        )? == 0
        {
            continue;
        }
        match listener.accept() {
            Ok((stream, _)) => {
                last = Instant::now();
                let _ = serve_one(stream);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
            Err(e) => return Err(e),
        }
    }
    if path
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_socket())
    {
        fs::remove_file(path)?;
    }
    Ok(())
}
