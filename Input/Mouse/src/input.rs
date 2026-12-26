use std::os::unix::io::AsRawFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use evdev::uinput::VirtualDeviceBuilder;
use evdev::{AttributeSet, Device, EventType, InputEvent, InputEventKind, Key, RelativeAxisType};

use crate::chord::{ChordAction, SideChordMachine};
use crate::right_press::{NativeButton, RightPress};
use neuzot_bindings::gesture::Limits;
use neuzot_proto::pingdial::Link;

/// Emergency self-kill threshold: if more than this many events arrive in 1 second,
/// assume a virtual-device feedback loop and immediately ungrab + exit.
const WATCHDOG_MAX_EVENTS_PER_SEC: u32 = 25_000;

fn emit_native(vdev: &mut evdev::uinput::VirtualDevice, event: NativeButton) {
    let _ = match event {
        NativeButton::Down => emit_key_event(vdev, Key::BTN_RIGHT, 1),
        NativeButton::Up => emit_key_event(vdev, Key::BTN_RIGHT, 0),
        NativeButton::Tap => emit_tap_key(vdev, Key::BTN_RIGHT),
    };
}

pub struct GrabGuard {
    dev: Device,
    name: String,
}

impl GrabGuard {
    pub fn new(dev: Device, name: String) -> Self {
        Self { dev, name }
    }

