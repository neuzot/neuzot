//! Local, read-only samples collected by the sidebar worker, never by the renderer.
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub git: Vec<Repository>,
    pub codex: Codex,
    pub activity: Vec<(&'static str, u64)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Codex {
    pub model: Option<String>,
    pub context: Option<(u64, u64)>,
    pub limits: Vec<(u64, u8, u64)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repository {
    pub name: Option<String>,
    pub changes: Option<usize>,
    pub tracking: Tracking,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tracking {
    Tracked { ahead: u64, behind: u64 },
    Unset,
    Unknown,
}

#[derive(Default)]
pub struct Monitor {
    session: Option<(PathBuf, SystemTime, Codex)>,
}

fn parse_git(data: &[u8]) -> (usize, Tracking) {
    let mut changes = 0;
    let mut tracking = Tracking::Unset;
    let mut records = data.split(|&b| b == 0);
    while let Some(record) = records.next() {
        if record.starts_with(b"# branch.upstream ") && tracking == Tracking::Unset {
            tracking = Tracking::Unknown;
        } else if let Some(counts) = record.strip_prefix(b"# branch.ab +")
            && let Ok(counts) = std::str::from_utf8(counts)
            && let Some((ahead, behind)) = counts.split_once(" -")
            && let (Ok(ahead), Ok(behind)) = (ahead.parse(), behind.parse())
        {
            tracking = Tracking::Tracked { ahead, behind };
        } else if record.starts_with(b"2 ") {
            changes += 1;
            records.next();
        } else if matches!(record, [b'1' | b'u' | b'?', b' ', ..]) {
            changes += 1;
        }
    }
    (changes, tracking)
}

fn repository(root: &Path, git_dir: &str, name: Option<String>) -> Repository {
    let sample = Command::new("/usr/bin/timeout")
        .current_dir(root)
        .args([
            "-k",
            "0.1",
            "0.4",
            "/usr/bin/git",
            "--no-lazy-fetch",
            "-c",
            "core.fsmonitor=false",
            "--git-dir",
            git_dir,
            "--work-tree=.",
            "status",
            "--porcelain=v2",
            "--branch",
            "--ahead-behind",
            "--renames",
            "-z",
            if name.is_none() { "-uno" } else { "-uall" },
        ])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_ALLOW_PROTOCOL", "")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| parse_git(&out.stdout));
    Repository {
        name,
        changes: sample.map(|(changes, _)| changes),
        tracking: sample.map_or(Tracking::Unknown, |(_, tracking)| tracking),
    }
}

fn has_repository(root: &Path) -> bool {
    let marker = root.join(".git");
    let mut prefix = [0; 8];
    marker.join("HEAD").is_file()
        || (marker.is_file()
            && File::open(marker)
                .and_then(|mut file| file.read_exact(&mut prefix))
                .is_ok()
            && &prefix == b"gitdir: ")
}

fn repositories(home: &Path) -> Vec<Repository> {
    let mut repos = Vec::new();
    if home.join("git/HEAD").is_file() {
        repos.push(repository(home, "git", None));
    } else if has_repository(home) {
        repos.push(repository(home, ".git", None));
    }
    let mut projects: Vec<_> = entries(&home.join("Projects"))
        .filter(|dir| has_repository(dir))
        .collect();
    projects.sort_unstable();
    for dir in projects {
        let name = dir.file_name().map(|s| s.to_string_lossy().into_owned());
        repos.push(repository(&dir, ".git", name));
    }
    repos
}

pub(super) fn entries(dir: &Path) -> impl Iterator<Item = PathBuf> + use<> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|x| x.path())
}

fn modified(path: &Path) -> Option<SystemTime> {
    let meta = fs::symlink_metadata(path).ok()?;
    meta.is_file().then(|| meta.modified().ok()).flatten()
}

fn latest(paths: impl Iterator<Item = PathBuf>) -> Option<(PathBuf, SystemTime)> {
    paths
        .filter_map(|p| Some((p.clone(), modified(&p)?)))
        .max_by_key(|x| x.1)
}

pub(super) fn codex_sessions(home: &Path) -> PathBuf {
    std::env::var_os("CODEX_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"))
        .join("sessions")
}

pub(super) const AGY_DIR: &str = ".gemini/antigravity-cli/conversations";
pub(super) const PICKLE_LOG: &str = ".local/share/big-pickle/runs.jsonl";
pub(super) const EVENT_DIRS: [(&str, &str); 2] = [
    ("Kun", ".kun/data/threads"),
    ("Copilot", ".copilot/session-state"),
];

