//! Each invocation owns one cancellable process group and one PID slot.
use crate::{LlmError, PromptInput, StreamEvent, execution::Decoder};
use std::collections::HashMap;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicU32, Ordering},
    mpsc,
};
use std::thread;
use zeroize::Zeroizing;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
}

/// Configure the command and return every value that must be masked in its output.
pub trait CredentialProvider: Send + 'static {
    fn apply(
        &self,
        command: &mut Command,
        provider: &str,
    ) -> Result<Vec<Zeroizing<Vec<u8>>>, LlmError>;
}

pub struct NoCredentials;

impl CredentialProvider for NoCredentials {
    fn apply(&self, _: &mut Command, _: &str) -> Result<Vec<Zeroizing<Vec<u8>>>, LlmError> {
        Ok(Vec::new())
    }
}

/// Parses the `starttime` field (22nd, index 19 after `)`) from `/proc/<pid>/stat`.
/// `comm` may contain spaces and parentheses, so split after its final `)`.
fn start_time_from_stat(stat: &str) -> Option<u64> {
    let fields = stat.rsplit_once(')')?.1.trim_start();
    fields.split_whitespace().nth(19)?.parse().ok()
}

fn process_start_time(pid: u32) -> Option<u64> {
    let stat = fs::read(format!("/proc/{pid}/stat")).ok()?;
    start_time_from_stat(&String::from_utf8_lossy(&stat))
}

/// Identity of children spawned by this process, keyed by PID. A PID alone is
/// not enough: it can be recycled after the child exits.
fn process_registry() -> &'static Mutex<HashMap<u32, u64>> {
    static REGISTRY: OnceLock<Mutex<HashMap<u32, u64>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn register_child(pid: u32) -> io::Result<()> {
    let started = process_start_time(pid).ok_or(io::ErrorKind::NotFound)?;
    let mut registry = process_registry()
        .lock()
        .map_err(|_| io::ErrorKind::Other)?;
    registry.insert(pid, started);
    Ok(())
}

fn unregister_child(pid: u32) {
    if let Ok(mut registry) = process_registry().lock() {
        registry.remove(&pid);
    }
}

// Linux PIDs fit below bit 31. Reserve a unique pending ticket before the
// background thread starts, so an old worker cannot claim a newer request.
const PENDING: u32 = 1 << 31;
static NEXT_TICKET: AtomicU32 = AtomicU32::new(1);

pub fn kill_pid(pid_slot: &Arc<AtomicU32>) {
    signal_group(pid_slot.swap(0, Ordering::SeqCst), libc::SIGTERM);
}

/// Force cancellation for a caller that cannot leave a CLI waiting for input.
pub fn kill_group(pid_slot: &Arc<AtomicU32>) {
    signal_group(pid_slot.swap(0, Ordering::SeqCst), libc::SIGKILL);
}

fn signal_group(pid: u32, signal: libc::c_int) {
    if let Some(started) = signal_if_owned(pid, None, signal)
        && signal == libc::SIGTERM
    {
        // A CLI may ignore TERM or leave a descendant holding either pipe.
        // Never look up the replacement request through the caller's slot.
        thread::spawn(move || {
            thread::sleep(std::time::Duration::from_millis(250));
            signal_if_owned(pid, Some(started), libc::SIGKILL);
        });
    }
}

fn signal_if_owned(pid: u32, expected: Option<u64>, signal: libc::c_int) -> Option<u64> {
    if pid == 0 || pid & PENDING != 0 {
        return None;
    }
    let registry = process_registry().lock().ok()?;
    let &started = registry.get(&pid)?;
    if expected.is_some_and(|old| old != started) || process_start_time(pid) != Some(started) {
        return None;
    }
    // SAFETY: pid is a positive, tracked group leader created by process_group(0).
    let sent = unsafe { libc::kill(-(pid as libc::pid_t), signal) };
    (sent == 0).then_some(started)
}

/// Retry only a transient local refusal before a process exists. Once a
/// child starts even a broken pipe can mean the request has been accepted.
fn start_once_or_retry<T>(
    mut current: impl FnMut() -> bool,
    mut spawn: impl FnMut() -> std::io::Result<T>,
) -> Option<(std::io::Result<T>, u8)> {
    if !current() {
        return None;
    }
    let first = spawn();
    if first.as_ref().is_err_and(|e| {
        matches!(
            e.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
        )
    }) {
        thread::sleep(std::time::Duration::from_millis(35));
        return current().then(|| (spawn(), 1));
    }
    Some((first, 0))
}

/// CLI keys can span reads, JSON string escapes or several decoded deltas.
/// Hold back possible prefixes and merge overlapping matches before emitting.
struct Redactor<'a> {
    keys: &'a [Zeroizing<Vec<u8>>],
    pending: Zeroizing<String>,
    masked: usize,
}

