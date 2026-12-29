use super::*;
use std::io::ErrorKind;
use std::time::Duration;

#[test]
fn start_time_uses_the_last_parenthesis_in_comm() {
    let stat = "140 (unusual) name ()) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 947 20";
    assert_eq!(start_time_from_stat(stat), Some(947));
    assert_eq!(start_time_from_stat("140 (unfinished) S 1"), None);
}

#[test]
fn stale_registry_entry_cannot_signal_another_group() {
    let mut child = Command::new("/usr/bin/sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .unwrap();
    let pid = child.id();
    let stale = process_start_time(pid).unwrap().wrapping_add(1);
    process_registry().lock().unwrap().insert(pid, stale);
    kill_group(&Arc::new(AtomicU32::new(pid)));
    unregister_child(pid);
    let alive = child.try_wait().unwrap().is_none();
    let _ = child.kill();
    let _ = child.wait();
    assert!(alive);
}

#[test]
fn spawn_retries_only_transient_errors_once_while_current() {
    for (kind, expected) in [
        (ErrorKind::WouldBlock, 1),
        (ErrorKind::Interrupted, 1),
        (ErrorKind::PermissionDenied, 0),
        (ErrorKind::BrokenPipe, 0),
    ] {
        let mut calls = 0;
        let (result, retries) = start_once_or_retry(
            || true,
            || {
                calls += 1;
                Err::<(), _>(kind.into())
            },
        )
        .unwrap();
        assert_eq!(result.unwrap_err().kind(), kind);
        assert_eq!((calls, retries), (1 + expected, expected));
    }

    let mut attempts = 0;
    let mut active = true;
    let stopped = start_once_or_retry(
        || std::mem::take(&mut active),
        || {
            attempts += 1;
            Err::<(), _>(ErrorKind::Interrupted.into())
        },
    );
    assert!(stopped.is_none());
    assert_eq!(attempts, 1);
}

struct DelayedCredentials {
    started: mpsc::Sender<()>,
    resume: mpsc::Receiver<()>,
}

impl CredentialProvider for DelayedCredentials {
    fn apply(&self, _: &mut Command, _: &str) -> Result<Vec<Zeroizing<Vec<u8>>>, LlmError> {
        self.started.send(()).unwrap();
        self.resume.recv_timeout(Duration::from_secs(5)).unwrap();
        Ok(Vec::new())
    }
}

#[test]
fn cancellation_during_credentials_invalidates_the_pending_ticket() {
    let (started, ready) = mpsc::channel();
    let (resume, wait) = mpsc::channel();
    let (tx, events) = mpsc::channel();
    let pid = Arc::new(AtomicU32::new(0));
    run_stream(
        CommandSpec {
            program: "/usr/bin/true".into(),
            args: vec![],
            cwd: None,
            env: vec![],
        },
        "gemini",
        DelayedCredentials {
            started,
            resume: wait,
        },
        pid.clone(),
        PromptInput::default(),
        256,
        move |event| tx.send(event).unwrap(),
    );
    ready.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_ne!(pid.load(Ordering::SeqCst) & PENDING, 0);
    kill_pid(&pid);
    resume.send(()).unwrap();
    assert_eq!(
        events.recv_timeout(Duration::from_secs(5)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
    assert_eq!(pid.load(Ordering::SeqCst), 0);
}

#[test]
fn redaction_preserves_unicode_and_masks_overlaps_and_prefixes() {
    let keys = ["", "abc", "bcde", "abc123", "한글"].map(|k| Zeroizing::new(k.as_bytes().to_vec()));
    let mut mask = Redactor::new(&keys);
    let mut out = String::new();
    for ch in "🙂abcde abc123한글 ab".chars() {
        out.push_str(&mask.push(&ch.to_string(), false));
    }
    out.push_str(&mask.push("", true));
    assert_eq!(out, "🙂[redacted] [redacted][redacted] ab");
}

#[test]
fn pipe_reassembles_utf8_and_counts_invalid_bytes() {
    let bytes = b"\xff\xed\x95\x9c\xf0\x9f\x8c\x88\xfe";
    let reader = bytes
        .chunks(1)
        .fold(Box::new(io::empty()) as Box<dyn Read>, |reader, byte| {
            Box::new(reader.chain(byte))
        });
    let mut output = String::new();
    OutputPipe {
        reader,
        remaining: bytes.len(),
    }
    .stream(|s, _| output.push_str(s))
    .unwrap();
    assert_eq!(output, "�한🌈�");
    let error = OutputPipe {
        reader: bytes.as_slice(),
        remaining: bytes.len() - 1,
    }
    .stream(|_, _| panic!("over-limit output was emitted"))
    .unwrap_err();
    assert_eq!(error, LlmError::OutputLimit);
}

fn local_command(script: &str) -> CommandSpec {
    CommandSpec {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        env: vec![],
        cwd: None,
    }
}

fn fixture(script: &str, limit: usize) -> (Arc<AtomicU32>, mpsc::Receiver<StreamEvent>) {
    let (tx, events) = mpsc::channel();
    let pid = Arc::new(AtomicU32::new(0));
    run_stream(
        local_command(script),
        "gemini",
        NoCredentials,
        pid.clone(),
        PromptInput::default(),
        limit,
        move |event| {
            let _ = tx.send(event);
        },
    );
    (pid, events)
}

#[test]
fn term_escalates_for_ignoring_descendants_holding_the_pipes() {
    let (pid, events) = fixture(
        "(trap '' TERM; printf ready; exec /usr/bin/sleep 15) & wait",
        16,
    );
    assert_eq!(
        events.recv_timeout(Duration::from_secs(5)),
        Ok(StreamEvent::Chunk("ready".into()))
    );
    kill_pid(&pid);
    assert_eq!(
        events.recv_timeout(Duration::from_secs(5)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
}

#[test]
fn exceeding_either_limit_stops_the_group_before_waiting_for_exit() {
    for script in [
        "printf excess; exec /usr/bin/sleep 15",
        "printf excess >&2; exec /usr/bin/sleep 15",
    ] {
        let (pid, events) = fixture(script, 3);
        loop {
            if let StreamEvent::Done { error, report } =
                events.recv_timeout(Duration::from_secs(5)).unwrap()
            {
                assert_eq!(error, Some(LlmError::OutputLimit));
                assert_eq!(report.retries, 0);
                break;
            }
        }
        assert_eq!(pid.load(Ordering::SeqCst), 0);
    }
}

struct BrokenReader;

impl Read for BrokenReader {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(ErrorKind::BrokenPipe.into())
    }
}

#[test]
fn read_failures_preserve_kind_without_hiding_either_overrun() {
    let error = OutputPipe {
        reader: BrokenReader,
        remaining: 12,
    }
    .stream(|_, _| panic!("unexpected data"))
    .unwrap_err();
    assert_eq!(error, LlmError::OutputRead(ErrorKind::BrokenPipe));
    assert_eq!(
        combine_pipes(Ok(()), Err(error.clone())),
        Err(error.clone())
    );
    assert_eq!(
        combine_pipes(Err(error.clone()), Err(LlmError::OutputLimit)),
        Err(LlmError::OutputLimit)
    );
    assert_eq!(
        combine_pipes(Err(LlmError::OutputLimit), Err(error)),
        Err(LlmError::OutputLimit)
    );
}