pub(super) fn codex_logs(root: &Path) -> impl Iterator<Item = PathBuf> {
    // A conversation started on a previous day may still be in use.
    entries(root)
        .flat_map(|year| entries(&year))
        .flat_map(|month| entries(&month))
        .flat_map(|day| entries(&day))
        .filter(|p| p.extension().is_some_and(|v| v == "jsonl"))
}

// Parse only typed usage events and model identifiers from a bounded tail.
fn usage(path: &Path) -> Option<Codex> {
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(size.saturating_sub(512 * 1024)))
        .ok()?;
    let mut data = Vec::new();
    file.take(512 * 1024).read_to_end(&mut data).ok()?;
    Some(parse_usage(&data))
}

fn parse_usage(data: &[u8]) -> Codex {
    let mut stats = Codex::default();
    let mut current_turn = true;
    for line in data.rsplit(|b| *b == b'\n') {
        let Ok(line) = std::str::from_utf8(line) else {
            continue;
        };
        if !line.contains("\"token_count\"") && !line.contains("\"turn_context\"") {
            continue;
        }
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let p = &event["payload"];
        if !current_turn && !stats.limits.is_empty() {
            break;
        }
        if current_turn && event["type"] == "turn_context" {
            current_turn = false;
            stats.model = p["model"]
                .as_str()
                .filter(|m| {
                    m.len() <= 64
                        && m.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_./:".contains(&b))
                })
                .map(str::to_owned);
            continue;
        }
        if event["type"] != "event_msg" || p["type"] != "token_count" {
            continue;
        }
        let info = &p["info"];
        if current_turn && stats.context.is_none() {
            stats.context = info["last_token_usage"]["total_tokens"]
                .as_u64()
                .zip(info["model_context_window"].as_u64())
                .filter(|(_, n)| *n > 0);
        }
        let rates = &p["rate_limits"];
        if stats.limits.is_empty() && rates["limit_id"] == "codex" {
            for key in ["primary", "secondary"] {
                let v = &rates[key];
                if let (Some(minutes), Some(used), Some(reset)) = (
                    v["window_minutes"].as_u64(),
                    v["used_percent"].as_f64(),
                    v["resets_at"].as_u64(),
                ) && matches!(minutes, 300 | 10080)
                {
                    stats.limits.push((
                        minutes,
                        (100. - used).clamp(0., 100.).round() as u8,
                        reset,
                    ));
                }
            }
        }
    }
    stats
}

impl Status {
    fn record_activity(&mut self, name: &'static str, stamp: SystemTime, now: u64) {
        if let Ok(t) = stamp.duration_since(UNIX_EPOCH) {
            self.activity.push((name, now.saturating_sub(t.as_secs())));
        }
    }

    fn finish_activity(&mut self) {
        self.activity.sort_by_key(|(_, age)| *age);
        for (_, seconds) in &mut self.activity {
            *seconds /= 60;
        }
    }
}

