use std::os::unix::io::AsRawFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use evdev::uinput::VirtualDeviceBuilder;
use evdev::{AttributeSet, Device, EventType, InputEvent, InputEventKind, Key, RelativeAxisType};

use crate::chord::{ChordAction, SideChordMachine};
use crate::context::{WindowContext, classify_app};
use crate::gesture::{GestureEvent, GestureMachine};
use crate::mango_ipc;

/// Emergency self-kill threshold: if more than this many events arrive in 1 second,
/// assume a virtual-device feedback loop and immediately ungrab + exit.
const WATCHDOG_MAX_EVENTS_PER_SEC: u32 = 25_000;

#[derive(Debug, Clone, Copy)]
pub enum OverlayCmd {
    Prepare {
        pressed_at: u128,
    },
    Show {
        active_idx: i32,
        recognized: Instant,
    },
    Update {
        active_idx: i32,
    },
    ExecuteAndHide {
        active_idx: i32,
    },
    Hide,
}

// Compositor hit testing is asynchronous. A delayed reply must never press
// the right button for the next gesture, or replay an already emitted tap.
#[derive(Default)]
struct RightPress {
    stamp: Option<u128>,
    forwarded: bool,
    released: bool,
}

#[derive(Debug, PartialEq)]
enum NativeButton {
    Down,
    Up,
    Tap,
}

impl RightPress {
    fn begin(&mut self, at: u128) {
        *self = Self {
            stamp: Some(at),
            ..Self::default()
        };
    }

    fn native_target(&mut self, at: u128) -> Option<NativeButton> {
        if self.stamp != Some(at) || self.forwarded {
            return None;
        }
        if self.released {
            self.stamp = None;
            return Some(NativeButton::Tap);
        }
        self.forwarded = true;
        Some(NativeButton::Down)
    }

    fn release(&mut self, tap: bool) -> Option<NativeButton> {
        self.stamp?;
        if self.forwarded {
            *self = Self::default();
            Some(NativeButton::Up)
        } else if tap {
            *self = Self::default();
            Some(NativeButton::Tap)
        } else {
            self.released = true;
            None
        }
    }
}

fn emit_native(vdev: &mut evdev::uinput::VirtualDevice, event: NativeButton) {
    let _ = match event {
        NativeButton::Down => emit_key_event(vdev, Key::BTN_RIGHT, 1),
        NativeButton::Up => emit_key_event(vdev, Key::BTN_RIGHT, 0),
        NativeButton::Tap => emit_tap_key(vdev, Key::BTN_RIGHT),
    };
}

