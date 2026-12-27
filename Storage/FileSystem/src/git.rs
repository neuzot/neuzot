//! Read-only status and bounded diff previews for local Git worktrees.
use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    fs::File,
    io::Read,
    os::unix::ffi::OsStrExt,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Repository {
    pub name: Option<String>,
    pub root: PathBuf,
    pub git_dir: &'static str,
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub head: Option<String>,
    pub files: Arc<[LocalFile]>,
    pub changes: Option<usize>,
    pub tracking: Tracking,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tracking {
    Tracked {
        ahead: u64,
        behind: u64,
    },
    Unset,
    #[default]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalFile {
    pub path: PathBuf,
    pub old_path: Option<PathBuf>,
    pub xy: [u8; 2],
    pub conflict: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: PathBuf,
    pub old_path: Option<PathBuf>,
    pub kind: u8,
    pub commits: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Worktree,
    Staged,
    Outgoing,
    Incoming,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Diff {
    Text(String),
    Binary,
    TooLarge,
    Untracked,
    Unavailable,
}

const OUTGOING: &str = "@{upstream}...HEAD";
const INCOMING: &str = "HEAD...@{upstream}";
const DIFF_OPTIONS: [&str; 4] = ["--no-ext-diff", "--no-textconv", "--no-color", "-M"];
const LIST_LIMIT: usize = 8 * 1024 * 1024;
const PREVIEW_LIMIT: usize = 64 * 1024;

fn command(root: &Path, git_dir: &str) -> Command {
    let mut cmd = Command::new("/usr/bin/timeout");
    cmd.current_dir(root)
        .args(["-k", "0.1", "0.4", "/usr/bin/git"])
        .args([
            "--no-lazy-fetch",
            "--literal-pathspecs",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.quotePath=false",
        ])
        .args(["--git-dir", git_dir, "--work-tree=."])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    cmd
}

fn output(cmd: &mut Command, limit: usize) -> Result<Vec<u8>, Diff> {
    let mut child = cmd.spawn().map_err(|_| Diff::Unavailable)?;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .expect("piped stdout")
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes);
    let status = child.wait();
    if bytes.len() > limit {
        Err(Diff::TooLarge)
    } else if read.is_err() || !status.is_ok_and(|s| s.success()) {
        Err(Diff::Unavailable)
    } else {
        Ok(bytes)
    }
}

/// Recognize both ordinary worktrees and those with a .git pointer file.
pub fn has_repository(root: &Path) -> bool {
    let marker = root.join(".git");
    let mut prefix = [0; 8];
    marker.join("HEAD").is_file()
        || (marker.is_file()
            && File::open(marker)
                .and_then(|mut file| file.read_exact(&mut prefix))
                .is_ok()
            && &prefix == b"gitdir: ")
}

/// Read local status. An unnamed home repository omits untracked files.
pub fn repository(root: &Path, git_dir: &'static str, name: Option<String>) -> Repository {
    let sample = output(
        command(root, git_dir).args([
            "status",
            "--porcelain=v2",
            "--branch",
            "--ahead-behind",
            "--renames",
            "-z",
            if name.is_none() { "-uno" } else { "-uall" },
        ]),
        LIST_LIMIT,
    )
    .ok()
    .and_then(|data| parse_git(&data));
    Repository {
        root: root.to_owned(),
        git_dir,
        name,
        ..sample.unwrap_or_default()
    }
}

fn relative(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)))
}

fn file(bytes: &[u8]) -> Option<&Path> {
    let path = Path::new(OsStr::from_bytes(bytes));
    relative(path).then_some(path)
}

fn parse_git(data: &[u8]) -> Option<Repository> {
    let mut repo = Repository::default();
    let mut files = Vec::new();
    let mut deleted = HashSet::new();
    let mut records = data.strip_suffix(&[0])?.split(|&b| b == 0);
    while let Some(record) = records.next() {
        if let Some(header) = record.strip_prefix(b"# branch.") {
            let header = String::from_utf8_lossy(header);
            let Some((key, value)) = header.split_once(' ') else {
                continue;
            };
            match key {
                "head" => repo.branch = Some(value.to_owned()),
                "oid" => repo.head = Some(value.to_owned()),
                "upstream" => repo.upstream = Some(value.to_owned()),
                "ab" => {
                    if let Some((a, b)) = value.strip_prefix('+').and_then(|s| s.split_once(" -"))
                        && let (Ok(ahead), Ok(behind)) = (a.parse(), b.parse())
                    {
                        repo.tracking = Tracking::Tracked { ahead, behind };
                    }
                }
                _ => {}
            }
            continue;
        }
        let (xy, path) = match record {
            [b'?', b' ', path @ ..] => (*b"??", path),
            [b'1' | b'2' | b'u', b' ', x, y, b' ', ..] => {
                // Split only the fixed metadata. Spaces in the final field belong to the path.
                let fields = match record[0] {
                    b'1' => 9,
                    b'2' => 10,
                    _ => 11,
                };
                (
                    [*x, *y],
                    record.splitn(fields, |&b| b == b' ').nth(fields - 1)?,
                )
            }
            _ => continue,
        };
        let path = file(path)?;
        // A staged deletion can be followed by an untracked replacement at the same path.
        if xy[0] == b'D' {
            deleted.insert(path);
        } else if xy == *b"??" && deleted.contains(path) {
            continue;
        }
        files.push(LocalFile {
            path: path.to_owned(),
            old_path: if record[0] == b'2' {
                Some(file(records.next()?)?.to_owned())
            } else {
                None
            },
            xy,
            conflict: record[0] == b'u',
        });
    }
    if repo.upstream.is_none() {
        repo.tracking = Tracking::Unset;
    }
    repo.changes = Some(files.len());
    repo.files = files.into();
    Some(repo)
}