    pub fn device_mut(&mut self) -> &mut Device {
        &mut self.dev
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

impl Drop for GrabGuard {
    fn drop(&mut self) {
        let _ = self.dev.ungrab();
        eprintln!("[neuzot-mouse] ungrabbed device: {}", self.name);
    }
}

fn is_blocked_device_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == "xremap"
        || lower.starts_with("xremap ")
        || lower == "neuzot-mouse-out"
        || lower == "neuzot-virtual-wheel"
        || lower.contains("virtual")
        || lower.contains("ydotool")
}

/// Strictly match pure pointer/mouse devices only.
/// Any keyboard or combo keyboard+mouse device (like `xremap`) is explicitly rejected
/// so `neuzot-mouse` can NEVER hijack keyboard input.
fn is_pure_mouse_device(dev: &Device) -> bool {
    let name = device_display_name(dev);
    if is_blocked_device_name(&name) {
        return false;
    }

    let keys = match dev.supported_keys() {
        Some(k) => k,
        None => return false,
    };
    let rel = match dev.supported_relative_axes() {
        Some(r) => r,
        None => return false,
    };

    // Reject anything that advertises standard keyboard keys.
    const FORBIDDEN_KEYBOARD_KEYS: &[Key] = &[
        Key::KEY_A,
        Key::KEY_Q,
        Key::KEY_ENTER,
        Key::KEY_ESC,
        Key::KEY_SPACE,
        Key::KEY_LEFTCTRL,
        Key::KEY_LEFTMETA,
    ];
    if FORBIDDEN_KEYBOARD_KEYS.iter().any(|k| keys.contains(*k)) {
        return false;
    }

    keys.contains(Key::BTN_LEFT)
        && keys.contains(Key::BTN_RIGHT)
        && rel.contains(RelativeAxisType::REL_X)
        && rel.contains(RelativeAxisType::REL_Y)
}

fn device_display_name(dev: &Device) -> String {
    dev.name().unwrap_or("").to_string()
}

pub fn find_source_devices() -> Vec<Device> {
    let mut devices: Vec<Device> = evdev::enumerate()
        .map(|(_, d)| d)
        .filter(is_pure_mouse_device)
        .collect();

    // Sort so dedicated mice with side buttons appear first (for clear logging/capability union).
    devices.sort_by_key(|d| {
        let has_side = d
            .supported_keys()
            .map(|k| k.contains(Key::BTN_SIDE))
            .unwrap_or(false);
        !has_side
    });
    devices
}

fn build_virtual_device(
    sources: &[Device],
) -> std::io::Result<(evdev::uinput::VirtualDevice, AttributeSet<Key>)> {
    let mut keys = AttributeSet::<Key>::new();
    for source in sources {
        if let Some(src_keys) = source.supported_keys() {
            for k in src_keys.iter() {
                keys.insert(k);
            }
        }
    }
    // Native buttons must work even if no binding definitions could be loaded.
    for k in [
        Key::BTN_LEFT,
        Key::BTN_RIGHT,
        Key::BTN_MIDDLE,
        Key::BTN_SIDE,
        Key::BTN_EXTRA,
    ] {
        keys.insert(k);
    }
    for key in crate::settings::current().bindings.mapping.output_keys() {
        keys.insert(key);
    }

    let mut rel_axes = AttributeSet::<RelativeAxisType>::new();
    for source in sources {
        if let Some(src_rel) = source.supported_relative_axes() {
            for r in src_rel.iter() {
                rel_axes.insert(r);
            }
        }
    }
    for r in [
        RelativeAxisType::REL_X,
        RelativeAxisType::REL_Y,
        RelativeAxisType::REL_WHEEL,
        RelativeAxisType::REL_HWHEEL,
        RelativeAxisType::REL_WHEEL_HI_RES,
        RelativeAxisType::REL_HWHEEL_HI_RES,
    ] {
        rel_axes.insert(r);
    }

    let device = VirtualDeviceBuilder::new()?
        .name("neuzot-mouse-out")
        .with_keys(&keys)?
        .with_relative_axes(&rel_axes)?
        .build()?;
    Ok((device, keys))
}

fn flush_batch(vdev: &mut evdev::uinput::VirtualDevice, batch: &mut Vec<InputEvent>) {
    if !batch.is_empty() {
        let _ = vdev.emit(batch);
        batch.clear();
    }
}

fn emit_key_event(
    vdev: &mut evdev::uinput::VirtualDevice,
    key: Key,
    value: i32,
) -> std::io::Result<()> {
    vdev.emit(&[InputEvent::new(EventType::KEY, key.code(), value)])
}

fn emit_tap_key(vdev: &mut evdev::uinput::VirtualDevice, key: Key) -> std::io::Result<()> {
    vdev.emit(&[InputEvent::new(EventType::KEY, key.code(), 1)])?;
    vdev.emit(&[InputEvent::new(EventType::KEY, key.code(), 0)])
}

fn emit_key_combo(vdev: &mut evdev::uinput::VirtualDevice, keys: &[Key]) -> std::io::Result<()> {
    for &k in keys {
        vdev.emit(&[InputEvent::new(EventType::KEY, k.code(), 1)])?;
    }
    for &k in keys.iter().rev() {
        vdev.emit(&[InputEvent::new(EventType::KEY, k.code(), 0)])?;
    }
    Ok(())
}

fn emit_chord_actions(vdev: &mut evdev::uinput::VirtualDevice, actions: &[ChordAction]) {
    for act in actions {
        match act {
            ChordAction::KeyEvent(k, v) => {
                let _ = emit_key_event(vdev, *k, *v);
            }
            ChordAction::TapKey(k) => {
                let _ = emit_tap_key(vdev, *k);
            }
            ChordAction::KeyCombo(keys) => {
                let _ = emit_key_combo(vdev, keys);
            }
        }
    }
}

fn forward_axis(
    batch: &mut Vec<InputEvent>,
    right: &mut RightPress,
    axis: RelativeAxisType,
    value: i32,
    now: Instant,
) -> Option<NativeButton> {
    // Gesture recognition observes motion without consuming pointer events.
    batch.push(InputEvent::new(EventType::RELATIVE, axis.0, value));
    match axis {
        RelativeAxisType::REL_X if value != 0 => right.motion(now, value as f32, 0.0),
        RelativeAxisType::REL_Y if value != 0 => right.motion(now, 0.0, value as f32),
        _ => None,
    }
}

struct FloodWatchdog {
    window_start: Instant,
    count: u32,
}

impl FloodWatchdog {
    fn new() -> Self {
        Self {
            window_start: Instant::now(),
            count: 0,
        }
    }

