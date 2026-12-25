mod gui;
mod quick;
mod sandbox;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File},
    io::{Read, Write},
    os::unix::{fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const INPUTS: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    "apps",
    "crates",
    "tools",
    "check-invariants.sh",
    "verify.sh",
    "os",
];

fn inputs() -> Result<impl Iterator<Item = &'static str>> {
    // Older index exports use Smithay from the registry.
    let vendor = Path::new("smithay").try_exists()?.then_some("smithay");
    Ok(INPUTS.iter().copied().chain(vendor))
}

#[derive(Parser)]
#[command(about = "Offline, isolated Neuzot checks with resumable evidence")]
struct Cli {
    #[command(subcommand)]
    action: Action,
    #[arg(long, global=true, default_value_t=1200, value_parser=clap::value_parser!(u64).range(1..))]
    timeout: u64,
}

#[derive(Subcommand)]
enum Action {
    /// List full and feature-specific GUI checks
    Suites,
    /// Run doctor followed by crates, GUI stages (see suites), services or os
    Run {
        stages: Vec<String>,
        #[arg(long, default_value = "")]
        goal: String,
    },
    Status {
        id: Option<String>,
    },
    Resume {
        id: Option<String>,
    },
    #[command(hide = true)]
    Probe {
        namespaces: Vec<PathBuf>,
    },
    #[command(hide = true)]
    Clients {
        #[command(subcommand)]
        check: Option<quick::Check>,
    },
}

#[derive(Serialize, Deserialize)]
struct State {
    goal: String,
    stages: Vec<String>,
    source: String,
    jobs: usize,
    head: String,
    attempts: Vec<Attempt>,
    status: String,
}

#[derive(Serialize, Deserialize)]
struct Attempt {
    stage: String,
    status: String,
    log: PathBuf,
    seconds: Option<f64>,
    exit: Option<i32>,
    bytes: Option<u64>,
}

fn output(cmd: &mut Command) -> Result<String> {
    let result = cmd.output().with_context(|| format!("starting {cmd:?}"))?;
    ensure!(
        result.status.success(),
        "{cmd:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(String::from_utf8(result.stdout)?.trim().to_owned())
}

fn fingerprint() -> Result<String> {
    let mut hash = Sha256::new();
    for base in inputs()? {
        for entry in walkdir::WalkDir::new(base)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| {
                e.path() != Path::new("os/out")
                    && e.path() != Path::new("tools/neuzot-lab/target")
                    && e.path() != Path::new("tools/neuzot-keymap/target")
                    && e.path() != Path::new("tools/neuzot-keymap/out")
                    && e.file_name() != "__pycache__"
            })
        {
            let entry = entry?;
            let path = entry.path();
            let data = if entry.file_type().is_symlink() {
                fs::read_link(path)?.as_os_str().as_encoded_bytes().to_vec()
            } else if entry.file_type().is_file() {
                fs::read(path)?
            } else {
                continue;
            };
            hash.update(path.as_os_str().as_encoded_bytes());
            hash.update([0]);
            hash.update(entry.metadata()?.mode().to_string());
            hash.update(Sha256::digest(data));
        }
    }
    hash.update(output(Command::new("rustc").arg("-Vv"))?);
    Ok(format!("{:x}", hash.finalize()))
}

