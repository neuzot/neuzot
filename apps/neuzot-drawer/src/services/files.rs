//! Keep directory I/O and Store calls off the Wayland loop. This browser's
//! scope is independent of the workspace and Omni-Locus's active space.
use crate::services::{
    ai_backend,
    process::{copy_to_clipboard_with_status, launch_detached_with_status},
    store_client::{LocusObject, LocusSpace},
};
use crate::state::{
    ai_state::{AiAttachment, AttachmentKind},
    files::{Location, Notice, Row},
};
use neuzot_file_system::{Change, Directory, Error, Kind};
use smithay_client_toolkit::reexports::calloop::channel;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub enum Work {
    Read(Location, u32),
    RecentDownloads,
    Apply(Directory, Change),
    Attach {
        path: PathBuf,
        kind: Kind,
        generation: u64,
        session: Option<String>,
    },
    Open(PathBuf),
    Copy(PathBuf),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub serial: u64,
    pub work: Work,
}

pub enum ResultData {
    Listing(Option<Directory>, Vec<Row>),
    RecentDownloads(Result<Vec<PathBuf>, neuzot_file_system::Error>),
    Changed(Option<PathBuf>),
    Attachment(AiAttachment, u64, Option<String>),
    Feedback(PathBuf, Notice),
}

pub struct Reply {
    pub serial: u64,
    pub result: Result<ResultData, Notice>,
}

fn store(location: &Location, limit: u32) -> Option<Vec<Row>> {
    let conn = zbus::blocking::connection::Builder::session()
        .ok()?
        .method_timeout(Duration::from_secs(3))
        .build()
        .ok()?;
    let proxy = zbus::blocking::Proxy::new(
        &conn,
        neuzot_proto::BUS_STORE,
        neuzot_proto::PATH_STORE,
        neuzot_proto::BUS_STORE,
    )
    .ok()?;
    match location {
        Location::Spaces => {
            let raw: String = proxy.call("ListSpaces", &()).ok()?;
            Some(
                serde_json::from_str::<Vec<LocusSpace>>(&raw)
                    .ok()?
                    .into_iter()
                    .map(Row::Space)
                    .collect(),
            )
        }
        Location::Objects(name) => {
            let raw: String = proxy
                .call("ListObjects", &(name.as_str(), limit.saturating_add(1)))
                .ok()?;
            Some(
                serde_json::from_str::<Vec<LocusObject>>(&raw)
                    .ok()?
                    .into_iter()
                    .map(Row::Object)
                    .collect(),
            )
        }
        Location::Local(_) => None,
    }
}

fn recent_downloads() -> Result<Vec<PathBuf>, neuzot_file_system::Error> {
    use neuzot_file_system::recent_user_download_files;
    use std::env::var_os;
    use std::io::ErrorKind;

    let home = var_os("HOME").map(PathBuf::from)
        .filter(|p| p.is_absolute()).ok_or(Error::Io(ErrorKind::NotFound))?;
    let config = var_os("XDG_CONFIG_HOME").map(PathBuf::from)
        .filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(".config"));
    let raw = match std::fs::read_to_string(config.join("user-dirs.dirs")) {
        Ok(raw) => raw,
        Err(err) if err.kind() == ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err.into()),
    };
    recent_user_download_files(&home, &raw, 5)
}

fn attachment(path: &Path, kind: Kind) -> Result<AiAttachment, Notice> {
    match kind {
        Kind::File => ai_backend::load_file_attachment(path).map_err(|_| Notice::AttachmentFailed),
        Kind::Folder => {
            if !path.is_dir() {
                return Err(Notice::Local(Error::Changed));
            }
            let full = path.to_str().ok_or(Notice::InvalidPath)?;
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or(Notice::InvalidPath)?;
            Ok(AiAttachment {
                kind: AttachmentKind::FolderPath,
                label: name.to_owned(),
                content: format!("[Attached folder path: {full}]"),
            })
        }
        Kind::Other => Err(Notice::AttachmentFailed),
    }
}

fn execute(req: Request, tx: &channel::Sender<Reply>) -> Result<Option<ResultData>, Notice> {
    let Request { serial, work } = req;
    let feedback = move |path: PathBuf, notice| Reply {
        serial,
        result: Ok(ResultData::Feedback(path, notice)),
    };
    let data = match work {
        Work::Read(Location::Local(path), _) => {
            let (directory, entries) = Directory::read(&path).map_err(Notice::Local)?;
            ResultData::Listing(
                Some(directory),
                entries.into_iter().map(Row::Local).collect(),
            )
        }
        Work::Read(location, limit) => {
            ResultData::Listing(None, store(&location, limit).ok_or(Notice::Offline)?)
        }
        Work::RecentDownloads => ResultData::RecentDownloads(recent_downloads()),
        Work::Apply(directory, change) => {
            ResultData::Changed(directory.apply(&change).map_err(Notice::Local)?)
        }
        Work::Attach {
            path,
            kind,
            generation,
            session,
        } => ResultData::Attachment(attachment(&path, kind)?, generation, session),
        Work::Open(path) => {
            let tx = tx.clone();
            let mut command = std::process::Command::new("xdg-open");
            command.arg(&path);
            if !path.is_file() {
                return Ok(Some(ResultData::Feedback(path, Notice::OpenFailed)));
            }
            let opened = path.clone();
            if launch_detached_with_status(&mut command, move |ok| {
                if !ok {
                    let _ = tx.send(feedback(opened, Notice::OpenFailed));
                }
            })
            .is_err()
            {
                return Ok(Some(ResultData::Feedback(path, Notice::OpenFailed)));
            }
            return Ok(None);
        }
        Work::Copy(path) => {
            let Some(text) = path.to_str() else {
                return Ok(Some(ResultData::Feedback(path, Notice::InvalidPath)));
            };
            let tx = tx.clone();
            copy_to_clipboard_with_status(text.to_owned(), move |ok| {
                let notice = if ok {
                    Notice::Copied
                } else {
                    Notice::CopyFailed
                };
                let _ = tx.send(feedback(path, notice));
            });
            return Ok(None);
        }
    };
    Ok(Some(data))
}

pub fn spawn(tx: channel::Sender<Reply>) -> mpsc::Sender<Request> {
    let (sender, receiver) = mpsc::channel::<Request>();
    std::thread::Builder::new()
        .name("drawer-files".into())
        .spawn(move || {
            let mut pending = None;
            while let Ok(mut request) = pending.take().map_or_else(|| receiver.recv(), Ok) {
                // Coalesce superseded reads while Store is offline. Confirmed
                // changes and explicit quick actions must always run.
                while matches!(request.work, Work::Read(..))
                    && let Ok(newer) = receiver.try_recv()
                {
                    // An Omni-Locus request does not replace a Files-tab
                    // directory read; the two views own separate serials.
                    if matches!(newer.work, Work::RecentDownloads) {
                        pending = Some(newer);
                        break;
                    }
                    request = newer;
                }
                let serial = request.serial;
                if let Some(result) = execute(request, &tx).transpose()
                    && tx.send(Reply { serial, result }).is_err()
                {
                    break;
                }
            }
        })
        .expect("start file worker");
    sender
}

#[test]
fn a_folder_replaced_by_a_file_never_attaches_its_contents() {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    assert!(matches!(
        attachment(&file, Kind::Folder),
        Err(Notice::Local(Error::Changed))
    ));
    assert_eq!(
        attachment(&file, Kind::File).unwrap().kind,
        AttachmentKind::FullText
    );
}
