//! Native Wayland session lock using `ext-session-lock-v1`.

use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    output::{OutputHandler, OutputState},
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        Capability, SeatHandler, SeatState,
    },
    session_lock::{
        SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface,
        SessionLockSurfaceConfigure,
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use wayland_client::{
    Connection, Proxy, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_seat, wl_shm, wl_surface},
};

use crate::auth::{current_username, verify_password};
use crate::render::{LockVisualState, render_lock_frame};

struct LockSurfaceEntry {
    output: wl_output::WlOutput,
    lock_surface: SessionLockSurface,
    width: u32,
    height: u32,
}

struct LockApp {
    registry_state: RegistryState,
    output_state: OutputState,
    compositor_state: CompositorState,
    seat_state: SeatState,
    shm: Shm,
    pool: SlotPool,
    session_lock: Option<SessionLock>,
    surfaces: Vec<LockSurfaceEntry>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    username: Option<String>,
    password: String,
    visual: LockVisualState,
    modifiers: Modifiers,
    exit: bool,
}

impl LockApp {
    fn redraw(&mut self, index: usize) {
        let (width, height, surface) = match self.surfaces.get(index) {
            Some(entry) if entry.width > 0 && entry.height > 0 => (
                entry.width,
                entry.height,
                entry.lock_surface.wl_surface().clone(),
            ),
            _ => return,
        };

        let stride = width as i32 * 4;
        let (buffer, canvas) = match self.pool.create_buffer(
            width as i32,
            height as i32,
            stride,
            wl_shm::Format::Xrgb8888,
        ) {
            Ok(result) => result,
            Err(err) => {
                eprintln!("neuzot-lock: failed to allocate a frame buffer: {err}");
                return;
            }
        };

        render_lock_frame(
            canvas,
            width,
            height,
            self.visual,
            self.password.chars().count(),
        );

        if let Err(err) = buffer.attach_to(&surface) {
            eprintln!("neuzot-lock: failed to attach the frame buffer: {err}");
            return;
        }

        surface.damage(0, 0, width as i32, height as i32);
        surface.commit();
    }

    fn redraw_all(&mut self) {
        for index in 0..self.surfaces.len() {
            self.redraw(index);
        }
    }

    fn submit_password(&mut self, conn: &Connection) {
        self.visual = LockVisualState::Verifying;
        self.redraw_all();

        let result = match self.username.as_deref() {
            Some(username) => verify_password(username, &self.password),
            None => Err("could not determine the current user".to_owned()),
        };

        match result {
            Ok(true) => {
                if let Some(lock) = self.session_lock.take() {
                    lock.unlock();
                }
                let _ = conn.flush();
                let _ = conn.roundtrip();
                self.exit = true;
            }
            Ok(false) | Err(_) => {
                self.password.clear();
                self.visual = LockVisualState::Failed;
                self.redraw_all();
            }
        }
    }
}

/// Runs the ext-session-lock-v1 session lock until it is unlocked or finished.
pub fn run_lock() -> Result<(), String> {
    let conn = Connection::connect_to_env()
        .map_err(|err| format!("failed to connect to the Wayland display: {err}"))?;

    let (globals, mut event_queue) = registry_queue_init::<LockApp>(&conn)
        .map_err(|err| format!("failed to initialize the Wayland registry: {err}"))?;
    let qh = event_queue.handle();

    let registry_state = RegistryState::new(&globals);
    let output_state = OutputState::new(&globals, &qh);
    let compositor_state = CompositorState::bind(&globals, &qh)
        .map_err(|err| format!("failed to bind wl_compositor: {err}"))?;
    let seat_state = SeatState::new(&globals, &qh);
    let shm =
        Shm::bind(&globals, &qh).map_err(|err| format!("failed to bind wl_shm: {err}"))?;
    let pool = SlotPool::new(1024 * 1024, &shm)
        .map_err(|err| format!("failed to create a shared memory pool: {err}"))?;

    let session_lock_state = SessionLockState::new(&globals, &qh);
    let session_lock = session_lock_state
        .lock(&qh)
        .map_err(|err| format!("failed to lock the session: {err}"))?;

    let mut surfaces = Vec::new();
    for output in output_state.outputs() {
        let surface = compositor_state.create_surface(&qh);
        let lock_surface = session_lock.create_lock_surface(surface, &output, &qh);
        surfaces.push(LockSurfaceEntry {
            output,
            lock_surface,
            width: 0,
            height: 0,
        });
    }

    let mut app = LockApp {
        registry_state,
        output_state,
        compositor_state,
        seat_state,
        shm,
        pool,
        session_lock: Some(session_lock),
        surfaces,
        keyboard: None,
        username: current_username(),
        password: String::new(),
        visual: LockVisualState::Idle,
        modifiers: Modifiers::default(),
        exit: false,
    };

    while !app.exit {
        event_queue
            .blocking_dispatch(&mut app)
            .map_err(|err| format!("Wayland dispatch failed: {err}"))?;
    }

    Ok(())
}

