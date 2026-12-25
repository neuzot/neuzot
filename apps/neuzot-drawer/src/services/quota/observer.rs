use super::{Book, Command, GROUPS, Row, Snapshot, agy, codex, google, wake};
use crate::services::ai_backend::AgentPaths;
use notify::{EventKind, RecursiveMode, Watcher};
use std::{
    fs,
    path::PathBuf,
    process::Command as Process,
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

pub(super) enum Message {
    User(Command),
    Google(String),
    Log(PathBuf),
    Activity,
    Identity(bool),
    Model,
    Result(u64, Box<[Option<Row>; 4]>),
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn watch(agents: &AgentPaths, tx: wake::Sender) -> Option<notify::RecommendedWatcher> {
    let mut w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        let Ok(event) = res else { return };
        if matches!(event.kind, EventKind::Access(_)) {
            return;
        }
        for p in event.paths {
            let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if name.ends_with(".jsonl") {
                tx.send(Message::Log(p));
            } else if name == "settings.json" {
                tx.send(Message::Model);
            } else if matches!(name, "auth.json" | "antigravity-oauth-token") {
                tx.send(Message::Identity(name == "auth.json"));
            }
        }
    })
    .ok()?;
    for dir in [&agents.codex, &agents.agy] {
        let _ = w.watch(dir, RecursiveMode::NonRecursive);
    }
    let _ = w.watch(&agents.codex_sessions(), RecursiveMode::Recursive);
    Some(w)
}

fn notify(group: usize) {
    let _ = Process::new("/usr/bin/timeout")
        .args(["5", "/usr/bin/notify-send"])
        .args([
            "-a",
            "Neuzot",
            GROUPS[group],
            "5시간과 주간 한도를 모두 다시 사용할 수 있습니다.",
        ])
        .status();
}

