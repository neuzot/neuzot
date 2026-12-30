use neuzot_ai_chat::{
    Change,
    ipc::{self, Launch},
    policy::{Selection, Task},
};
use serde_json::json;
use std::{
    env, fs,
    io::Seek,
    os::unix::fs::MetadataExt,
    path::Path,
    process::Command,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const WORKER: &str = env!("CARGO_BIN_EXE_neuzot-ai-worker");
const TIMEOUT: Duration = Duration::from_secs(5);

fn isolated(exe: &Path, root: &Path) -> Command {
    let mut command = Command::new(exe);
    command
        .current_dir(root)
        .env_clear()
        .env("HOME", root)
        .env("XDG_RUNTIME_DIR", root)
        .env("PATH", root.join("bin"));
    command
}

#[test]
fn rejects_arguments_before_reading_stdin() {
    let home = tempfile::tempdir().unwrap();
    let mut stdin = tempfile::tempfile_in(home.path()).unwrap();
    serde_json::to_writer(&mut stdin, &launch()).unwrap();
    stdin.rewind().unwrap();
    let output = isolated(Path::new(WORKER), home.path())
        .arg("unexpected-value")
        .stdin(stdin)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("argument") && !error.contains("unexpected-value"));
    assert!(home.path().read_dir().unwrap().next().is_none());
}

fn launch() -> Launch {
    serde_json::from_value(json!({
        "id": 42,
        "route": Selection::default_for("gemini", Task::Chat),
        "writable": false,
        "prompt": "offline fixture",
    }))
    .unwrap()
}

fn send(sockets: &Path) -> Vec<Change> {
    let request = launch();
    let id = request.failed().id;
    let (tx, rx) = mpsc::channel();
    request.send(move |update| tx.send(update).is_ok());
    let mut updates = vec![];
    let result = loop {
        match rx.recv_timeout(TIMEOUT) {
            Ok(event) => updates.push(event),
            Err(reason) => break reason,
        }
    };
    // Even an unexpected launch in the PATH-only case must be cancelled.
    if sockets.exists() {
        ipc::cancel(id);
        let deadline = Instant::now() + TIMEOUT;
        while sockets.read_dir().unwrap().next().is_some() {
            assert!(
                Instant::now() < deadline,
                "worker did not remove its socket"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
    assert_eq!(result, mpsc::RecvTimeoutError::Disconnected);
    assert!(updates.iter().all(|event| event.id.as_u64() == 42));
    updates.into_iter().map(|event| event.change).collect()
}

#[test]
fn launches_only_a_sibling_and_watches_the_request_without_drawer() {
    // Launch resolves its sibling relative to the running test executable.
    // Re-exec a copy so neither the Cargo output directory nor the parent
    // process environment needs to be changed.
    if env::var_os("NEUZOT_WORKER_TEST_HOME").is_none() {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let root = home.path();
        let client = root.join("client");
        fs::copy(env::current_exe().unwrap(), &client).unwrap();
        fs::create_dir(root.join("bin")).unwrap();
        fs::copy(WORKER, root.join("bin/neuzot-ai-worker")).unwrap();
        // Force a terminal error before any provider can run.
        fs::write(root.join("neuzot-keyhub-switching"), b"").unwrap();
        let result = isolated(&client, root)
            .env("NEUZOT_WORKER_TEST_HOME", root)
            .args([
                "--exact",
                "launches_only_a_sibling_and_watches_the_request_without_drawer",
            ])
            .output()
            .unwrap();
        assert!(
            result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "{result:?}"
        );
        return;
    }

    let root = env::current_dir().unwrap();
    assert_eq!(env::current_exe().unwrap(), root.join("client"));
    for name in ["NEUZOT_WORKER_TEST_HOME", "HOME", "XDG_RUNTIME_DIR"] {
        assert_eq!(env::var_os(name).as_deref(), Some(root.as_os_str()));
    }
    let uid = root.metadata().unwrap().uid();
    let sockets = root.join(format!("neuzot-chat-{uid}"));

    // A worker available only through PATH must not receive the prompt.
    assert!(matches!(
        send(&sockets).as_slice(),
        [Change::Finished { ok: false, .. }]
    ));
    assert!(!sockets.exists());

    fs::rename("bin/neuzot-ai-worker", "neuzot-ai-worker").unwrap();
    assert!(matches!(
        send(&sockets).as_slice(),
        [Change::Snapshot { text, auth: None }, Change::Finished { ok: false, .. }] if text.is_empty()
    ));
}
