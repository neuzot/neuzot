mod ipc;
mod settings_ui;

use std::io;
use std::os::fd::AsFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use neuzot_config::{BINDINGS_PATH, Resolved, Roots};
use neuzot_pingdial::{
    actions::dial_settings,
    overlay::{OverlayApp, OverlayCmd},
    settings::{RELATIVE_PATH, Settings},
};
use neuzot_proto::pingdial::{Link, Server, monotonic_ns};
use smithay_client_toolkit::reexports::{
    calloop::{EventLoop, Interest, Mode, PostAction, channel, generic::Generic},
    calloop_wayland_source::WaylandSource,
};
use wayland_client::{Connection, globals::registry_queue_init};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Default)]
struct Config {
    bindings: Resolved,
    dial: Resolved,
    issues: Vec<String>,
    layout: Settings,
}

impl Config {
    fn reload(&mut self, roots: &Roots) {
        self.bindings = roots.load(BINDINGS_PATH, Some(&self.bindings));
        self.reload_layout(roots);
    }

    fn reload_layout(&mut self, roots: &Roots) {
        self.dial = roots.load(RELATIVE_PATH, Some(&self.dial));
        let mut issues = self.bindings.issues.clone();
        issues.extend_from_slice(&self.dial.issues);
        self.layout = dial_settings(&self.dial, &mut issues);
        for issue in &issues {
            if !self.issues.contains(issue) {
                eprintln!("[neuzot-pingdial] {issue}");
            }
        }
        self.issues = issues;
    }

    fn enabled(&self) -> bool {
        self.bindings
            .get("dial_enabled")
            .and_then(|value| value.as_bool())
            == Some(true)
    }
}

struct Runtime {
    app: OverlayApp,
    incoming: Option<io::Result<Link>>,
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let Some((flag, rest)) = args.split_first()
        && flag == "--settings"
    {
        return settings_ui::run(rest);
    }
    let preview = args == ["--preview"];
    if !preview && !args.is_empty() {
        return Err("usage: neuzot-pingdial [--preview | --settings [--list | --get KEY | --set KEY JSON | --reset KEY]]".into());
    }
    let roots = Roots::installed()?;
    // A disabled login service must not require Wayland or trigger restarts.
    let mut config = Config {
        bindings: roots.load(BINDINGS_PATH, None),
        ..Config::default()
    };
    if !preview && !config.enabled() {
        for issue in &config.bindings.issues {
            eprintln!("[neuzot-pingdial] {issue}");
        }
        return Ok(());
    }
    let conn = Connection::connect_to_env()?;
    let _ = neuzot_pingdial::actions::identify_session(conn.as_fd());
    config.reload_layout(&roots);
    if preview && config.layout.dead_px == 0 {
        return Err("cannot preview without a valid PingDial layout".into());
    }

    let shutdown = Arc::new(AtomicBool::new(false));
    for signal in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
        signal_hook::flag::register(signal, shutdown.clone())?;
    }
    let (globals, mut queue) = registry_queue_init::<OverlayApp>(&conn)?;
    let mut app = OverlayApp::new(&globals, queue.handle(), config.layout);
    // Learn output names before the first placement on multi-monitor setups.
    queue.roundtrip(&mut app)?;
    let mut state = Runtime {
        app,
        incoming: None,
    };
    let mut events: EventLoop<Runtime> = EventLoop::try_new()?;
    let handle = events.handle();
    handle
        .insert_source(
            WaylandSource::new(conn.clone(), queue),
            |_, queue, state| queue.dispatch_pending(&mut state.app),
        )
        .map_err(|e| e.error)?;

    if preview {
        return run_preview(&mut events, &mut state, &conn, config.layout, &shutdown);
    }

    // One handshake or live Mouse connection at a time. A slow or invalid
    // handshake never blocks the UI thread or creates an unbounded work queue.
    let (tx, rx) = channel::sync_channel(1);
    let listener = Generic::new(Arc::new(Server::bind()?), Interest::READ, Mode::Level);
    let accept = handle
        .insert_source(listener, move |_, server, _| {
            let server = Arc::clone(server);
            let tx = tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(server.accept());
            });
            Ok(PostAction::Disable)
        })
        .map_err(|e| e.error)?;
    handle
        .insert_source(rx, |event, _, state| {
            if let channel::Event::Msg(result) = event {
                state.incoming = Some(result);
            }
        })
        .map_err(|e| e.error)?;

    let mut peer = None;
    let mut last_reload = Instant::now();
    while !shutdown.load(Ordering::Relaxed) {
        events.dispatch(Duration::from_millis(100), &mut state)?;
        if last_reload.elapsed() >= Duration::from_secs(1) {
            config.reload(&roots);
            last_reload = Instant::now();
        }
        if let Some(result) = state.incoming.take() {
            match result {
                Ok(link) => {
                    let client = ipc::Peer::new(link);
                    let source = Generic::new(client.watch_fd()?, Interest::READ, Mode::Level);
                    let token = handle
                        .insert_source(source, |_, _, _| Ok(PostAction::Continue))
                        .map_err(|e| e.error)?;
                    peer = Some((client, token));
                }
                Err(error) => {
                    eprintln!("[neuzot-pingdial] rejected connection: {error}");
                    handle.enable(&accept)?;
                }
            }
        }
        let layout = (config.enabled() && config.layout.dead_px > 0).then_some(config.layout);
        if let Some((client, token)) = &mut peer
            && let Err(error) = client.dispatch(&mut state.app, &conn, layout)
        {
            client.abort(&mut state.app, &conn);
            handle.remove(*token);
            peer = None;
            handle.enable(&accept)?;
            if error.kind() != io::ErrorKind::UnexpectedEof {
                eprintln!("[neuzot-pingdial] disconnected: {error}");
            }
        }
        if !config.enabled() && peer.as_ref().is_none_or(|(client, _)| client.idle()) {
            break;
        }
        state.app.refresh_language(&conn);
    }
    state.app.hide(&conn);
    Ok(())
}

fn run_preview(
    events: &mut EventLoop<Runtime>,
    state: &mut Runtime,
    conn: &Connection,
    dial: Settings,
    shutdown: &AtomicBool,
) -> Result<()> {
    state.app.handle_cmd(
        OverlayCmd::Prepare {
            id: 0,
            pressed_at: SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos(),
            dial,
        },
        conn,
    );
    state.app.handle_cmd(
        OverlayCmd::Show {
            id: 0,
            active_idx: 2,
            recognized_ns: monotonic_ns(),
        },
        conn,
    );
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5)
        && state.app.ready(0)
        && !shutdown.load(Ordering::Relaxed)
    {
        events.dispatch(Duration::from_millis(40), state)?;
        state.app.refresh_language(conn);
    }
    let shown = state.app.shown(0);
    state.app.hide(conn);
    if !shown {
        return Err("preview frame missing".into());
    }
    Ok(())
}
