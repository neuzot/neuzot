use neuzot_text_extractor::*;
use std::{os::unix::fs::MetadataExt, path::PathBuf, time::Duration};
use tokio::net::UnixListener;
struct Demo(bool);
impl Provider for Demo {
    async fn snapshot(&self, request: Request) -> Outcome<Snapshot> {
        if !self.0 {
            return Err(Failure::NoTarget);
        }
        Ok(Snapshot {
            identity: Identity {
                pid: None,
                app_id: "mock".into(),
                window_id: "1".into(),
            },
            sensitive: false,
            target: if request.unit() == Unit::Selection {
                Target::Selection {
                    owner: "1".into(),
                    serial: 1,
                }
            } else {
                Target::Pointer {
                    global: Point { x: 1., y: 1. },
                    local: Point { x: 1., y: 1. },
                    scale: 1.,
                }
            },
        })
    }
    async fn read(&self, request: Request, _: &Snapshot) -> Outcome<Content> {
        Ok(Content {
            text: match request.unit() {
                Unit::Selection => "선택한 원문",
                Unit::Word => "단어",
                Unit::Sentence => "한 문장.",
                Unit::Paragraph => "첫 문장. 다음 문장.",
            }
            .into(),
            source: Source::Atspi,
            metadata: Metadata {
                bounds: Some(Rect {
                    x: 0.,
                    y: 0.,
                    width: 10.,
                    height: 10.,
                }),
                ..Default::default()
            },
        })
    }
}
async fn run(path: PathBuf, provider: impl Provider) -> std::io::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let listener = UnixListener::bind(&path)?;
    let original = path.symlink_metadata()?;
    let outcome = tokio::select! {
        r=serve(listener,provider,Duration::from_secs(3))=>r,
        _=term.recv()=>Ok(()),
        _=interrupt.recv()=>Ok(()),
    };
    if path
        .symlink_metadata()
        .is_ok_and(|m| (m.dev(), m.ino()) == (original.dev(), original.ino()))
    {
        std::fs::remove_file(path)?;
    }
    outcome
}
#[tokio::main(worker_threads = 2)]
async fn main() -> std::io::Result<()> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let [socket, mode] = args.as_slice() else {
        eprintln!("neuzot-extractord SOCKET --mock|--empty|--desktop");
        std::process::exit(2)
    };
    let socket = PathBuf::from(socket);
    let parent = socket
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .metadata()?;
    // SAFETY: geteuid has no preconditions.
    if parent.uid() != unsafe { libc::geteuid() } || parent.mode() & 0o077 != 0 {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    if mode == "--desktop" {
        return run(socket, desktop::Desktop::from_env()?).await;
    }
    if mode != "--mock" && mode != "--empty" {
        std::process::exit(2)
    }
    run(socket, Demo(mode == "--mock")).await
}