impl SessionLockHandler for LockApp {
    fn locked(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _session_lock: SessionLock) {
    }

    fn finished(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _session_lock: SessionLock,
    ) {
        self.exit = true;
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        surface: SessionLockSurface,
        configure: SessionLockSurfaceConfigure,
        _serial: u32,
    ) {
        let id = surface.wl_surface().id();
        if let Some(index) = self
            .surfaces
            .iter()
            .position(|entry| entry.lock_surface.wl_surface().id() == id)
        {
            let (width, height) = configure.new_size;
            self.surfaces[index].width = width;
            self.surfaces[index].height = height;
            self.redraw(index);
        }
    }
}

impl KeyboardHandler for LockApp {
    fn enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _surface: &wl_surface::WlSurface,
        _serial: u32,
        _raw: &[u32],
        _keysyms: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _surface: &wl_surface::WlSurface,
        _serial: u32,
    ) {
    }

    fn press_key(
        &mut self,
        conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        event: KeyEvent,
    ) {
        match event.keysym {
            Keysym::Return | Keysym::KP_Enter => self.submit_password(conn),
            Keysym::BackSpace => {
                self.password.pop();
                self.redraw_all();
            }
            Keysym::Escape => {
                self.password.clear();
                self.visual = LockVisualState::Idle;
                self.redraw_all();
            }
            _ => {
                if self.modifiers.ctrl {
                    return;
                }

                let Some(text) = event.utf8.as_deref() else {
                    return;
                };

                let mut typed = false;
                for character in text.chars() {
                    if !character.is_control() {
                        self.password.push(character);
                        typed = true;
                    }
                }

                if typed {
                    self.visual = LockVisualState::Typing;
                    self.redraw_all();
                }
            }
        }
    }

    fn repeat_key(
        &mut self,
        conn: &Connection,
        qh: &QueueHandle<Self>,
        keyboard: &wl_keyboard::WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        self.press_key(conn, qh, keyboard, serial, event);
    }

    fn release_key(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        _event: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _keyboard: &wl_keyboard::WlKeyboard,
        _serial: u32,
        modifiers: Modifiers,
        _raw_modifiers: RawModifiers,
        _layout: u32,
    ) {
        self.modifiers = modifiers;
    }
}

impl CompositorHandler for LockApp {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_factor: i32,
    ) {
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for LockApp {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        let Some(lock) = self.session_lock.clone() else {
            return;
        };
        if self.surfaces.iter().any(|entry| entry.output == output) {
            return;
        }

        let surface = self.compositor_state.create_surface(qh);
        let lock_surface = lock.create_lock_surface(surface, &output, qh);

        self.surfaces.push(LockSurfaceEntry {
            output,
            lock_surface,
            width: 0,
            height: 0,
        });
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        self.surfaces.retain(|entry| entry.output != output);
    }
}

impl SeatHandler for LockApp {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _seat: wl_seat::WlSeat) {
    }

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            match self.seat_state.get_keyboard(qh, &seat, None) {
                Ok(keyboard) => self.keyboard = Some(keyboard),
                Err(err) => eprintln!("neuzot-lock: failed to create a keyboard: {err}"),
            }
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard {
            if let Some(keyboard) = self.keyboard.take() {
                if keyboard.version() >= 3 {
                    keyboard.release();
                }
            }
        }
    }

    fn remove_seat(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _seat: wl_seat::WlSeat,
    ) {
        if let Some(keyboard) = self.keyboard.take() {
            if keyboard.version() >= 3 {
                keyboard.release();
            }
        }
    }
}

impl ProvidesRegistryState for LockApp {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }

    registry_handlers![OutputState, SeatState];
}

impl ShmHandler for LockApp {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

smithay_client_toolkit::delegate_registry!(LockApp);
smithay_client_toolkit::delegate_dispatch2!(LockApp);