impl<'a> Redactor<'a> {
    fn new(keys: &'a [Zeroizing<Vec<u8>>]) -> Self {
        Self {
            keys,
            pending: Zeroizing::new(String::new()),
            masked: 0,
        }
    }

    fn push(&mut self, text: &str, last: bool) -> String {
        if self.keys.is_empty() {
            return text.to_owned();
        }
        self.pending.push_str(text);
        let mut safe = String::new();
        let mut consumed = 0;
        for (offset, ch) in self.pending.char_indices() {
            let rest = &self.pending.as_bytes()[offset..];
            if !last
                && self
                    .keys
                    .iter()
                    .any(|k| k.len() > rest.len() && k.starts_with(rest))
            {
                break;
            }
            if let Some(len) = self
                .keys
                .iter()
                .filter(|k| !k.is_empty() && rest.starts_with(k))
                .map(|k| k.len())
                .max()
            {
                if self.masked <= offset {
                    safe.push_str("[redacted]");
                }
                self.masked = self.masked.max(offset + len);
            }
            if offset >= self.masked {
                safe.push(ch);
            }
            consumed = offset + ch.len_utf8();
        }
        self.pending.drain(..consumed);
        self.masked = self.masked.saturating_sub(consumed);
        safe
    }
}

/// Count bytes before decoding, including ignored JSON fields and partial lines.
struct OutputPipe<R> {
    reader: R,
    remaining: usize,
}

impl<R: Read> OutputPipe<R> {
    fn stream(mut self, mut emit: impl FnMut(&str, bool)) -> Result<(), LlmError> {
        let mut buf = [0; 4096];
        let mut pending = Vec::new();
        loop {
            let n = match self.reader.read(&mut buf) {
                Ok(0) => {
                    emit(&String::from_utf8_lossy(&pending), true);
                    return Ok(());
                }
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(LlmError::OutputRead(e.kind())),
            };
            self.remaining = self.remaining.checked_sub(n).ok_or(LlmError::OutputLimit)?;
            pending.extend_from_slice(&buf[..n]);
            let mut rest = pending.as_slice();
            while !rest.is_empty() {
                match std::str::from_utf8(rest) {
                    Ok(valid) => {
                        emit(valid, false);
                        rest = &[];
                    }
                    Err(error) => {
                        let (valid, invalid) = rest.split_at(error.valid_up_to());
                        if !valid.is_empty() {
                            emit(std::str::from_utf8(valid).unwrap(), false);
                        }
                        rest = invalid;
                        let Some(len) = error.error_len() else { break };
                        emit("\u{fffd}", false);
                        rest = &invalid[len..];
                    }
                }
            }
            pending.drain(..pending.len() - rest.len());
        }
    }
}

fn write_input(
    mut stdin: std::process::ChildStdin,
    rx: mpsc::Receiver<String>,
    slot: &AtomicU32,
    pid: u32,
) -> io::Result<()> {
    loop {
        // A one-shot prompt is queued before spawn. Interactive senders may
        // remain open after the provider exits.
        match rx.recv_timeout(std::time::Duration::from_millis(25)) {
            Ok(line) => {
                stdin.write_all(line.as_bytes())?;
                stdin.flush()?;
            }
            Err(mpsc::RecvTimeoutError::Timeout) if slot.load(Ordering::SeqCst) == pid => continue,
            Err(_) => return Ok(()),
        }
    }
}

fn combine_pipes(
    output: Result<(), LlmError>,
    diagnostics: Result<String, LlmError>,
) -> Result<String, LlmError> {
    // Killing the group for one overrun may interrupt the other pipe.
    match (output, diagnostics) {
        (_, Err(LlmError::OutputLimit)) => Err(LlmError::OutputLimit),
        (Err(error), _) => Err(error),
        (Ok(()), diagnostics) => diagnostics,
    }
}

fn drain_output(
    child: &mut Child,
    pid: &AtomicU32,
    output_limit: usize,
    keys: &[Zeroizing<Vec<u8>>],
    decoder: &mut Decoder,
    tx: impl Fn(StreamEvent) + Clone + Send,
) -> Result<String, LlmError> {
    let child_pid = child.id();
    let stderr = child.stderr.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    // Drain both pipes before reaping the leader. Descendants can still
    // hold descriptors after it exits and cancellation needs its identity.
    thread::scope(|scope| {
        let mut stderr_mask = Redactor::new(keys);
        let err_tx = tx.clone();
        let errors = scope.spawn(move || {
            let mut text = String::new();
            let pipe = OutputPipe {
                reader: stderr,
                remaining: output_limit,
            };
            let result = pipe.stream(|chunk, last| {
                let safe = stderr_mask.push(chunk, last);
                if !safe.is_empty() && pid.load(Ordering::SeqCst) == child_pid {
                    text.push_str(&safe);
                    err_tx(StreamEvent::Stderr(safe));
                }
            });
            if result.is_err() {
                signal_group(child_pid, libc::SIGKILL);
            }
            result.map(|_| text)
        });

        let mut mask = Redactor::new(keys);
        let pipe = OutputPipe {
            reader: stdout,
            remaining: output_limit,
        };
        let output = pipe.stream(|chunk, last| {
            for piece in decoder.ingest(chunk, last) {
                let safe = mask.push(&piece, false);
                if !safe.is_empty() && pid.load(Ordering::SeqCst) == child_pid {
                    tx(StreamEvent::Chunk(safe));
                }
            }
            if let Some(detail) = decoder.take_diagnostic()
                && pid.load(Ordering::SeqCst) == child_pid
            {
                tx(StreamEvent::Stderr(Redactor::new(keys).push(&detail, true)));
            }
        });
        if output.is_err() {
            signal_group(child_pid, libc::SIGKILL);
        } else {
            let tail = mask.push("", true);
            if !tail.is_empty() && pid.load(Ordering::SeqCst) == child_pid {
                tx(StreamEvent::Chunk(tail));
            }
        }
        let diagnostics = errors
            .join()
            .unwrap_or(Err(LlmError::OutputRead(io::ErrorKind::Other)));
        combine_pipes(output, diagnostics)
    })
}