fn name_status<'a>(
    status: &[u8],
    records: &mut impl Iterator<Item = &'a [u8]>,
) -> Option<(u8, &'a Path, Option<&'a Path>)> {
    let (&kind, score) = status.split_first()?;
    if !b"ACDMRTUXB".contains(&kind) || !score.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let first = file(records.next()?)?;
    if matches!(kind, b'R' | b'C') {
        Some((kind, file(records.next()?)?, Some(first)))
    } else {
        Some((kind, first, None))
    }
}

fn link_commits(files: &mut [Change], data: &[u8]) -> Option<()> {
    let mut paths: HashMap<_, _> = files
        .iter_mut()
        .map(|f| (f.path.as_path(), &mut f.commits))
        .collect();
    let mut records = data.split(|&b| b == 0);
    let mut hash = None;
    while let Some(field) = records.next() {
        // Only metadata may have a leading newline. Paths are consumed verbatim by name_status.
        let tag = field.trim_ascii();
        if tag.is_empty() {
            continue;
        }
        if tag
            .iter()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
        {
            hash = Some(std::str::from_utf8(tag).ok()?);
            continue;
        }
        let (kind, path, old) = name_status(tag, &mut records)?;
        let Some(commits) = paths.get_mut(path) else {
            continue;
        };
        let id = hash?;
        if commits.last().map(String::as_str) != Some(id) {
            commits.push(id.to_owned());
        }
        // Log walks newest first. Earlier edits used the pre-rename path.
        if kind == b'R' {
            let commits = paths.remove(path)?;
            paths.insert(old?, commits);
        }
    }
    Some(())
}

pub fn changes(repo: &Repository, incoming: bool, alive: &dyn Fn() -> bool) -> Option<Vec<Change>> {
    let Tracking::Tracked { ahead, behind } = repo.tracking else {
        return None;
    };
    if !alive() || repo.head.as_deref() == Some("(initial)") {
        return None;
    }
    let (count, range) = if incoming {
        (behind, INCOMING)
    } else {
        (ahead, OUTGOING)
    };
    if count == 0 {
        return Some(Vec::new());
    }
    let data = output(
        command(&repo.root, repo.git_dir)
            .arg("diff")
            .args(DIFF_OPTIONS)
            .args(["--name-status", "-z", range, "--"]),
        LIST_LIMIT,
    )
    .ok()?;
    let mut files = Vec::new();
    let mut records = data.split(|&b| b == 0);
    while let Some(status) = records.next() {
        if status.is_empty() {
            continue;
        }
        let (kind, path, old) = name_status(status, &mut records)?;
        files.push(Change {
            path: path.to_owned(),
            old_path: old.map(Path::to_owned),
            kind,
            commits: Vec::new(),
        });
    }
    if !incoming && !files.is_empty() {
        if !alive() {
            return None;
        }
        let log = output(
            command(&repo.root, repo.git_dir)
                .arg("log")
                .args(DIFF_OPTIONS)
                .args([
                    "--format=%h",
                    "--name-status",
                    "-z",
                    "--no-decorate",
                    "--no-notes",
                    "--no-show-signature",
                    "@{upstream}..HEAD",
                    "--",
                ]),
            LIST_LIMIT,
        );
        if let Ok(log) = log
            && link_commits(&mut files, &log).is_none()
        {
            for file in &mut files {
                file.commits.clear();
            }
        }
    }
    Some(files)
}

pub fn preview(repo: &Repository, scope: Scope, path: &Path, old_path: Option<&Path>) -> Diff {
    if !relative(path) || old_path.is_some_and(|p| !relative(p)) {
        return Diff::Unavailable;
    }
    if matches!(scope, Scope::Worktree | Scope::Staged)
        && repo.files.iter().any(|f| f.path == path && f.xy == *b"??")
    {
        return Diff::Untracked;
    }
    let range = match scope {
        Scope::Worktree => None,
        Scope::Staged => Some("--cached"),
        Scope::Outgoing => Some(OUTGOING),
        Scope::Incoming => Some(INCOMING),
    };
    let mut cmd = command(&repo.root, repo.git_dir);
    cmd.arg("diff").args(DIFF_OPTIONS).args(range);
    let data = match output(cmd.arg("--").arg(path).args(old_path), PREVIEW_LIMIT) {
        Ok(bytes) if bytes.is_empty() => return Diff::Unavailable,
        Ok(bytes) => bytes,
        Err(reason) => return reason,
    };
    if data.contains(&0)
        || data
            .split(|&b| b == b'\n')
            .any(|line| line.starts_with(b"Binary files "))
    {
        return Diff::Binary;
    }
    Diff::Text(String::from_utf8_lossy(&data).into_owned())
}

#[cfg(test)]
mod tests;
