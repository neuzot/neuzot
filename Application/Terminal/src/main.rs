//! One local event loop owns the session registry. Each socket has its own
//! selection and frame clock. A disconnected host leaves no subscriber behind.
mod queries;
mod registry;
mod screen;
mod session;

use neuzot_terminal_protocol::{self as wire, Action, Event, Request};
use registry::{Registry, View};
use std::{cell::RefCell, io, os::unix::net::UnixListener, rc::Rc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixStream, unix::{ReadHalf, WriteHalf}},
    signal::unix::{SignalKind, signal},
    sync::broadcast::{self, error::RecvError},
    task::{JoinSet, LocalSet},
    time::{Instant, sleep_until, timeout},
};

#[derive(Clone)]
enum Change {
    Screen(u64),
    Clipboard(u64, Rc<str>),
    Tabs,
}

type Changes = broadcast::Sender<Change>;
type Sessions = Rc<RefCell<Registry>>;

async fn request(reader: &mut ReadHalf<'_>) -> io::Result<Request> {
    let mut header = [0; 4];
    reader.read_exact(&mut header).await?;
    let mut bytes = wire::payload(header)?;
    reader.read_exact(&mut bytes).await?;
    wire::decode(&bytes)
}

async fn send(writer: &mut WriteHalf<'_>, event: Event) -> io::Result<()> {
    let packet = wire::encode(&event)?;
    timeout(Duration::from_secs(2), writer.write_all(&packet)).await?
}

async fn serve(mut socket: UnixStream, sessions: Sessions, mut changes: broadcast::Receiver<Change>)
    -> io::Result<()>
{
    let mut view = View::default();
    let (mut reader, mut writer) = socket.split();
    let mut dirty = false;
    let mut next = Instant::now();
    loop {
        // Preserve a partial request when a PTY wakes this view mid-packet.
        let incoming = request(&mut reader);
        tokio::pin!(incoming);
        let command = loop {
            tokio::select! {
                result = &mut incoming => break result?,
                _ = sleep_until(next), if dirty => {
                    let frame = sessions.borrow().frame(&view);
                    send(&mut writer, Event::Output(view.epoch, frame)).await?;
                    dirty = false;
                    next = Instant::now() + Duration::from_millis(16);
                }
                event = changes.recv(), if view.epoch != 0 => match event {
                    Ok(Change::Screen(id)) => dirty |= id == view.selected,
                    Ok(Change::Tabs) | Err(RecvError::Lagged(_)) => dirty = true,
                    Ok(Change::Clipboard(id, text)) if id == view.selected => {
                        send(&mut writer, Event::Clipboard(view.epoch, id, text.to_string())).await?;
                    }
                    Ok(Change::Clipboard(..)) => {}
                    Err(RecvError::Closed) => return Ok(()),
                }
            }
        };
        if matches!(command.action, Action::Detach) {
            return Ok(());
        }
        // A termios change may have no corresponding output. Probe the
        // live PTY without consuming queued changes or resetting the view.
        if let Action::Probe(nonce) = command.action {
            let sensitive = sessions.borrow().probe(&view, command.epoch, command.id);
            send(&mut writer, Event::Sensitive(command.epoch, nonce, sensitive)).await?;
            continue;
        }
        if view.epoch == 0 && !matches!(command.action, Action::Attach | Action::New(_)) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let reply = sessions.borrow_mut().dispatch(&mut view, command)?;
        if let Some(reply) = reply {
            // The reply already captures the new view. Do not re-label queued
            // OSC 52 writes from before this selection with the new epoch.
            changes = changes.resubscribe();
            send(&mut writer, reply).await?;
            dirty = false;
            next = Instant::now() + Duration::from_millis(16);
        }
    }
}

async fn run() -> io::Result<()> {
    let listener = match UnixListener::bind_addr(&wire::address()?) {
        Ok(listener) => listener,
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => return Ok(()),
        Err(e) => return Err(e),
    };
    listener.set_nonblocking(true)?;
    let listener = tokio::net::UnixListener::from_std(listener)?;
    let mut shutdown = signal(SignalKind::terminate())?;
    let (changes, _) = broadcast::channel(32);
    let sessions = Rc::new(RefCell::new(Registry::new(changes.clone())));
    let mut views = JoinSet::new();
    loop {
        tokio::select! {
            _ = shutdown.recv() => break,
            result = listener.accept() => {
                let (socket, _) = result?;
                if wire::check_peer(&socket).is_ok() {
                    views.spawn_local(serve(socket, sessions.clone(), changes.subscribe()));
                }
            }
            _ = views.join_next(), if !views.is_empty() => {}
            _ = tokio::time::sleep(Duration::from_secs(10)),
                if views.is_empty() && sessions.borrow().empty() => break,
        }
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> io::Result<()> {
    LocalSet::new().run_until(run()).await
}