impl Monitor {
    pub fn sample(&mut self, home: &Path) -> Status {
        let mut status = Status {
            git: repositories(home),
            ..Default::default()
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if let Some((path, stamp)) = latest(codex_logs(&codex_sessions(home))) {
            status.record_activity("Codex", stamp, now);
            if let Some((old, time, cached)) = &self.session
                && old == &path
                && *time == stamp
            {
                status.codex = cached.clone();
            } else if let Some(mut data) = usage(&path) {
                if data.model.is_none()
                    && let Some((old, _, prev)) = &self.session
                    && old == &path
                {
                    data.model = prev.model.clone();
                }
                self.session = Some((path, stamp, data.clone()));
                status.codex = data;
            }
            status.codex.limits.retain(|(_, _, reset)| *reset > now);
        }
        for (name, base) in EVENT_DIRS {
            if let Some((_, stamp)) = latest(entries(&home.join(base)).map(|p| p.join("events.jsonl"))) {
                status.record_activity(name, stamp, now);
            }
        }
        if let Some((_, stamp)) = latest(
            entries(&home.join(AGY_DIR)).filter(|p| {
                matches!(
                    p.extension().and_then(|s| s.to_str()),
                    Some("db" | "db-wal")
                )
            }),
        ) {
            status.record_activity("AGY", stamp, now);
        }
        if let Some(stamp) = modified(&home.join(PICKLE_LOG)) {
            status.record_activity("Big Pickle", stamp, now);
        }
        status.finish_activity();
        status
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_finds_home_and_direct_worktrees_and_refreshes_without_new_commits() {
        let home = std::env::temp_dir().join(format!("drawer-git-{}", std::process::id()));
        fs::create_dir(&home).unwrap();
        for args in [
            &["--bare", "git"][..],
            &["--separate-git-dir=meta", "Projects/b"],
            &["Projects/a"],
            &["Projects/other/nested"],
        ] {
            assert!(
                Command::new("/usr/bin/git")
                    .current_dir(&home)
                    .args(["init", "-q"])
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let repos = repositories(&home);
        assert_eq!(
            repos.iter().map(|r| r.name.as_deref()).collect::<Vec<_>>(),
            [None, Some("a"), Some("b")]
        );
        assert!(repos.iter().all(|r| r.changes == Some(0)));
        fs::write(home.join("Projects/b/new"), "new").unwrap();
        assert_eq!(repositories(&home)[2].changes, Some(1));
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn git_counts_paths_once_and_uses_the_current_upstream() {
        let data = b"# branch.head topic\0# branch.upstream team/release\0# branch.ab +12 -3\0\
                     1 MM N... 100644 100644 100644 a b tracked\0\
                     2 R. N... 100644 100644 100644 a b R100 new\0? old\0\
                     u UU N... 100644 100644 100644 100644 a b c conflict\0\
                     ? folder/new\nfile\xff\0! ignored\0";
        assert_eq!(
            parse_git(data),
            (
                4,
                Tracking::Tracked {
                    ahead: 12,
                    behind: 3
                }
            )
        );
    }

    #[test]
    fn git_distinguishes_unset_upstream_from_missing_counts() {
        assert_eq!(parse_git(b"# branch.head main\0"), (0, Tracking::Unset));
        assert_eq!(
            parse_git(b"# branch.upstream team/gone\0? new\0"),
            (1, Tracking::Unknown)
        );
        assert_eq!(
            parse_git(b"# branch.upstream team/main\0# branch.ab +0 -0\0"),
            (
                0,
                Tracking::Tracked {
                    ahead: 0,
                    behind: 0
                }
            )
        );
    }

    #[test]
    fn sort_by_recency_before_converting_each_age_once() {
        let mut status = Status::default();
        for (name, seconds) in [("Codex", 3600), ("Kun", 119), ("Copilot", 61)] {
            let stamp = UNIX_EPOCH + std::time::Duration::from_secs(7200 - seconds);
            status.record_activity(name, stamp, 7200);
        }
        status.finish_activity();
        assert_eq!(status.activity, [("Copilot", 1), ("Kun", 1), ("Codex", 60)]);
    }

    #[test]
    fn new_turn_retains_quota_without_previous_context() {
        let stats = parse_usage(br#"{"type":"turn_context","payload":{"model":"old"}}
{"type":"event_msg","payload":{"type":"token_count","info":{"model_context_window":100,"last_token_usage":{"total_tokens":24}},"rate_limits":{"limit_id":"codex","primary":{"window_minutes":300,"used_percent":18,"resets_at":123}}}}
{"type":"turn_context","payload":{"model":"new"}}"#);
        assert_eq!(stats.model.as_deref(), Some("new"));
        assert_eq!(stats.context, None);
        assert_eq!(stats.limits, [(300, 82, 123)]);
    }

    #[test]
    fn only_typed_metrics_survive_partial_and_unrelated_events() {
        let data = br#"broken
{"type":"turn_context","payload":{"model":"test-model","instructions":"ignored"}}
{"type":"event_msg","payload":{"type":"token_count","info":{"model_context_window":100,"last_token_usage":{"total_tokens":24}},"rate_limits":{"limit_id":"codex","primary":{"window_minutes":300,"used_percent":18.1,"resets_at":123}}}}
{"type":"response_item","payload":{"type":"token_count","model":"ignored"}}
{"type":"event_msg","payload":"#;
        assert_eq!(
            parse_usage(data),
            Codex {
                model: Some("test-model".into()),
                context: Some((24, 100)),
                limits: vec![(300, 82, 123)]
            }
        );
        assert_eq!(
            parse_usage(br#"{"type":"turn_context","payload":{"model":"not an identifier"}}"#),
            Codex::default()
        );
        assert_eq!(parse_usage(b""), Codex::default());
    }
}
