use neuzot_terminal_protocol::{self as wire, Action, Event, Request};
use std::{
    env, fs,
    io::{Read, Write},
    os::unix::{fs::DirBuilderExt, net::UnixStream},
    path::Path,
    process::{self, Child, Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime},
};

const TIMEOUT: Duration = Duration::from_secs(5);

struct Terminal(Child);

impl Drop for Terminal {
    fn drop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            // SAFETY: this unreaped child is the isolated terminal server.
            unsafe { libc::kill(self.0.id() as libc::pid_t, libc::SIGTERM) };
        }
        let _ = self.0.wait();
    }
}

fn wait_for<T>(mut poll: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(value) = poll() {
            return value;
        }
        assert!(Instant::now() < deadline, "terminal fixture timed out");
        thread::sleep(Duration::from_millis(10));
    }
}

fn send(socket: &mut UnixStream, epoch: u64, id: u64, action: Action) {
    let request = Request {
        epoch,
        id,
        cols: 80,
        rows: 24,
        action,
    };
    socket.write_all(&wire::encode(&request).unwrap()).unwrap();
}

fn receive(socket: &mut UnixStream) -> Event {
    let mut header = [0; 4];
    socket.read_exact(&mut header).unwrap();
    let mut bytes = wire::payload(header).unwrap();
    socket.read_exact(&mut bytes).unwrap();
    wire::decode(&bytes).unwrap()
}

fn probe(socket: &mut UnixStream, epoch: u64, id: u64, nonce: u64, expected: bool) {
    send(socket, epoch, id, Action::Probe(nonce));
    let Event::Sensitive(reply_epoch, reply_nonce, sensitive) = receive(socket) else {
        panic!("expected an immediate probe reply without a screen update");
    };
    assert_eq!(
        (reply_epoch, reply_nonce, sensitive),
        (epoch, nonce, expected)
    );
}

#[test]
fn probe_tracks_silent_termios_changes() {
    // Both peers derive the abstract socket address from the environment.
    // Re-exec this test privately to leave the caller's environment untouched.
    if env::var_os("NEUZOT_TEST_PROBE").is_none() {
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap();
        let home =
            env::temp_dir().join(format!("neuzot-pty-{}-{}", process::id(), stamp.as_nanos()));
        fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
        let home = home.canonicalize().unwrap();
        let result = Command::new(env::current_exe().unwrap())
            .args(["--exact", "probe_tracks_silent_termios_changes"])
            .env_clear()
            .env("HOME", &home)
            .env("XDG_RUNTIME_DIR", &home)
            .env("NEUZOT_DRAWER_SOCK", home.join("drawer.sock"))
            .env("NEUZOT_TEST_PROBE", "1")
            .env("SHELL", "/bin/sh")
            .env("PATH", "/usr/bin:/bin")
            .env("PS1", "")
            .current_dir(&home)
            .status();
        let restored = home.join("visible").is_file();
        fs::remove_dir_all(home).unwrap();
        assert!(result.unwrap().success() && restored);
        return;
    }

    let home = env::current_dir().unwrap();
    assert_eq!(
        env::var_os("NEUZOT_DRAWER_SOCK").unwrap(),
        home.join("drawer.sock")
    );
    let _terminal = Terminal(
        Command::new(env!("CARGO_BIN_EXE_neuzot-terminal"))
            .stdin(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let address = wire::address().unwrap();
    let mut socket = wait_for(|| UnixStream::connect_addr(&address).ok());
    socket.set_read_timeout(Some(TIMEOUT)).unwrap();
    socket.set_write_timeout(Some(TIMEOUT)).unwrap();
    wire::check_peer(&socket).unwrap();

    probe(&mut socket, 0, 0, 1, true);
    send(&mut socket, 7, 0, Action::Attach);
    let Event::Reply(7, true, frame) = receive(&mut socket) else {
        panic!("attach failed")
    };
    let id = frame.selected;

    // Only the initial ready marker goes to the PTY. Drive the shell through
    // a FIFO and acknowledge each successful stty via a separate marker file.
    let script = b"mkfifo gate && exec 3<>gate && stty icanon echo && \
        printf '\\033[2J\\033[H%s%s' REA DY && \
        read -r step <&3 && stty -echo && : >hidden && \
        read -r step <&3 && stty echo && : >visible && \
        read -r step <&3; exit\n";
    send(&mut socket, 7, id, Action::Input(script.to_vec()));
    loop {
        let Event::Output(7, frame) = receive(&mut socket) else {
            panic!("expected output")
        };
        if frame.lines[0].runs.iter().any(|run| run.text == "READY") {
            assert!(!frame.sensitive);
            break;
        }
    }
    let mut gate = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("gate")
        .unwrap();
    probe(&mut socket, 7, id, 2, false);
    writeln!(gate, "hide").unwrap();
    wait_for(|| Path::new("hidden").exists().then_some(()));
    probe(&mut socket, 7, id, 3, true);
    send(&mut socket, 7, id, Action::Select);
    assert!(matches!(receive(&mut socket), Event::Reply(7, true, frame) if frame.sensitive));
    writeln!(gate, "restore").unwrap();
    wait_for(|| Path::new("visible").exists().then_some(()));
    probe(&mut socket, 7, id, 4, false);
    probe(&mut socket, 8, id, 5, true);
    probe(&mut socket, 7, id + 1, 6, true);
    probe(&mut socket, 7, id, 7, false);

    // Probes preserve the subscription and epoch. A retained, exited tab is
    // distinct from a nonexistent session.
    writeln!(gate, "exit").unwrap();
    loop {
        let Event::Output(7, frame) = receive(&mut socket) else {
            panic!("lost subscription")
        };
        if !frame.tabs[0].alive {
            assert!(!frame.sensitive);
            break;
        }
    }
    probe(&mut socket, 7, id, 8, false);
}
