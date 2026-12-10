use std::os::unix::io::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use evdev::uinput::VirtualDeviceBuilder;
use evdev::{AttributeSet, Device, EventType, InputEvent, InputEventKind, Key, RelativeAxisType};

use crate::actions::UinputCmd;
use crate::chord::{ChordAction, SideChordMachine};
use crate::context::{classify_app, format_display_name, WindowContext};
use crate::gesture::{GestureEvent, GestureMachine};
use crate::mango_ipc;

/// Emergency self-kill threshold: if more than this many events arrive in 1 second,
/// assume a virtual-device feedback loop and immediately ungrab + exit.
const WATCHDOG_MAX_EVENTS_PER_SEC: u32 = 25_000;

#[derive(Debug, Clone)]
pub enum OverlayCmd {
    Show {
        active_idx: i32,
        local_x: i32,
        local_y: i32,
        monitor_name: String,
        scale: f32,
        context: WindowContext,
    },
    Update {
        active_idx: i32,
    },
    ExecuteAndHide {
        active_idx: i32,
    },
    Hide,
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

fn current_window_context() -> WindowContext {
    let client = mango_ipc::query_focused_client();
    let app_id = client
        .as_ref()
        .map(|c| c.app_id.clone())
        .unwrap_or_default();
    let category = classify_app(&app_id);
    let display_name = format_display_name(&app_id, category);
    WindowContext {
        app_id,
        display_name,
        category,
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

pub fn spawn_input_thread(
    overlay_tx: Sender<OverlayCmd>,
    uinput_rx: Receiver<UinputCmd>,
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
    let mut guards = Vec::with_capacity(sources.len());

    for mut source in sources {
        let name = device_display_name(&source);
        unsafe {
            let fd = source.as_raw_fd();
            let flags = libc::fcntl(fd, libc::F_GETFL);
            if flags >= 0 {
                libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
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
            let mut chord = SideChordMachine::new();
            let mut watchdog = FloodWatchdog::new();
            let mut forward_batch: Vec<InputEvent> = Vec::with_capacity(16);

            'main_loop: loop {
                if shutdown.load(Ordering::Relaxed) {
                    break;
                }

                // Drain pending uinput commands from action executor.
                while let Ok(cmd) = uinput_rx.try_recv() {
                    match cmd {
                        UinputCmd::RightClick => {
                            let _ = emit_tap_key(&mut vdev, Key::BTN_RIGHT);
                        }
                        UinputCmd::KeyCombo(keys) => {
                            let _ = emit_key_combo(&mut vdev, &keys);
                        }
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
                                        if value == 1 {
                                            machine.on_rbutton_down(now);
                                        } else if value == 0 {
                                            let gev = machine.on_rbutton_up(now);
                                            match gev {
                                                GestureEvent::PassThroughRightClick => {
                                                    flush_batch(&mut vdev, &mut forward_batch);
                                                    let _ = emit_tap_key(&mut vdev, Key::BTN_RIGHT);
                                                }
                                                GestureEvent::ExecuteAndClose { active_idx } => {
                                                    let _ = overlay_tx.send(
                                                        OverlayCmd::ExecuteAndHide { active_idx },
                                                    );
                                                }
                                                GestureEvent::CancelAndClose => {
                                                    let _ = overlay_tx.send(OverlayCmd::Hide);
                                                }
                                                GestureEvent::None
                                                | GestureEvent::OpenDial { .. }
                                                | GestureEvent::SelectionChanged { .. } => {}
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

                                        let val = ev.value() as f32;
                                        let (dx, dy) = match axis {
                                            RelativeAxisType::REL_X => (val, 0.0),
                                            RelativeAxisType::REL_Y => (0.0, val),
                                            _ => (0.0, 0.0),
                                        };

                                        if machine.is_open() || machine.is_pending() {
                                            if dx != 0.0 || dy != 0.0 {
                                                let gev = machine.on_rel_move(dx, dy, now);
                                                match gev {
                                                    GestureEvent::OpenDial { active_idx } => {
                                                        let (lx, ly, mon, scale) =
                                                            mango_ipc::cursor_monitor_local();
                                                        let context = current_window_context();
                                                        let _ = overlay_tx.send(OverlayCmd::Show {
                                                            active_idx,
                                                            local_x: lx,
                                                            local_y: ly,
                                                            monitor_name: mon,
                                                            scale,
                                                            context,
                                                        });
                                                    }
                                                    GestureEvent::SelectionChanged {
                                                        active_idx,
                                                    } => {
                                                        let _ = overlay_tx.send(
                                                            OverlayCmd::Update { active_idx },
                                                        );
                                                    }
                                                    _ => {}
                                                }
                                            }
                                            if matches!(
                                                axis,
                                                RelativeAxisType::REL_X | RelativeAxisType::REL_Y
                                            ) {
                                                continue;
                                            }
                                        }

                                        forward_batch.push(InputEvent::new(
                                            ev.event_type(),
                                            ev.code(),
                                            ev.value(),
                                        ));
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
                    let (lx, ly, mon, scale) = mango_ipc::cursor_monitor_local();
                    let context = current_window_context();
                    let _ = overlay_tx.send(OverlayCmd::Show {
                        active_idx,
                        local_x: lx,
                        local_y: ly,
                        monitor_name: mon,
                        scale,
                        context,
                    });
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

pub fn create_uinput_channel() -> (Sender<UinputCmd>, Receiver<UinputCmd>) {
    mpsc::channel()
}
