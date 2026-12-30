//! The registry owns each PTY task. Detaching a view never drops this handle.
use crate::{Change, Changes, queries::{Osc52Scanner, PtyQueryScanner}, screen};
use neuzot_terminal_protocol::{Frame, MAX_INPUT};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::{
    cell::RefCell,
    fs::File,
    io::{self, Read, Write},
    os::fd::{BorrowedFd, RawFd},
    path::PathBuf,
    rc::Rc,
};
use tokio::{
    io::{Interest, unix::AsyncFd},
    signal::unix::{SignalKind, signal},
    sync::mpsc,
    task::JoinHandle,
};

#[cfg(test)]
mod tests;

fn pty_sensitive(fd: Option<RawFd>) -> bool {
    let Some(fd) = fd else { return true };
    // SAFETY: termios has only numeric fields. tcgetattr writes to this
    // local buffer, and the running PTY owns its fd throughout the call.
    let mut settings: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(fd, &mut settings) } != 0 {
        return true;
    }
    // Raw-mode TUIs commonly disable both canonical input and echo.
    settings.c_lflag & libc::ICANON != 0 && settings.c_lflag & libc::ECHO == 0
}

struct Running {
    master: Box<dyn MasterPty + Send>,
    input: mpsc::Sender<Vec<u8>>,
    task: JoinHandle<()>,
}

pub(super) struct Session {
    pub id: u64,
    pub title: String,
    pub cwd: Option<PathBuf>,
    grid: Rc<RefCell<vt100::Parser>>,
    running: Rc<RefCell<Option<Running>>>,
}

impl Drop for Session {
    fn drop(&mut self) {
        // Cancels both a quiet read and a stalled write. The task owns the
        // last I/O descriptor and the child guard, including before first poll.
        if let Some(pty) = self.running.take() {
            pty.task.abort();
        }
    }
}