    /// Returns `true` if event rate exceeded safety threshold (feedback loop detected).
    fn record(&mut self, now: Instant) -> bool {
        if now.duration_since(self.window_start) >= Duration::from_secs(1) {
            self.window_start = now;
            self.count = 1;
            return false;
        }
        self.count = self.count.saturating_add(1);
        self.count > WATCHDOG_MAX_EVENTS_PER_SEC
    }
}

// uinput creation returns before libinput opens the event node. Only the
// Wayland peer counts: the drawer may also have this device open.
fn compositor_has_node(pid: i32, node: &std::path::Path) -> std::io::Result<bool> {
    Ok(std::fs::read_dir(format!("/proc/{pid}/fd"))?
        .flatten()
        .filter_map(|entry| std::fs::read_link(entry.path()).ok())
        .any(|target| target == node))
}

fn wait_for_output(
    socket: std::os::fd::BorrowedFd<'_>,
    vdev: &mut evdev::uinput::VirtualDevice,
) -> std::io::Result<()> {
    let mut peer = std::mem::MaybeUninit::<libc::ucred>::uninit();
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: the live connection owns the socket; SO_PEERCRED writes one ucred.
    let rc = unsafe {
        libc::getsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            peer.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    if len as usize != std::mem::size_of::<libc::ucred>() {
        return Err(std::io::Error::other("invalid Wayland peer information"));
    }
    // SAFETY: successful getsockopt returned a complete ucred above.
    let pid = unsafe { peer.assume_init() }.pid;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        if let Some(node) = vdev.enumerate_dev_nodes_blocking()?.next() {
            let node = node?;
            if compositor_has_node(pid, &node)? {
                eprintln!(
                    "[neuzot-mouse] compositor opened {} after {:?}",
                    node.display(),
                    start.elapsed()
                );
                return Ok(());
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::TimedOut,
        "virtual mouse not opened by compositor; leaving physical devices free",
    ))
}

#[test]
fn readiness_requires_matching_open_node() {
    let pid = std::process::id() as i32;
    let file = std::fs::File::open("/proc/self/status").unwrap();
    let node = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).unwrap();
    assert!(compositor_has_node(pid, &node).unwrap());
    assert!(!compositor_has_node(pid, std::path::Path::new("/dev/input/event-missing")).unwrap());
}

// Socket discovery and handshake may block. The worker sleeps while its
// authenticated link belongs to the input thread, even between presses.
fn connect_dial(shutdown: Arc<AtomicBool>) -> impl FnMut(&mut RightPress) {
    let (ready, links) = mpsc::sync_channel(1);
    let (retry, disconnected) = mpsc::sync_channel::<()>(1);
    let worker = thread::Builder::new()
        .name("mouse-dial-link".into())
        .spawn(move || {
            while !shutdown.load(Ordering::Relaxed) {
                if crate::settings::current().bindings.dial_enabled
                    && let Ok(link) = Link::connect()
                {
                    if ready.send(link).is_err() || disconnected.recv().is_err() {
                        break;
                    }
                } else {
                    thread::sleep(Duration::from_millis(500));
                }
            }
        });
    if let Err(error) = worker {
        eprintln!("[neuzot-mouse] dial unavailable, using native right clicks: {error}");
    }

    let mut connected = false;
    move |right: &mut RightPress| {
        if right.socket().is_some() {
            return;
        }
        if connected {
            let _ = retry.try_send(());
            connected = false;
        }
        if let Ok(link) = links.try_recv() {
            right.attach(link);
            connected = true;
        }
    }
}

pub fn spawn_input_thread(
    socket: std::os::fd::BorrowedFd<'_>,
    shutdown: Arc<AtomicBool>,
) -> std::io::Result<(thread::JoinHandle<()>, AttributeSet<Key>)> {
    let sources = find_source_devices();
    if sources.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no suitable pure mouse device found",
        ));
    }

    let (mut vdev, registered) = build_virtual_device(&sources)?;
    wait_for_output(socket, &mut vdev)?;
    // Reopen after the wait so motion already delivered natively isn't replayed.
    let mut guards = Vec::with_capacity(sources.len());

    for original in sources {
        let name = device_display_name(&original);
        let mut source = Device::open(format!("/proc/self/fd/{}", original.as_raw_fd()))?;
        let fd = source.as_raw_fd();
        // Never allow an idle device to block the entire forwarding thread.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        match source.grab() {
            Ok(()) => {
                eprintln!("[neuzot-mouse] grabbed pure mouse device: {name}");
                guards.push(GrabGuard::new(source, name));
            }
            Err(e) => {
                eprintln!("[neuzot-mouse] skipping busy mouse device '{name}': {e}");
            }
        }
    }

    if guards.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::ResourceBusy,
            "all pure mouse devices are busy",
        ));
    }

    let handle = thread::Builder::new()
        .name("neuzot-mouse-input".to_string())
        .spawn(move || {
            let mut right = RightPress::default();
            let mut connect = connect_dial(shutdown.clone());
            let mut right_source = None;
            let mut chord = SideChordMachine::new();
            let mut watchdog = FloodWatchdog::new();
            let mut forward_batch: Vec<InputEvent> = Vec::with_capacity(16);

            'main_loop: loop {
                if shutdown.load(Ordering::Relaxed) {
                    break;
                }

                connect(&mut right);
                if let Some(event) = right.poll(Instant::now()) {
                    emit_native(&mut vdev, event);
                }

                // Read available events from all grabbed pure mouse devices.
                let mut dead_indices = Vec::new();
                for (idx, guard) in guards.iter_mut().enumerate() {
                    let source_fd = guard.dev.as_raw_fd();
                    match guard.dev.fetch_events() {
                        Ok(events) => {
                            for ev in events {
                                let now = Instant::now();
                                if watchdog.record(now) {
                                    eprintln!(
                                        "[neuzot-mouse] WATCHDOG TRIGGERED: >{WATCHDOG_MAX_EVENTS_PER_SEC} events/sec — ungrabbing and exiting safely!"
                                    );
                                    shutdown.store(true, Ordering::Relaxed);
                                    break 'main_loop;
                                }

                                if ev.event_type() == EventType::SYNCHRONIZATION {
                                    flush_batch(&mut vdev, &mut forward_batch);
                                    continue;
                                }

                                match ev.kind() {
                                    InputEventKind::Key(Key::BTN_SIDE) => {
                                        flush_batch(&mut vdev, &mut forward_batch);
                                        let actions = match ev.value() {
                                            1 => {
                                                let settings = crate::settings::current();
                                                let bindings = &settings.bindings;
                                                chord.on_side_down(now, bindings.side_ms, &bindings.mapping)
                                            }
                                            0 => chord.on_side_up(now),
                                            _ => continue,
                                        };
                                        emit_chord_actions(&mut vdev, &actions);
                                    }
                                    InputEventKind::Key(Key::BTN_EXTRA) => {
                                        flush_batch(&mut vdev, &mut forward_batch);
                                        let settings = crate::settings::current();
                                        let actions = chord.on_extra_button(ev.value(), &settings.bindings.mapping);
                                        emit_chord_actions(&mut vdev, &actions);
                                    }
                                    InputEventKind::Key(Key::BTN_LEFT) => {
                                        if let Some(actions) = chord.on_left_button(ev.value()) {
                                            flush_batch(&mut vdev, &mut forward_batch);
                                            emit_chord_actions(&mut vdev, &actions);
                                        } else {
                                            forward_batch.push(InputEvent::new(
                                                ev.event_type(),
                                                ev.code(),
                                                ev.value(),
                                            ));
                                        }
                                    }
                                    InputEventKind::Key(Key::BTN_RIGHT) => {
                                        if let Some(actions) = chord.on_right_button(ev.value()) {
                                            flush_batch(&mut vdev, &mut forward_batch);
                                            emit_chord_actions(&mut vdev, &actions);
                                            continue;
                                        }

                                        flush_batch(&mut vdev, &mut forward_batch);
                                        match ev.value() {
                                            1 => {
                                                let settings = crate::settings::current();
                                                let bindings = &settings.bindings;
                                                let limits = bindings.dial_enabled.then_some(Limits {
                                                    open_px: bindings.open_px,
                                                    hold_ms: bindings.hold_ms,
                                                });
                                                right_source = Some(source_fd);
                                                right.begin(now, limits, |event| emit_native(&mut vdev, event));
                                            }
                                            0 if right_source == Some(source_fd) => {
                                                right_source = None;
                                                if let Some(event) = right.release(now) {
                                                    emit_native(&mut vdev, event);
                                                }
                                            }
                                            _ => {}
                                        }
                                    }
                                    InputEventKind::RelAxis(axis) => {
                                        if matches!(
                                            axis,
                                            RelativeAxisType::REL_WHEEL
                                                | RelativeAxisType::REL_WHEEL_HI_RES
                                        ) {
                                            let actions = chord.on_wheel();
                                            if !actions.is_empty() {
                                                flush_batch(&mut vdev, &mut forward_batch);
                                                emit_chord_actions(&mut vdev, &actions);
                                            }
                                        }

                                        if let Some(event) = forward_axis(&mut forward_batch, &mut right, axis, ev.value(), now) {
                                            emit_native(&mut vdev, event);
                                        }
                                    }
                                    _ => {
                                        forward_batch.push(InputEvent::new(
                                            ev.event_type(),
                                            ev.code(),
                                            ev.value(),
                                        ));
                                    }
                                }
                            }
                            flush_batch(&mut vdev, &mut forward_batch);
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                        Err(e) => {
                            eprintln!(
                                "[neuzot-mouse] read error on '{}': {e} (detaching device)",
                                guard.name
                            );
                            if right_source == Some(source_fd) {
                                right_source = None;
                                if let Some(event) = right.interrupt() {
                                    emit_native(&mut vdev, event);
                                }
                            }
                            dead_indices.push(idx);
                        }
                    }
                }

                for idx in dead_indices.into_iter().rev() {
                    guards.remove(idx);
                }
                if guards.is_empty() {
                    eprintln!("[neuzot-mouse] all mouse devices detached; exiting");
                    shutdown.store(true, Ordering::Relaxed);
                    break;
                }

                let now = Instant::now();
                let chord_ticks = chord.on_tick(now);
                if !chord_ticks.is_empty() {
                    emit_chord_actions(&mut vdev, &chord_ticks);
                }

                if let Some(event) = right.motion(now, 0., 0.) {
                    emit_native(&mut vdev, event);
                }

                // Wake on either physical events or a reply. The 8ms bound
                // still drives hold thresholds and completion deadlines.
                let mut pfds: Vec<libc::pollfd> = guards
                    .iter()
                    .map(|g| libc::pollfd {
                        fd: g.dev.as_raw_fd(),
                        events: libc::POLLIN,
                        revents: 0,
                    })
                    .collect();
                if let Some(socket) = right.socket() {
                    pfds.push(libc::pollfd {
                        fd: socket.as_raw_fd(),
                        events: libc::POLLIN,
                        revents: 0,
                    });
                }
                unsafe {
                    libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, 8);
                }
            }

            if let Some(event) = right.interrupt() {
                emit_native(&mut vdev, event);
            }
            let cleanup = chord.release_all();
            emit_chord_actions(&mut vdev, &cleanup);
            drop(guards);
        })?;

    Ok((handle, registered))
}

