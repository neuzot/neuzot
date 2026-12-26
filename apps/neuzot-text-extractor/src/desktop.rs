use super::*;
use std::{path::PathBuf, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
};

pub struct Desktop {
    pub compositor: PathBuf,
}
impl Desktop {
    pub fn from_env() -> io::Result<Self> {
        let compositor = std::env::var_os("NEUZOT_COMP_SOCK")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("XDG_RUNTIME_DIR")
                    .map(|d| PathBuf::from(d).join("neuzot-comp.sock"))
            })
            .ok_or(io::ErrorKind::NotFound)?;
        Ok(Self { compositor })
    }
}
pub(crate) async fn output(cmd: &mut Command, limit: u64) -> Outcome<Vec<u8>> {
    let mut child = cmd
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Failure::Unsupported)?;
    let mut data = Vec::new();
    child
        .stdout
        .take()
        .unwrap()
        .take(limit + 1)
        .read_to_end(&mut data)
        .await
        .map_err(|_| Failure::Extraction)?;
    if data.len() as u64 > limit {
        return Err(Failure::Extraction);
    }
    if !child
        .wait()
        .await
        .map_err(|_| Failure::Extraction)?
        .success()
    {
        return Err(Failure::Unsupported);
    }
    Ok(data)
}
// The active built-in PTY owns a layer surface rather than a managed window.
// Query only revision metadata until an actual selection has been established.
async fn terminal(read: bool) -> Outcome<Option<(Snapshot, Option<String>)>> {
    let path = std::env::var_os("RICE_SHELL_SOCK")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("rice-shell.sock"))
        });
    let Some(path) = path else { return Ok(None) };
    let mut socket = match UnixStream::connect(path).await {
        Ok(s) => s,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(None);
        }
        Err(_) => return Err(Failure::Unsupported),
    };
    let pid = socket
        .peer_cred()
        .ok()
        .and_then(|p| p.pid())
        .and_then(|p| u32::try_from(p).ok())
        .ok_or(Failure::Unsupported)?;
    let cmd = if read {
        "text-pty read\n"
    } else {
        "text-pty status\n"
    };
    socket
        .write_all(cmd.as_bytes())
        .await
        .map_err(|_| Failure::Extraction)?;
    let mut line = String::new();
    BufReader::new(socket.take(524288))
        .read_line(&mut line)
        .await
        .map_err(|_| Failure::Extraction)?;
    match line.trim() {
        "null" => return Ok(None),
        "false" => return Err(Failure::NoTarget),
        _ => {}
    }
    #[derive(Deserialize)]
    struct Selection {
        window: u32,
        epoch: u64,
        serial: u64,
        text: Option<String>,
    }
    let data: Selection = serde_json::from_str(&line).map_err(|_| Failure::Extraction)?;
    let identity = Identity {
        pid: Some(pid),
        app_id: "neuzot-drawer".into(),
        window_id: format!("wl-surface:{}", data.window),
    };
    let target = Target::Selection {
        owner: format!("pty:{pid}:{}", data.epoch),
        serial: data.serial,
    };
    Ok(Some((
        Snapshot {
            identity,
            target,
            sensitive: false,
        },
        data.text,
    )))
}
impl Provider for Desktop {
    async fn snapshot(&self, request: Request) -> Outcome<Snapshot> {
        let unit = request.unit();
        let mut s = UnixStream::connect(&self.compositor)
            .await
            .map_err(|_| Failure::Unsupported)?;
        let cmd = if unit == Unit::Selection {
            "text-target selection\n"
        } else {
            "text-target pointer\n"
        };
        s.write_all(cmd.as_bytes())
            .await
            .map_err(|_| Failure::Extraction)?;
        let mut line = String::new();
        BufReader::new(s.take(16384))
            .read_line(&mut line)
            .await
            .map_err(|_| Failure::Extraction)?;
        let value: serde_json::Value =
            serde_json::from_str(&line).map_err(|_| Failure::Extraction)?;
        if value["error"] == "forbidden" {
            return Err(Failure::Forbidden);
        }
        if value.get("error").is_some() {
            return Err(Failure::Unsupported);
        }
        if matches!(request, Request::Legacy(Unit::Selection))
            && let Some((snapshot, _)) = terminal(false).await?
        {
            return Ok(snapshot);
        }
        if value.is_null() {
            return Err(Failure::NoTarget);
        }
        serde_json::from_value(value).map_err(|_| Failure::Extraction)
    }
    async fn read(&self, request: Request, snap: &Snapshot) -> Outcome<Content> {
        let unit = request.unit();
        let pinned = matches!(request, Request::Window { .. });
        if matches!(&snap.target,Target::Selection{owner,..} if owner.starts_with("pty:")) {
            if pinned {
                return Err(Failure::Unsupported);
            }
            let (current, text) = terminal(true).await?.ok_or(Failure::Stale)?;
            if current != *snap {
                return Err(Failure::Stale);
            }
            return Ok(Content {
                text: text.ok_or(Failure::NoTarget)?,
                source: Source::Pty,
                metadata: Metadata {
                    role: Some("terminal".into()),
                    ..Default::default()
                },
            });
        }
        let pid = snap
            .identity
            .pid
            .filter(|p| *p > 0)
            .ok_or(Failure::Unsupported)?;
        if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
            let path = PathBuf::from(dir).join(format!("neuzot-browser-{pid}.sock"));
            if path.exists() {
                let mut stream = UnixStream::connect(path)
                    .await
                    .map_err(|_| Failure::Unsupported)?;
                send(
                    &mut stream,
                    &serde_json::json!({"unit":unit,"target":snap.target,"context_version":1}),
                )
                .await
                .map_err(|_| Failure::Extraction)?;
                let reply: Outcome<Content> = receive(&mut stream, 524288)
                    .await
                    .map_err(|_| Failure::Extraction)?;
                let content = reply?;
                if content.source != Source::Browser {
                    return Err(Failure::Extraction);
                }
                return Ok(content);
            }
        }
        let mut cmd = Command::new("python3");
        cmd.args(["-I", "-c", include_str!("atspi.py")])
            .arg(pid.to_string())
            .arg(serde_json::to_string(&unit).unwrap());
        if let Target::Pointer { global, local, .. } = &snap.target {
            for v in [local.x, local.y, global.x, global.y] {
                cmd.arg(v.to_string());
            }
        }
        let data = output(&mut cmd, 524288).await?;
        let value: serde_json::Value =
            serde_json::from_slice(&data).map_err(|_| Failure::Extraction)?;
        if let Some(_area) = value.get("image") {
            if pinned {
                return Err(Failure::Unsupported);
            }
            #[cfg(feature = "ocr")]
            if let (Unit::Word, Target::Pointer { global, .. }) = (unit, &snap.target) {
                if self.snapshot(request).await? != *snap {
                    return Err(Failure::Stale);
                }
                let area =
                    serde_json::from_value(_area.clone()).map_err(|_| Failure::Extraction)?;
                return crate::ocr::image_word(area, global.clone()).await;
            }
            return Err(Failure::Unsupported);
        }
        let reply: Outcome<Content> =
            serde_json::from_value(value).map_err(|_| Failure::Extraction)?;
        let content = reply?;
        if content.source == Source::Primary {
            if pinned {
                return Err(Failure::Unsupported);
            }
            if unit != Unit::Selection {
                return Err(Failure::Forbidden);
            }
            let bytes = output(
                Command::new("wl-paste").args(["--primary", "--no-newline", "--type", "text"]),
                524288,
            )
            .await?;
            if bytes != content.text.as_bytes() {
                return Err(Failure::Stale);
            }
        }
        Ok(content)
    }
}
