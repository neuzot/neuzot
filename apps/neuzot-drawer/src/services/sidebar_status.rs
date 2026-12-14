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
    pub git: Option<Git>,
    pub codex: Codex,
    pub activity: Vec<(&'static str, u64)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Codex {
    pub model: Option<String>,
    pub context: Option<(u64, u64)>,
    pub limits: Vec<(u64, u8, u64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Git {
    pub all: u64,
    pub home: Option<Branch>,
    pub neuzot: Option<Branch>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Branch {
    pub total: u64,
    pub ahead: Option<u64>,
}

#[derive(Default)]
pub struct Monitor {
    git: Option<(String, Git)>,
    session: Option<(PathBuf, SystemTime, Codex)>,
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("/usr/bin/timeout")
        .args([
            "-k",
            "0.1",
            "0.4",
            "/usr/bin/git",
            "--no-lazy-fetch",
            "--git-dir",
        ])
        .arg(dir)
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn counts(dir: &Path, local: &str, remote: &str) -> Option<Branch> {
    let total = git(dir, &["rev-list", "--count", local])?.parse().ok()?;
    let ahead =
        git(dir, &["rev-list", "--count", local, "--not", remote]).and_then(|x| x.parse().ok());
    Some(Branch { total, ahead })
}

fn entries(dir: &Path) -> impl Iterator<Item = PathBuf> {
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

fn codex_log(root: &Path) -> Option<(PathBuf, SystemTime)> {
    let mut newest = None;
    // A conversation started on a previous day may still be in use.
    for year in entries(root) {
        for month in entries(&year) {
            for day in entries(&month) {
                let logs = entries(&day).filter(|p| p.extension().is_some_and(|v| v == "jsonl"));
                if let Some(pair) = latest(logs)
                    && newest.as_ref().is_none_or(|(_, t)| pair.1 > *t)
                {
                    newest = Some(pair);
                }
            }
        }
    }
    newest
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
    fn git(&mut self, dir: &Path) -> Option<Git> {
        if !dir.join("HEAD").is_file() {
            return None;
        }
        let refs = git(dir, &["for-each-ref", "--format=%(objectname) %(refname)"])?;
        if let Some((key, value)) = &self.git
            && key == &refs
        {
            return Some(*value);
        }
        let data = Git {
            all: git(dir, &["rev-list", "--count", "--all"])?.parse().ok()?,
            home: counts(dir, "refs/heads/ruukr", "refs/remotes/origin/ruukr"),
            neuzot: counts(dir, "refs/heads/proj/neuzot", "refs/remotes/neuzot/main"),
        };
        // Retry incomplete samples after a timeout or a missing upstream.
        if data.home.and_then(|b| b.ahead).is_some() && data.neuzot.and_then(|b| b.ahead).is_some()
        {
            self.git = Some((refs, data));
        }
        Some(data)
    }

    pub fn sample(&mut self, home: &Path) -> Status {
        let mut status = Status {
            git: self.git(&home.join("git")),
            ..Default::default()
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let codex = std::env::var_os("CODEX_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".codex"));
        if let Some((path, stamp)) = codex_log(&codex.join("sessions")) {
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
        for (name, base, file) in [
            ("Kun", ".kun/data/threads", "events.jsonl"),
            ("Copilot", ".copilot/session-state", "events.jsonl"),
        ] {
            if let Some((_, stamp)) = latest(entries(&home.join(base)).map(|p| p.join(file))) {
                status.record_activity(name, stamp, now);
            }
        }
        if let Some((_, stamp)) = latest(
            entries(&home.join(".gemini/antigravity-cli/conversations")).filter(|p| {
                matches!(
                    p.extension().and_then(|s| s.to_str()),
                    Some("db" | "db-wal")
                )
            }),
        ) {
            status.record_activity("AGY", stamp, now);
        }
        if let Some(stamp) = modified(&home.join(".local/share/big-pickle/runs.jsonl")) {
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
