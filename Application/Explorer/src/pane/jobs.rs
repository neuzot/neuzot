//! The host keeps conversation identity locally. The service receives only
//! the user-selected entry, or an absolute path from the system file picker.
use super::files::Notice;
use crate::{
    attachment::Attachment,
    files::{Directory, Entry, Error, watch::Subscription,
        operations::{Command, Failure, Output, Submission, request}},
};
use std::{path::PathBuf, sync::{Arc, mpsc}};

#[derive(Debug, Clone, PartialEq)]
pub enum Work {
    Read(PathBuf),
    Watch(PathBuf),
    Submit(Submission),
    Attach { entry: Entry, generation: u64, session: Option<String> },
    PickAttachment { path: PathBuf, generation: u64, session: Option<String> },
    Open(Entry),
    Copy(Entry),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub serial: u64,
    pub work: Work,
}

pub enum ResultData {
    Listing(Directory, Vec<Entry>, Subscription, super::controls::Controls),
    Watching(Subscription),
    Changed(Option<PathBuf>),
    Attachment(Attachment, u64, Option<String>),
    Picked(Result<Attachment, Notice>, u64, Option<String>),
    Feedback(PathBuf, Notice),
}

pub struct Reply {
    pub serial: u64,
    pub result: Result<ResultData, Notice>,
}

fn failure(error: Failure) -> Notice {
    match error {
        Failure::Rejected(err) => Notice::Local(err),
        Failure::Unavailable => Notice::Offline,
        Failure::Interrupted => Notice::Unconfirmed,
    }
}

fn attachment(command: Command) -> Result<Attachment, Notice> {
    match request(&command) {
        Ok((Output::Prepared(item), _)) => Ok(item),
        Err(Failure::Rejected(Error::InvalidName)) => Err(Notice::InvalidPath),
        Err(Failure::Rejected(Error::Changed)) => Err(Notice::Local(Error::Changed)),
        Err(Failure::Unavailable) => Err(Notice::Offline),
        _ => Err(Notice::AttachmentFailed),
    }
}

type Deliver = Arc<dyn Fn(Reply) -> bool + Send + Sync>;
type Copied = Box<dyn FnOnce(bool) + Send>;

fn execute(
    req: Request,
    deliver: &Deliver,
    clipboard: &impl Fn(String, Copied),
) -> Result<Option<ResultData>, Notice> {
    let Request { serial, work } = req;
    let result = match work {
        Work::Read(path) => {
            // Watch before scanning to catch a directory changing mid-read.
            let watch = Subscription::request(&path);
            let (Output::Directory(dir, controls), rows) = request(&Command::Read(path)).map_err(failure)?
                else { return Err(Notice::Offline) };
            ResultData::Listing(dir, rows, watch, controls)
        }
        Work::Watch(path) => ResultData::Watching(Subscription::request(&path)),
        Work::Submit(form) => {
            let (Output::Changed(path), _) = request(&Command::Submit(form)).map_err(failure)?
                else { return Err(Notice::Unconfirmed) };
            ResultData::Changed(path.map(|p| p.0))
        }
        Work::Attach { entry, generation, session } => {
            ResultData::Attachment(attachment(Command::Attach(entry))?, generation, session)
        }
        Work::PickAttachment { path, generation, session } => {
            ResultData::Picked(attachment(Command::Pick(path)), generation, session)
        }
        Work::Open(entry) => {
            let path = entry.path().to_owned();
            let notice = match request(&Command::Open(entry)) {
                Ok((Output::Opened, _)) => return Ok(None),
                Err(Failure::Unavailable) => Notice::Offline,
                Err(Failure::Interrupted) => Notice::Unconfirmed,
                _ => Notice::OpenFailed,
            };
            ResultData::Feedback(path, notice)
        }
        Work::Copy(entry) => {
            let path = entry.path().to_owned();
            let text = match request(&Command::Copy(entry)) {
                Ok((Output::Clipboard(text), _)) if path.to_str() == Some(text.as_str()) => text,
                Err(Failure::Rejected(Error::InvalidName)) =>
                    return Ok(Some(ResultData::Feedback(path, Notice::InvalidPath))),
                _ => return Ok(Some(ResultData::Feedback(path, Notice::CopyFailed))),
            };
            let deliver = deliver.clone();
            clipboard(text, Box::new(move |ok| {
                let notice = if ok { Notice::Copied } else { Notice::CopyFailed };
                deliver(Reply { serial, result: Ok(ResultData::Feedback(path, notice)) });
            }));
            return Ok(None);
        }
    };
    Ok(Some(result))
}

pub fn spawn(
    deliver: impl Fn(Reply) -> bool + Send + Sync + 'static,
    clipboard: impl Fn(String, Copied) + Send + 'static,
) -> mpsc::Sender<Request> {
    let (sender, receiver) = mpsc::channel::<Request>();
    let deliver: Deliver = Arc::new(deliver);
    std::thread::Builder::new().name("explorer-client".into()).spawn(move || {
        while let Ok(request) = receiver.recv() {
            let serial = request.serial;
            if let Some(result) = execute(request, &deliver, &clipboard).transpose()
                && !deliver(Reply { serial, result })
            {
                break;
            }
        }
    }).expect("start Explorer client");
    sender
}