/// Reserve the slot synchronously so even a cancellation during credential
/// lookup is effective. A cancelled request emits no completion event.
pub fn run_stream(
    spec: CommandSpec,
    provider: &'static str,
    credentials: impl CredentialProvider,
    pid: Arc<AtomicU32>,
    input: PromptInput,
    output_limit: usize,
    tx: impl Fn(StreamEvent) + Clone + Send + 'static,
) {
    let ticket = PENDING | NEXT_TICKET.fetch_add(1, Ordering::Relaxed);
    signal_group(pid.swap(ticket, Ordering::SeqCst), libc::SIGTERM);
    thread::spawn(move || {
        let current = || pid.load(Ordering::SeqCst) == ticket;
        if !current() {
            return;
        }
        let mut decoder = Decoder::new(provider, input.context_turns);
        let refused = |error, retries| {
            if pid
                .compare_exchange(ticket, 0, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                tx(StreamEvent::Done {
                    error: Some(error),
                    report: crate::Report {
                        retries,
                        ..Default::default()
                    },
                });
            }
        };
        let mut cmd = Command::new(spec.program);
        cmd.args(spec.args).envs(spec.env);
        if let Some(cwd) = spec.cwd {
            cmd.current_dir(cwd);
        }
        let keys = match credentials.apply(&mut cmd, provider) {
            Ok(keys) => keys,
            Err(error) => return refused(error, 0),
        };
        cmd.process_group(0)
            .env("NO_COLOR", "1")
            .env("TERM", "dumb")
            .stdin(if input.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let Some((started, retries)) = start_once_or_retry(current, || cmd.spawn()) else {
            return;
        };
        drop(cmd);
        let mut child = match started {
            Ok(child) => child,
            Err(e) => return refused(LlmError::Spawn(e.kind()), retries),
        };
        let child_pid = child.id();
        let tracked = register_child(child_pid);
        if tracked.is_err()
            || pid
                .compare_exchange(ticket, child_pid, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
        {
            // SAFETY: we still own this unreaped child and its new group.
            unsafe {
                libc::kill(-(child_pid as libc::pid_t), libc::SIGKILL);
            }
            let _ = child.wait();
            unregister_child(child_pid);
            if let Err(error) = tracked {
                refused(LlmError::Wait(error.kind()), retries);
            }
            return;
        }
        let writer = input.stdin.zip(child.stdin.take()).map(|(rx, stdin)| {
            let slot = Arc::clone(&pid);
            thread::spawn(move || write_input(stdin, rx, &slot, child_pid))
        });
        let diagnostics = drain_output(
            &mut child,
            &pid,
            output_limit,
            &keys,
            &mut decoder,
            tx.clone(),
        );
        let status = child.wait();
        let owned = pid
            .compare_exchange(child_pid, 0, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok();
        unregister_child(child_pid);
        let sent = writer.is_none_or(|writer| matches!(writer.join(), Ok(Ok(()))));
        if !owned {
            return;
        }
        let error = match (status, diagnostics) {
            (_, Err(error)) => Some(error),
            (Err(e), _) => Some(LlmError::Wait(e.kind())),
            (Ok(s), _) if s.success() => (!sent).then_some(LlmError::InputInterrupted),
            (_, Ok(stderr)) if !stderr.trim().is_empty() => {
                Some(LlmError::Stderr(stderr.trim().to_owned()))
            }
            (Ok(s), _) => Some(LlmError::Exit(s.code())),
        };
        let (error, mut report) = decoder.finish(error, retries);
        for label in [&mut report.model, &mut report.effort]
            .into_iter()
            .flatten()
        {
            *label = Redactor::new(&keys).push(label, true);
        }
        tx(StreamEvent::Done { error, report });
    });
}

#[cfg(test)]
mod tests;