#[test]
fn native_click_and_late_hit_test_are_delivered_once() {
    use NativeButton::*;
    let mut press = RightPress::default();
    press.begin(1);
    assert_eq!(press.release(true), Some(Tap));
    assert_eq!(press.native_target(1), None);
    press.begin(2);
    assert_eq!(press.native_target(1), None);
    assert_eq!(press.native_target(2), Some(Down));
    assert_eq!(press.release(false), Some(Up));
    press.begin(3);
    assert_eq!(press.release(false), None);
    assert_eq!(press.native_target(3), Some(Tap));
    assert_eq!(press.native_target(3), None);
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

fn build_virtual_device(sources: &[Device]) -> std::io::Result<evdev::uinput::VirtualDevice> {
    let mut keys = AttributeSet::<Key>::new();
    for source in sources {
        if let Some(src_keys) = source.supported_keys() {
            for k in src_keys.iter() {
                keys.insert(k);
            }
        }
    }
    // Only register mouse buttons + minimal action/chord keys needed by neuzot-mouse.
    for k in [
        Key::KEY_LEFTMETA,
        Key::KEY_LEFTCTRL,
        Key::KEY_ESC,
        Key::KEY_ENTER,
        Key::KEY_C,
        Key::KEY_V,
        Key::KEY_L,
        Key::KEY_T,
        Key::KEY_N,
        Key::KEY_W,
        Key::KEY_PAGEUP,
        Key::KEY_PAGEDOWN,
        Key::BTN_LEFT,
        Key::BTN_RIGHT,
        Key::BTN_MIDDLE,
        Key::BTN_SIDE,
        Key::BTN_EXTRA,
    ] {
        keys.insert(k);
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

    VirtualDeviceBuilder::new()?
        .name("neuzot-mouse-out")
        .with_keys(&keys)?
        .with_relative_axes(&rel_axes)?
        .build()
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
    machine: &mut GestureMachine,
    axis: RelativeAxisType,
    value: i32,
    now: Instant,
) -> GestureEvent {
    // Gesture recognition observes motion without consuming pointer events.
    batch.push(InputEvent::new(EventType::RELATIVE, axis.0, value));
    match axis {
        RelativeAxisType::REL_X if value != 0 => machine.on_rel_move(value as f32, 0.0, now),
        RelativeAxisType::REL_Y if value != 0 => machine.on_rel_move(0.0, value as f32, now),
        _ => GestureEvent::None,
    }
}

fn client_context(window_id: Option<u64>, app_id: String) -> WindowContext {
    let category = classify_app(&app_id);
    WindowContext {
        window_id,
        app_id,
        category,
    }
}

fn drawer_context() -> WindowContext {
    WindowContext {
        window_id: None,
        app_id: String::new(),
        category: crate::context::AppCategory::Drawer,
    }
}

fn parse_dial_target(value: &serde_json::Value) -> Option<WindowContext> {
    match value {
        serde_json::Value::Null => Some(client_context(None, String::new())),
        serde_json::Value::String(kind) if kind == "drawer" => Some(drawer_context()),
        _ => Some(client_context(
            Some(value.get("id")?.as_u64()?),
            value.get("app_id")?.as_str()?.to_owned(),
        )),
    }
}

pub(crate) fn press_context(at: u128) -> Option<WindowContext> {
    if mango_ipc::is_neuzot_comp_available() {
        let raw = mango_ipc::send_comp_ipc(&format!("dial-target {at}"))?;
        let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
        if !value
            .get("error")
            .and_then(|e| e.as_str())
            .is_some_and(|e| e.starts_with("unknown ipc command:"))
        {
            return parse_dial_target(&value);
        }
    }
    // Legacy compositor without pointer hit testing.
    match crate::drawer::target(at) {
        crate::drawer::Target::Drawer => Some(drawer_context()),
        crate::drawer::Target::Blocked => None,
        crate::drawer::Target::Client => Some(client_context(
            None,
            mango_ipc::query_focused_client()
                .map(|c| c.app_id)
                .unwrap_or_default(),
        )),
    }
}

#[test]
fn dial_target_preserves_client_identity_and_blocks_other_layers() {
    use crate::context::AppCategory;
    use serde_json::json;
    let ctx = parse_dial_target(&json!({"id": 12, "app_id": "firefox"})).unwrap();
    assert_eq!(
        (ctx.window_id, ctx.category),
        (Some(12), AppCategory::Browser)
    );
    assert_eq!(
        parse_dial_target(&json!("drawer")).unwrap().category,
        AppCategory::Drawer
    );
    assert!(parse_dial_target(&json!("blocked")).is_none());
    assert!(parse_dial_target(&json!({"app_id":"firefox"})).is_none());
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

pub fn spawn_input_thread(
    socket: std::os::fd::BorrowedFd<'_>,
    overlay_tx: smithay_client_toolkit::reexports::calloop::channel::Sender<OverlayCmd>,
    native_rx: Receiver<u128>,
    shutdown: Arc<AtomicBool>,
) -> std::io::Result<thread::JoinHandle<()>> {
    let sources = find_source_devices();
    if sources.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no suitable pure mouse device found",
        ));
    }

    let mut vdev = build_virtual_device(&sources)?;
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
            let mut machine = GestureMachine::new();
            let mut press = RightPress::default();
            let mut native_right = false;
            let mut chord = SideChordMachine::new();
            let mut watchdog = FloodWatchdog::new();
            let mut forward_batch: Vec<InputEvent> = Vec::with_capacity(16);

            'main_loop: loop {
                if shutdown.load(Ordering::Relaxed) {
                    break;
                }

                while let Ok(at) = native_rx.try_recv() {
                    if let Some(event) = press.native_target(at) {
                        flush_batch(&mut vdev, &mut forward_batch);
                        emit_native(&mut vdev, event);
                    }
                }

                // Read available events from all grabbed pure mouse devices.
                let mut dead_indices = Vec::new();
                for (idx, guard) in guards.iter_mut().enumerate() {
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
                                        let actions = chord.on_side_button(ev.value(), now);
                                        emit_chord_actions(&mut vdev, &actions);
                                    }
                                    InputEventKind::Key(Key::BTN_EXTRA) => {
                                        flush_batch(&mut vdev, &mut forward_batch);
                                        let actions = chord.on_extra_button(ev.value());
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

                                        let value = ev.value();
                                        // Keep press and release paired even if settings change mid-drag.
                                        if value == 1 {
                                            native_right = !crate::settings::current().dial_enabled;
                                        }
                                        if native_right {
                                            forward_batch.push(InputEvent::new(ev.event_type(), ev.code(), value));
                                            if value == 0 { native_right = false; }
                                            continue;
                                        }
                                        if value == 1 {
                                            let pressed_at = crate::drawer::now();
                                            if press.forwarded {
                                                emit_native(&mut vdev, NativeButton::Up);
                                            }
                                            press.begin(pressed_at);
                                            let _ = overlay_tx.send(OverlayCmd::Prepare { pressed_at });
                                            machine.on_rbutton_down(now);
                                        } else if value == 0 {
                                            let gev = machine.on_rbutton_up(now);
                                            if let Some(event) = press.release(gev == GestureEvent::PassThroughRightClick) {
                                                flush_batch(&mut vdev, &mut forward_batch);
                                                emit_native(&mut vdev, event);
                                                let _ = overlay_tx.send(OverlayCmd::Hide);
                                            } else if let GestureEvent::ExecuteAndClose { active_idx } = gev {
                                                let _ = overlay_tx.send(OverlayCmd::ExecuteAndHide { active_idx });
                                            } else {
                                                let _ = overlay_tx.send(OverlayCmd::Hide);
                                            }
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

                                        match forward_axis(&mut forward_batch, &mut machine, axis, ev.value(), now) {
                                            GestureEvent::OpenDial { active_idx } => {
                                                let _ = overlay_tx.send(OverlayCmd::Show { active_idx, recognized: Instant::now() });
                                            }
                                            GestureEvent::SelectionChanged { active_idx } => {
                                                let _ = overlay_tx.send(OverlayCmd::Update { active_idx });
                                            }
                                            _ => {}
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

                let tick_ev = machine.on_tick(now);
                if let GestureEvent::OpenDial { active_idx } = tick_ev {
                    let _ = overlay_tx.send(OverlayCmd::Show { active_idx, recognized: Instant::now() });
                }

                // Wait up to 8ms for any mouse device fd to become readable.
                let mut pfds: Vec<libc::pollfd> = guards
                    .iter()
                    .map(|g| libc::pollfd {
                        fd: g.dev.as_raw_fd(),
                        events: libc::POLLIN,
                        revents: 0,
                    })
                    .collect();
                unsafe {
                    libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, 8);
                }
            }

            if press.forwarded { emit_native(&mut vdev, NativeButton::Up); }
            let cleanup = chord.release_all();
            emit_chord_actions(&mut vdev, &cleanup);
            drop(guards);
        })?;

    Ok(handle)
}

pub fn setup_signal_handlers(shutdown: Arc<AtomicBool>) -> std::io::Result<()> {
    signal_hook::flag::register(signal_hook::consts::SIGINT, shutdown.clone())?;
    signal_hook::flag::register(signal_hook::consts::SIGTERM, shutdown)?;
    Ok(())
}

pub fn native_press_channel() -> (Sender<u128>, Receiver<u128>) {
    mpsc::channel()
}

#[test]
fn right_hold_preserves_motion_before_and_after_dial_opens() {
    use RelativeAxisType as Axis;
    let mut machine = GestureMachine::new();
    let mut batch = Vec::new();
    let now = Instant::now();
    machine.on_rbutton_down(now);
    let moves = [
        (Axis::REL_X, 1),
        (Axis::REL_Y, -200),
        (Axis::REL_X, 35),
        (Axis::REL_Y, 7),
    ];
    for (axis, value) in moves {
        forward_axis(&mut batch, &mut machine, axis, value, now);
    }
    assert!(machine.is_open());
    assert_eq!(
        batch
            .iter()
            .map(|ev| (ev.code(), ev.value()))
            .collect::<Vec<_>>(),
        moves.map(|(axis, value)| (axis.0, value))
    );
}
