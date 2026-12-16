//! Read the same explicit run records (and status decisions) as neuzot-ctl.
//! A list contains only IDs, names and states, never command arguments or logs.
use std::{path::PathBuf, process::Command, sync::mpsc};

use smithay_client_toolkit::reexports::calloop::channel;

use super::process::launch_detached;
use crate::config::UiLanguage;

const MAX_RUNS: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunState {
    Pending,
    Running,
    Finished,
    Failed,
    Interrupted,
    Unverified,
}

impl RunState {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "pending" => Self::Pending,
            "running" => Self::Running,
            "finished" => Self::Finished,
            "failed" => Self::Failed,
            "interrupted" => Self::Interrupted,
            "unverified" => Self::Unverified,
            _ => return None,
        })
    }

    pub fn label(self, lang: UiLanguage) -> &'static str {
        match self {
            Self::Pending => lang.pick("대기", "Pending"),
            Self::Running => lang.pick("실행 중", "Running"),
            Self::Finished => lang.pick("완료", "Finished"),
            Self::Failed => lang.pick("실패", "Failed"),
            Self::Interrupted => lang.pick("중단", "Interrupted"),
            Self::Unverified => lang.pick("상태 미확인", "Unverified"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRun {
    pub id: String,
    pub name: String,
    pub state: RunState,
}

fn valid_id(s: &str) -> bool {
    let id = s.as_bytes();
    id.len() == 41
        && id.starts_with(b"run-")
        && id[4..12].iter().all(u8::is_ascii_digit)
        && id[12] == b'T'
        && id[13..28].iter().all(u8::is_ascii_digit)
        && id[28] == b'-'
        && id[29..].iter().all(u8::is_ascii_alphanumeric)
}

fn parse_runs(raw: &str) -> Vec<JobRun> {
    let mut lines = raw.lines();
    if lines.next() != Some("RUN ID\tNAME\tSTATE") {
        return Vec::new();
    }
    lines
        .take(MAX_RUNS)
        .filter_map(|line| {
            let mut columns = line.split('\t');
            let id = columns.next()?;
            let name = columns.next()?;
            let state = RunState::parse(columns.next()?)?;
            if !valid_id(id)
                || name.len() > 64
                || !name.starts_with(|c: char| c.is_ascii_alphanumeric())
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
                || columns.next().is_some()
            {
                return None;
            }
            Some(JobRun {
                id: id.into(),
                name: name.into(),
                state,
            })
        })
        .collect()
}

fn list() -> Vec<JobRun> {
    Command::new("timeout")
        .args([
            "5",
            "neuzot-ctl",
            "job",
            "runs",
            "--limit",
            &MAX_RUNS.to_string(),
        ])
        .output()
        .ok()
        .filter(|result| result.status.success())
        .map(|result| parse_runs(&String::from_utf8_lossy(&result.stdout)))
        .unwrap_or_default()
}

fn open_log(id: &str) -> bool {
    if !valid_id(id) {
        return false;
    }
    let home = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")));
    let Some(root) = home.filter(|path| path.is_absolute()) else {
        return false;
    };
    let path = root.join("neuzot/jobs").join(id).join("output.log");
    // Use only the managed output path. Do not interpret CLI text or an
    // artifact reference as something to open, and do not index log contents.
    std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file())
        && launch_detached(Command::new("xdg-open").arg(path)).is_ok()
}

pub enum Request {
    List(u64),
    OpenLog(u64, String),
}

pub enum Reply {
    Listed(u64, Vec<JobRun>),
    LogOpened(u64, bool),
}

pub fn spawn(tx: channel::Sender<Reply>) -> mpsc::Sender<Request> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(request) = receive.recv() {
            let event = match request {
                Request::List(serial) => Reply::Listed(serial, list()),
                Request::OpenLog(serial, id) => Reply::LogOpened(serial, open_log(&id)),
            };
            if tx.send(event).is_err() {
                break;
            }
        }
    });
    send
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_accepts_only_exact_job_metadata() {
        let id = "run-20261216T030405123456789-aB1cdE345678";
        assert!(valid_id(id));
        let text = format!(
            "RUN ID\tNAME\tSTATE\n{id}\tbuild-local\tfinished\n../log\toops\trunning\n{id}\tbad/path\tpending\n{id}\tbogus\trestarted\n{id}\textra\tfinished\tcommand\n",
        );
        assert_eq!(
            parse_runs(&text),
            [JobRun {
                id: id.into(),
                name: "build-local".into(),
                state: RunState::Finished,
            }]
        );
        assert!(parse_runs("log contents\n").is_empty());
    }
}