fn validate(stage: &str) -> Result<()> {
    ensure!(
        gui::graphical(stage)
            || matches!(stage, "doctor" | "services" | "os")
            || stage.strip_prefix("neuzot-").is_some_and(|s| !s.is_empty()
                && s.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')),
        "unknown stage: {stage}; see tools/lab suites"
    );
    Ok(())
}

impl State {
    fn save(&self, dir: &Path) -> Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut tmp, self)?;
        tmp.as_file().sync_all()?;
        tmp.persist(dir.join("state.json"))?;
        Ok(())
    }

    fn prepare_resume(&mut self, source: &str) -> Result<()> {
        ensure!(
            self.source == source && self.status != "inputs-changed",
            "inputs changed; start a fresh run: tools/lab run {}",
            self.stages
                .iter()
                .skip(1)
                .cloned()
                .collect::<Vec<_>>()
                .join(" ")
        );
        ensure!(
            self.status != "pass",
            "already passed; use run for an independent check"
        );
        for row in &mut self.attempts {
            if row.status == "running" {
                row.status = "interrupted".into();
            }
        }
        Ok(())
    }

    fn latest(&self, stage: &str) -> Option<&str> {
        self.attempts
            .iter()
            .rev()
            .find(|a| a.stage == stage)
            .map(|a| a.status.as_str())
    }

    fn finished(&self) -> bool {
        self.stages.iter().all(|s| self.latest(s) == Some("pass"))
    }

    fn exhausted(&self, stage: &str) -> bool {
        self.attempts
            .iter()
            .filter(|a| a.stage == stage && a.status != "pass")
            .count()
            >= 3
    }

    fn run(&mut self, dir: &Path, target: &Path, timeout: Duration) -> Result<bool> {
        ensure!(
            self.stages.first().is_some_and(|s| s == "doctor"),
            "missing doctor"
        );
        for stage in &self.stages {
            validate(stage)?;
        }
        let stop = Arc::new(AtomicBool::new(false));
        for sig in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
            signal_hook::flag::register(sig, stop.clone())?;
        }
        println!("{}", dir.display());
        for stage in &self.stages {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            if stage != "doctor" && self.latest(stage) == Some("pass") {
                continue;
            }
            if self.exhausted(stage) {
                eprintln!("{stage}: retry limit reached");
                if stage == "doctor" {
                    break;
                }
                continue;
            }
            let folder = dir.join(format!("{:02}-{stage}", self.attempts.len()));
            let out = folder.join("out");
            fs::create_dir_all(&out)?;
            let log = folder.join("run.log");
            let mut file = File::create(&log)?;
            self.attempts.push(Attempt {
                stage: stage.clone(),
                log: log.clone(),
                status: "running".into(),
                seconds: None,
                exit: None,
                bytes: None,
            });
            self.status = "running".into();
            self.save(dir)?;
            let start = Instant::now();
            let result = sandbox::command(stage, target, &out, self.jobs)
                .and_then(|mut cmd| execute(&mut cmd, &file, timeout, &stop));
            let (code, reason) = match result {
                Ok(v) => v,
                Err(error) => {
                    writeln!(file, "{error:#}")?;
                    (1, Some("launcher"))
                }
            };
            let data = fs::read(&log)?;
            let text = String::from_utf8_lossy(&data);
            let status = reason.unwrap_or_else(|| {
                if code != 0 {
                    classify(stage, &text)
                } else if gui::graphical(stage) && !evidence(stage, &out, &text) {
                    "missing-evidence"
                } else {
                    "pass"
                }
            });
            let seconds = (start.elapsed().as_millis() as f64) / 1000.;
            let row = self.attempts.last_mut().unwrap();
            row.status = status.into();
            row.seconds = Some(seconds);
            row.exit = Some(code);
            row.bytes = Some(data.len() as u64);
            self.save(dir)?;
            println!("{stage} {status} {seconds:.3} s");
            if gui::graphical(stage) {
                for line in text
                    .lines()
                    .filter(|line| line.starts_with("SKIP ") || line.starts_with("Missing "))
                {
                    println!("  {line}");
                }
            }
            if status != "pass" {
                eprintln!("{}", log.display());
                if stage == "doctor"
                    || matches!(status, "timeout" | "interrupted" | "launcher" | "isolation")
                {
                    break;
                }
            }
        }
        self.status = if fingerprint()? != self.source {
            "inputs-changed"
        } else if self.finished() {
            "pass"
        } else {
            "failed"
        }
        .into();
        self.save(dir)?;
        println!("{}", self.status);
        Ok(self.status == "pass")
    }
}