pub fn setup_signal_handlers(shutdown: Arc<AtomicBool>) -> std::io::Result<()> {
    signal_hook::flag::register(signal_hook::consts::SIGINT, shutdown.clone())?;
    signal_hook::flag::register(signal_hook::consts::SIGTERM, shutdown)?;
    Ok(())
}

#[test]
fn right_hold_preserves_motion_before_and_after_dial_opens() {
    use RelativeAxisType as Axis;
    use neuzot_proto::pingdial::Message;
    let (client, mut peer) = Link::pair().unwrap();
    let mut right = RightPress::default();
    right.attach(client);
    let mut batch = Vec::new();
    let now = Instant::now();
    right.begin(
        now,
        Some(Limits {
            open_px: 47,
            hold_ms: 150,
        }),
        |_| panic!("unexpected native event"),
    );
    assert!(matches!(
        peer.recv().unwrap(),
        Some(Message::Prepare { id: 1, .. })
    ));
    let moves = [
        (Axis::REL_X, 1),
        (Axis::REL_Y, -200),
        (Axis::REL_X, 35),
        (Axis::REL_Y, 7),
    ];
    for (axis, value) in moves {
        assert_eq!(forward_axis(&mut batch, &mut right, axis, value, now), None);
    }
    assert!(matches!(
        peer.recv().unwrap(),
        Some(Message::Open {
            id: 1,
            dx: 1.,
            dy: -200.,
            ..
        })
    ));
    assert_eq!(
        peer.recv().unwrap(),
        Some(Message::Move {
            id: 1,
            dx: 36.,
            dy: -200.
        })
    );
    assert_eq!(
        peer.recv().unwrap(),
        Some(Message::Move {
            id: 1,
            dx: 36.,
            dy: -193.
        })
    );
    assert_eq!(
        batch
            .iter()
            .map(|ev| (ev.code(), ev.value()))
            .collect::<Vec<_>>(),
        moves.map(|(axis, value)| (axis.0, value))
    );
}