impl Session {
    pub fn open(id: u64, title: String, cwd: Option<PathBuf>, size: PtySize, changes: Changes)
        -> io::Result<Self>
    {
        let pair = native_pty_system().openpty(size).map_err(io::Error::other)?;

        let shell = std::env::var("SHELL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "/usr/bin/fish".to_string());
        let mut cmd = CommandBuilder::new(&shell);
        if shell.ends_with("/fish") || shell == "fish" {
            cmd.arg("--init-command");
            cmd.arg(
                "function fish_greeting; \
                 set_color brcyan; echo 'Neuzot PowerShell (Fish)'; \
                 set_color brblack; echo 'Drag/Right-Click copy·paste · Ctrl+C/V · Shift+PgUp/Dn scroll'; \
                 set_color normal; end",
            );
        }
        if let Some(dir) = &cwd {
            // CommandBuilder would silently substitute HOME for a missing directory.
            if !dir.is_dir() {
                return Err(io::ErrorKind::NotADirectory.into());
            }
            cmd.cwd(dir);
            cmd.env("PWD", dir);
        } else if let Ok(home) = std::env::var("HOME") {
            cmd.cwd(home);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("NEUZOT_DRAWER_TERM", "1");

        let reader = Reader::open(&*pair.master)?;
        // Subscribe before spawning, including for a shell that exits before
        // the first read while a grandchild still holds the slave open.
        let mut exits = signal(SignalKind::child())?;
        let mut shell = Shell(pair.slave.spawn_command(cmd).map_err(io::Error::other)?);
        drop(pair.slave);

        let grid = Rc::new(RefCell::new(vt100::Parser::new(size.rows, size.cols, 2000)));
        let running = Rc::new(RefCell::new(None));
        let (input, mut rx) = mpsc::channel::<Vec<u8>>(64);
        let parser = grid.clone();
        let state = running.clone();
        let responses = input.clone();
        let task = tokio::task::spawn_local(async move {
            let mut queries = PtyQueryScanner::default();
            let mut clipboard = Osc52Scanner::default();
            let mut buf = [0u8; 8192];
            tokio::select! {
                _ = async {
                    while let Some(bytes) = rx.recv().await {
                        if reader.write_all(&bytes).await.is_err() {
                            break;
                        }
                    }
                } => {}
                _ = async {
                    loop {
                        let count = tokio::select! {
                            _ = exits.recv() => {
                                if matches!(shell.0.try_wait(), Ok(None)) {
                                    continue;
                                }
                                // Drain any output queued before SIGCHLD, without
                                // waiting for descendants to close the slave.
                                for _ in 0..16 {
                                    match reader.0.get_ref().read(&mut buf) {
                                        Ok(0) | Err(_) => break,
                                        Ok(n) => parser.borrow_mut().process(&buf[..n]),
                                    }
                                }
                                break;
                            }
                            result = reader.read(&mut buf) => match result {
                                Ok(0) => break,
                                Ok(n) => n,
                                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                                Err(_) => break,
                            }
                        };
                        let bytes = &buf[..count];
                        let cursor = {
                            let mut parser = parser.borrow_mut();
                            parser.process(bytes);
                            parser.screen().cursor_position()
                        };
                        let reply = queries.scan(bytes, cursor);
                        if !reply.is_empty() {
                            let _ = responses.try_send(reply);
                        }
                        for text in clipboard.scan(bytes) {
                            let _ = changes.send(Change::Clipboard(id, text.into()));
                        }
                        let _ = changes.send(Change::Screen(id));
                        tokio::task::yield_now().await;
                    }
                } => {}
            }
            state.take();
            drop(reader);
            drop(shell);
            let _ = changes.send(Change::Tabs);
        });
        running.replace(Some(Running { master: pair.master, input, task }));
        Ok(Self { id, title, cwd, grid, running })
    }

    pub fn alive(&self) -> bool {
        self.running.borrow().is_some()
    }

    pub fn sensitive(&self) -> bool {
        self.running.borrow().as_ref().is_some_and(|pty| pty_sensitive(pty.master.as_raw_fd()))
    }

    pub fn frame(&self) -> Frame {
        let mut frame = screen::capture(self.grid.borrow().screen());
        frame.sensitive = self.sensitive();
        frame
    }

    pub fn resize(&self, size: PtySize) -> bool {
        let mut grid = self.grid.borrow_mut();
        if grid.screen().size() != (size.rows, size.cols)
            && let Some(pty) = self.running.borrow().as_ref()
            && pty.master.resize(size).is_ok()
        {
            grid.set_size(size.rows, size.cols);
            return true;
        }
        false
    }

    pub fn scroll(&self, delta: i32) -> bool {
        let mut grid = self.grid.borrow_mut();
        let previous = grid.screen().scrollback();
        let offset = (previous as i32).saturating_add(delta);
        grid.set_scrollback(offset.max(0) as usize);
        grid.screen().scrollback() != previous
    }

    pub fn write(&self, mut bytes: Vec<u8>, paste: bool) -> io::Result<bool> {
        if bytes.is_empty() || bytes.len() > MAX_INPUT {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let live = self.running.borrow();
        let Some(pty) = live.as_ref() else { return Ok(false) };
        if paste && self.grid.borrow().screen().bracketed_paste() {
            let mut wrapped = Vec::with_capacity(bytes.len() + 12);
            wrapped.extend_from_slice(b"\x1b[200~");
            wrapped.append(&mut bytes);
            wrapped.extend_from_slice(b"\x1b[201~");
            bytes = wrapped;
        }
        pty.input.try_send(bytes).map_err(|_| io::ErrorKind::WouldBlock)?;
        // Normal keystrokes do not change the grid until the PTY echoes.
        Ok(self.scroll(i32::MIN))
    }
}

struct Reader(AsyncFd<File>);

impl Reader {
    fn open(pty: &dyn MasterPty) -> io::Result<Self> {
        let fd = pty.as_raw_fd().ok_or(io::ErrorKind::Unsupported)?;
        // SAFETY: pty owns the descriptor throughout duplication and fcntl.
        let copy = unsafe { BorrowedFd::borrow_raw(fd) }.try_clone_to_owned()?;
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            return Err(io::Error::last_os_error());
        }
        let file = File::from(copy);
        // SAFETY: File owns the duplicated descriptor. Reader only borrows it for I/O
        // and never replaces or closes it before AsyncFd deregisters it on drop.
        Ok(Self(unsafe { AsyncFd::register(file) }?))
    }

    async fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.async_io(Interest::READABLE, |mut file| file.read(buf)).await
    }

    async fn write_all(&self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            match self.0.async_io(Interest::WRITABLE, |mut file| file.write(bytes)).await {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => bytes = &bytes[n..],
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

struct Shell(Box<dyn portable_pty::Child + Send + Sync>);

impl Drop for Shell {
    fn drop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            // A shell may ignore SIGHUP. Only signal the still-unreaped child.
            if let Some(pid) = self.0.process_id() {
                unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL); }
            } else {
                let _ = self.0.kill();
            }
        }
        let _ = self.0.wait();
    }
}