fn execute(
    cmd: &mut Command,
    log: &File,
    timeout: Duration,
    stop: &AtomicBool,
) -> Result<(i32, Option<&'static str>)> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log.try_clone()?)
        .process_group(0)
        .spawn()?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok((status.code().unwrap_or(1), None));
        }
        let interrupted = stop.load(Ordering::Relaxed);
        if interrupted || start.elapsed() >= timeout {
            // Killing this bwrap instance tears down only its private PID namespace.
            child.kill()?;
            child.wait()?;
            return Ok(if interrupted {
                (130, Some("interrupted"))
            } else {
                (124, Some("timeout"))
            });
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn classify(stage: &str, log: &str) -> &'static str {
    let has = |terms: &[&str]| terms.iter().any(|t| log.contains(t));
    if stage == "doctor" || has(&["bwrap:", "Operation not permitted"]) {
        "isolation"
    } else if has(&["Missing ", "offline mode"])
        || log.lines().any(|line| {
            // Fedora's exception hook also reports its missing config in the sandbox.
            line.contains("No such file or directory")
                && !line.starts_with("Can't open '/etc/abrt/")
        })
    {
        "dependency"
    } else if has(&["panicked", "SIGABRT", "SIGSEGV"]) {
        "crash/panic"
    } else if has(&["could not compile", "FAIL check", "FAIL clippy"]) {
        "build/lint"
    } else {
        "verification"
    }
}

fn evidence(stage: &str, out: &Path, log: &str) -> bool {
    let Ok(entries) = fs::read_dir(out) else {
        return false;
    };
    let dirs: Vec<_> = entries
        .flatten()
        .filter(|e| e.file_name().as_encoded_bytes().starts_with(b"neuzot-gui-"))
        .collect();
    let [entry] = dirs.as_slice() else {
        return false;
    };
    let dir = entry.path();
    if !fs::read_to_string(dir.join("exit-code")).is_ok_and(|s| s.trim() == "0") {
        return false;
    }
    if stage == "keyhub-gui" {
        return quick::keyhub_gui::evidence(&dir, log);
    }
    if stage == "session-recovery" {
        return quick::session_recovery::evidence(&dir, log);
    }
    if stage == "notify-osd" {
        return quick::notify_osd::evidence(&dir, log);
    }
    if stage == "native-ime" {
        return quick::native_ime::evidence(&dir, log);
    }
    let marker = match stage {
        "desktop-state" => return quick::desktop_state::evidence(&dir, log),
        "extractor-gui" => return quick::extractor::evidence(&dir, log),
        "memo-formats" => return quick::memo_markdown::formats::evidence(&dir, log),
        "memo-markdown" => return quick::memo_markdown::evidence(&dir, log),
        "quick" => "PASS quick Wayland",
        "drawer-stress" => "PASS drawer IPC stress",
        _ => return false,
    };
    if !log.contains(marker) {
        return false;
    }
    if stage == "drawer-stress"
        && ![
            ("drawer-1280.png", "1280x800 pid=", 1280u32, 800u32),
            ("drawer-5120.png", "5120x2160 pid=", 5120, 2160),
            ("idle-lock.png", "PASS private idle lock", 5120, 2160),
        ]
        .into_iter()
        .all(|(file, marker, width, height)| {
            let mut header = [0; 24];
            log.contains(marker)
                && File::open(dir.join(file))
                    .and_then(|mut f| f.read_exact(&mut header))
                    .is_ok()
                && header[..8] == *b"\x89PNG\r\n\x1a\n"
                && header[16..20] == width.to_be_bytes()
                && header[20..24] == height.to_be_bytes()
        })
    {
        return false;
    }
    dir.join("run.log").is_file()
        && fs::read_dir(dir).is_ok_and(|files| {
            files.flatten().any(|file| {
                let path = file.path();
                let mut header = [0; 8];
                path.extension().is_some_and(|ext| ext == "png")
                    && File::open(path)
                        .and_then(|mut f| f.read_exact(&mut header))
                        .is_ok()
                    && header == *b"\x89PNG\r\n\x1a\n"
            })
        })
}