#[derive(Default)]
struct State {
    book: Book,
    codex_stamp: i64,
    epoch: u64,
    running: bool,
    requested: Option<u64>,
    last_request: u64,
    deferred: [bool; 4],
}
impl State {
    fn codex(&mut self, (stamp, pair): codex::Sample, at: u64) -> bool {
        if stamp <= self.codex_stamp || stamp > (at as i64 + 1) * 1000 {
            return false;
        }
        self.codex_stamp = stamp;
        self.book.observe(0, pair, at)
    }
    fn reset(&mut self, codex: bool, at: u64) {
        if codex {
            self.book.clear(0);
            self.codex_stamp = (at as i64) * 1000;
        } else {
            self.book.clear(1);
            self.book.clear(2);
            self.epoch += 1;
            self.requested = None;
            self.deferred = [false; 4];
        }
    }
    fn tick(&mut self, at: u64) -> bool {
        if self.running {
            for (i, row) in self.book.view.rows[2..].iter().enumerate() {
                self.deferred[i] |= row.remaining == Some(0.)
                    && row
                        .reset_at
                        .is_some_and(|t| t > self.last_request && t <= at);
            }
            self.book.expire(at);
            return false;
        }
        let missing = std::mem::take(&mut self.deferred)
            .into_iter()
            .enumerate()
            .any(|(i, due)| due && self.book.view.rows[i + 2].pending);
        if self.book.expire(at) || missing {
            self.requested = Some(at);
        }
        if self.requested.is_none_or(|t| t > at) {
            return false;
        }
        self.running = true;
        self.requested = None;
        self.last_request = at;
        true
    }
    fn next(&self) -> Option<u64> {
        self.book
            .deadline()
            .into_iter()
            .chain(self.requested.filter(|_| !self.running))
            .min()
    }
}
pub(super) fn run(
    home: PathBuf,
    tx: wake::Sender,
    rx: wake::Receiver,
    emit: impl Fn(Snapshot) -> bool,
) {
    let agents = AgentPaths::current();
    let root = agents.codex_sessions();
    let muted = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"))
        .join("neuzot/quota-alerts-off");
    let status = tx.clone();
    let google = google::spawn(home.clone(), move |s| status.send(Message::Google(s)));
    let mut watcher = watch(agents, tx.clone());
    let mut state = State::default();
    state.book.view.alerts = !muted.exists();
    state.book.view.agy_model = agy::model(&agents.agy);
    let mut last = None;
    let mut published = Vec::new();
    let mut monitor = crate::services::agent_metrics::Monitor::default();
    let mut weekly_costs = [None; 3];
    let mut last_resets = [None; 3];
    let mut cost_dirty = false;
    let mut cost_due: Option<u64> = None;
    let mut last_cost_at = 0;
    tx.send(Message::User(Command::Refresh));
    while let Ok(batch) = rx.wait([state.next(), cost_due].into_iter().flatten().min()) {
        let at = now();
        let mut refresh = false;
        let mut cost_now = false;
        let mut paths = std::collections::HashSet::new();
        for msg in batch {
            match msg {
                Message::User(Command::Alerts(enabled)) => {
                    let result = if enabled {
                        fs::remove_file(&muted)
                    } else {
                        fs::create_dir_all(muted.parent().unwrap())
                            .and_then(|_| fs::File::create_new(&muted).map(drop))
                    };
                    if result.is_ok() || enabled != muted.exists() {
                        state.book.view.alerts = enabled;
                    }
                }
                Message::User(Command::Connect) => {
                    let _ = google.send(google::Command::Connect);
                }
                Message::User(Command::Disconnect) => {
                    let _ = google.send(google::Command::Disconnect);
                }
                Message::User(Command::Refresh) => {
                    refresh = true;
                    cost_now = true;
                    if !state.running {
                        state.requested = Some(at)
                    }
                }
                Message::Google(s) => state.book.view.google = s,
                Message::Log(p) => {
                    if p.starts_with(&root) {
                        paths.insert(p);
                    }
                }
                Message::Identity(is_codex) => {
                    state.reset(is_codex, at);
                    let groups = if is_codex { 0..1 } else { 1..3 };
                    for g in groups {
                        weekly_costs[g] = None;
                        last_resets[g] = None;
                    }
                    cost_dirty = true;
                }
                Message::Model => state.book.view.agy_model = agy::model(&agents.agy),
                Message::Activity => {
                    // Only actual usage writes schedule a trailing refresh. Never run
                    // a repeating command for an idle dashboard.
                    cost_dirty = true;
                    state
                        .requested
                        .get_or_insert((at + 2).max(state.last_request + 60));
                }
                Message::Result(epoch, rows) => {
                    state.running = false;
                    cost_now = true;
                    if epoch == state.epoch {
                        for (j, pair) in rows.as_chunks::<2>().0.iter().enumerate() {
                            if state.book.observe(j + 1, [pair[0], pair[1]], at) {
                                notify(j + 1)
                            }
                        }
                    }
                }
            }
        }
        if !paths.is_empty() {
            cost_dirty = true;
        }
        if refresh {
            if watcher.is_none() || last.is_some() {
                watcher = watch(agents, tx.clone());
            }
            state.book.view.agy_model = agy::model(&agents.agy);
        }
        let newest = paths
            .iter()
            .filter_map(|p| codex::read(p))
            .chain(refresh.then(|| codex::latest(&root)).flatten())
            .max_by_key(|s| s.0);
        if let Some(s) = newest
            && state.codex(s, at)
        {
            notify(0)
        }
        if state.tick(now()) {
            let reply = tx.clone();
            let path = home.clone();
            let epoch = state.epoch;
            if thread::Builder::new()
                .name("agy-usage".into())
                .spawn(move || reply.send(Message::Result(epoch, Box::new(agy::read(&path)))))
                .is_err()
            {
                state.running = false
            }
        }
        let at = now();
        let resets: [Option<u64>; 3] = std::array::from_fn(|g| {
            let row = state.book.view.rows[2 * g + 1];
            (!row.pending)
                .then_some(row.reset_at)
                .flatten()
                .filter(|&t| t > at)
        });
        let resets_changed = resets.iter().zip(last_resets).any(|(a, b)| match (*a, b) {
            (Some(x), Some(y)) => x.abs_diff(y) > 60,
            (None, None) => false,
            _ => true,
        });
        if cost_now
            || resets_changed
            || cost_due.is_some_and(|t| t <= at)
            || (cost_dirty && at >= last_cost_at + 30)
        {
            weekly_costs = if resets.iter().any(Option::is_some) {
                monitor.weekly_costs(agents, resets, at)
            } else {
                [None; 3]
            };
            last_resets = resets;
            cost_dirty = false;
            cost_due = None;
            last_cost_at = at;
        } else if cost_dirty {
            cost_due.get_or_insert(last_cost_at + 30);
        }
        for (g, cost) in weekly_costs.into_iter().enumerate() {
            state.book.view.rows[2 * g].cost_usd = None;
            let row = &mut state.book.view.rows[2 * g + 1];
            row.cost_usd = if row.pending || row.reset_at.is_none_or(|t| t <= at) {
                None
            } else {
                cost
            };
        }
        let view = &state.book.view;
        if last.as_ref() != Some(view) {
            let events = view.events(now());
            if events != published {
                let _ = google.send(google::Command::Publish(events.clone()));
                published = events;
            }
            if !emit(view.clone()) {
                break;
            }
            last = Some(view.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watches_the_same_mapped_directories_as_the_model_and_usage_readers() {
        let f = crate::services::agent_metrics::fixture();
        let base = f.0.join(".AI");
        fs::create_dir_all(base.join("api/sessions/2026/12/25")).unwrap();
        fs::create_dir_all(base.join("cli")).unwrap();
        fs::write(
            base.join("environment.toml"),
            r#"version = 1
[links]
"~/.codex" = "api"
"~/.gemini/antigravity-cli" = "cli"
"#,
        )
        .unwrap();
        let agents = AgentPaths::from_home(&f.0);
        let (tx, rx) = wake::channel().unwrap();
        let _watcher = watch(&agents, tx).unwrap();
        let log = base.join("api/sessions/2026/12/25/events.jsonl");
        fs::write(&log, "").unwrap();
        fs::write(base.join("cli/settings.json"), r#"{"model":"mapped"}"#).unwrap();
        assert_eq!(agy::model(&agents.agy).as_deref(), Some("mapped"));
        let (mut saw_log, mut saw_model) = (false, false);
        let deadline = now() + 5;
        while !(saw_log && saw_model) && now() < deadline {
            for msg in rx.wait(Some(deadline)).unwrap() {
                match msg {
                    Message::Log(path) => saw_log |= path == log,
                    Message::Model => saw_model = true,
                    _ => {}
                }
            }
        }
        assert!(saw_log && saw_model);
    }

    #[test]
    fn stale_codex_cannot_recover_or_switch_accounts() {
        let mut s = State::default();
        let pair = |n| {
            [Some(Row {
                remaining: Some(n),
                reset_at: Some(200),
                ..Default::default()
            }); 2]
        };
        assert!(!s.codex((1010, pair(0.)), 2));
        assert!(!s.codex((1000, pair(5.)), 2));
        assert!(s.codex((1500, pair(0.4)), 2));
        assert!(!s.codex((1500, pair(0.4)), 2));
        assert!(!s.codex((1600, pair(0.)), 2));
        s.reset(true, 3);
        assert!(!s.codex((3200, pair(1.)), 4));
    }
    #[test]
    fn earlier_query_cannot_swallow_a_later_deadline() {
        let mut s = State {
            running: true,
            last_request: 14,
            ..Default::default()
        };
        s.book.view.rows[2] = Row {
            remaining: Some(0.),
            reset_at: Some(19),
            ..Default::default()
        };
        assert!(!s.tick(19));
        s.running = false;
        assert!(s.tick(20));
        s.running = false;
        assert!(!s.tick(21));
    }
    #[test]
    fn pending_job_coalesces_deadlines() {
        let mut s = State::default();
        for i in 2..6 {
            s.book.view.rows[i] = Row {
                remaining: Some(0.),
                reset_at: Some(19),
                ..Default::default()
            };
        }
        assert_eq!(s.next(), Some(19));
        assert!(s.tick(19));
        assert!(!s.tick(19));
        s.running = false;
        assert!(!s.tick(20));
        assert_eq!(s.next(), None);
    }
}