fn checkpoint(runs: &Path, id: Option<String>) -> Result<PathBuf> {
    if let Some(id) = id {
        ensure!(
            !id.is_empty()
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')),
            "invalid run ID"
        );
        return Ok(runs.join(id));
    }
    fs::read_dir(runs)?
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            Some((
                path.join("state.json").metadata().ok()?.modified().ok()?,
                path,
            ))
        })
        .max()
        .map(|(_, path)| path)
        .context("no checkpoints")
}

fn main() -> Result<ExitCode> {
    let cli = Cli::parse();
    match &cli.action {
        Action::Suites => {
            gui::list();
            return Ok(ExitCode::SUCCESS);
        }
        Action::Probe { namespaces } => {
            sandbox::probe(namespaces)?;
            return Ok(ExitCode::SUCCESS);
        }
        Action::Clients { check } => {
            quick::clients(check.unwrap_or_default())?;
            return Ok(ExitCode::SUCCESS);
        }
        _ => {}
    }
    // tools/lab selects the checkout. Cargo may reuse a binary built elsewhere.
    let root = env::current_dir()?;
    ensure!(root.join("tools/lab").is_file(), "run via tools/lab");
    let hash = format!("{:x}", Sha256::digest(root.as_os_str().as_encoded_bytes()));
    let home = PathBuf::from(env::var_os("HOME").context("HOME is missing")?);
    let runs = home.join(".local/state/neuzot-lab").join(&hash[..12]);
    let target = home
        .join(".cache/neuzot-test/managed-v1")
        .join(&hash[..12])
        .join("target");
    fs::create_dir_all(&runs)?;
    let lock = File::options()
        .create(true)
        .append(true)
        .open(runs.join(".lock"))?;
    let busy = match lock.try_lock() {
        Ok(()) => false,
        Err(fs::TryLockError::WouldBlock) => true,
        Err(fs::TryLockError::Error(e)) => return Err(e.into()),
    };
    let status = matches!(cli.action, Action::Status { .. });
    ensure!(!busy || status, "lab busy; use status");
    let (dir, mut state) = match cli.action {
        Action::Run { stages, goal } => {
            let mut plan = vec!["doctor".to_owned()];
            for stage in stages {
                validate(&stage)?;
                if !plan.contains(&stage) {
                    plan.push(stage)
                }
            }
            let date = output(Command::new("date").arg("+%Y%m%d-%H%M%S-"))?;
            let dir = tempfile::Builder::new()
                .prefix(&date)
                .rand_bytes(8)
                .tempdir_in(&runs)?
                .keep();
            (
                dir,
                State {
                    goal,
                    stages: plan,
                    source: fingerprint()?,
                    jobs: (thread::available_parallelism()?.get() / 2).clamp(1, 6),
                    head: if root.join(".git").try_exists()? {
                        output(Command::new("git").args(["rev-parse", "HEAD"]))?
                    } else {
                        "index export".into()
                    },
                    attempts: vec![],
                    status: "new".into(),
                },
            )
        }
        Action::Status { id } | Action::Resume { id } => {
            let dir = checkpoint(&runs, id)?;
            let mut state: State = serde_json::from_reader(
                File::open(dir.join("state.json")).context("unknown run ID")?,
            )?;
            if status {
                let show = |s: &str| {
                    if !busy && s == "running" {
                        "interrupted".to_owned()
                    } else {
                        s.to_owned()
                    }
                };
                println!("{} {} {}", dir.display(), state.goal, show(&state.status));
                for a in state.attempts {
                    println!(
                        "{} {} {} {}",
                        a.stage,
                        show(&a.status),
                        a.seconds.map_or("-".into(), |s| s.to_string()),
                        a.log.display()
                    );
                }
                return Ok(ExitCode::SUCCESS);
            }
            state.prepare_resume(&fingerprint()?)?;
            (dir, state)
        }
        _ => bail!("invalid action"),
    };
    fs::create_dir_all(&target)?;
    Ok(
        if state.run(&dir, &target, Duration::from_secs(cli.timeout))? {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        },
    )
}
