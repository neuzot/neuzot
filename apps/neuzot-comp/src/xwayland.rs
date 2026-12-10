use std::{os::unix::io::OwnedFd, process::Stdio};

use smithay::{
    delegate_xwayland_shell,
    desktop::Window,
    reexports::{calloop::LoopHandle, wayland_server::DisplayHandle},
    utils::{Logical, Rectangle},
    wayland::{
        selection::{
            data_device::{
                clear_data_device_selection, current_data_device_selection_userdata,
                request_data_device_client_selection, set_data_device_selection,
            },
            primary_selection::{
                clear_primary_selection, current_primary_selection_userdata,
                request_primary_client_selection, set_primary_selection,
            },
            SelectionTarget,
        },
        xwayland_shell::{XWaylandShellHandler, XWaylandShellState},
    },
    xwayland::{
        xwm::{Reorder, ResizeEdge, XwmId},
        X11Surface, X11Wm, XWayland, XWaylandEvent, XwmHandler,
    },
};
use tracing::{error, info, warn};

use crate::state::{NeuzotCompState, ResizeEdges};

/// Spawns `Xwayland` and attaches its readiness/lifecycle events to `loop_handle`.
pub fn spawn_xwayland(
    loop_handle: LoopHandle<'static, NeuzotCompState>,
    dh: &DisplayHandle,
) -> Result<(), Box<dyn std::error::Error>> {
    let (xwayland, client) = XWayland::spawn(
        dh,
        None,
        std::iter::empty::<(String, String)>(),
        true,
        Stdio::null(),
        Stdio::null(),
        |_| {},
    )?;

    let wm_handle = loop_handle.clone();
    loop_handle.insert_source(xwayland, move |event, _, state| match event {
        XWaylandEvent::Ready {
            x11_socket,
            display_number,
        } => {
            info!(display = format!(":{display_number}"), "XWayland ready");
            state.x11_display = Some(display_number);
            match X11Wm::start_wm(wm_handle.clone(), x11_socket, client.clone()) {
                Ok(mut wm) => {
                    let _ = wm.set_cursor(
                        &[0, 0, 0, 0],
                        smithay::utils::Size::from((1, 1)),
                        smithay::utils::Point::from((0, 0)),
                    );
                    state.xwm = Some(wm);
                    info!(
                        display = format!(":{display_number}"),
                        "X11 Window Manager (XWM) started"
                    );
                }
                Err(err) => {
                    error!(%err, "Failed to start X11Wm");
                }
            }
        }
        XWaylandEvent::Error => {
            warn!("XWayland exited with an error");
            state.xwm = None;
            state.x11_display = None;
        }
    })?;

    Ok(())
}

impl XWaylandShellHandler for NeuzotCompState {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.xwayland_shell_state
    }
}

impl XwmHandler for NeuzotCompState {
    fn xwm_state(&mut self, _xwm: XwmId) -> &mut X11Wm {
        self.xwm.as_mut().expect("X11Wm must be initialized")
    }

    fn new_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    fn new_override_redirect_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    fn map_window_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Err(err) = window.set_mapped(true) {
            warn!(%err, "Failed to map X11 window");
            return;
        }
        info!(title = %window.title(), class = %window.class(), "Mapped XWayland window");
        let win = Window::new_x11_window(window);
        self.add_window(win);
    }

    fn mapped_override_redirect_window(&mut self, _xwm: XwmId, window: X11Surface) {
        let loc = window.geometry().loc;
        let win = Window::new_x11_window(window);
        self.space.map_element(win, loc, true);
    }

    fn unmapped_window(&mut self, _xwm: XwmId, window: X11Surface) {
        let found = self
            .space
            .elements()
            .find(|w| w.x11_surface() == Some(&window))
            .cloned();
        if let Some(win) = found {
            self.space.unmap_elem(&win);
        }
        if !window.is_override_redirect() {
            let _ = window.set_mapped(false);
        }
        self.remove_dead_windows();
    }

    fn destroyed_window(&mut self, _xwm: XwmId, window: X11Surface) {
        let found = self
            .space
            .elements()
            .find(|w| w.x11_surface() == Some(&window))
            .cloned();
        if let Some(win) = found {
            self.space.unmap_elem(&win);
        }
        self.remove_dead_windows();
    }

    fn configure_request(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<u32>,
        h: Option<u32>,
        _reorder: Option<Reorder>,
    ) {
        let mut geo = window.geometry();
        if let Some(x) = x {
            geo.loc.x = x;
        }
        if let Some(y) = y {
            geo.loc.y = y;
        }
        if let Some(w) = w {
            geo.size.w = w as i32;
        }
        if let Some(h) = h {
            geo.size.h = h as i32;
        }
        let _ = window.configure(geo);
    }

    fn configure_notify(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        geometry: Rectangle<i32, Logical>,
        _above: Option<u32>,
    ) {
        if window.is_override_redirect() {
            let found = self
                .space
                .elements()
                .find(|w| w.x11_surface() == Some(&window))
                .cloned();
            if let Some(win) = found {
                self.space.map_element(win, geometry.loc, false);
            }
        }
    }

    fn resize_request(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        _button: u32,
        resize_edge: ResizeEdge,
    ) {
        if let Some(id) = self.find_window_id_by_x11(&window) {
            self.begin_interactive_resize(id, ResizeEdges::from(resize_edge));
        }
    }

    fn move_request(&mut self, _xwm: XwmId, window: X11Surface, _button: u32) {
        if let Some(id) = self.find_window_id_by_x11(&window) {
            self.begin_interactive_move(id);
        }
    }

    fn allow_selection_access(&mut self, _xwm: XwmId, _selection: SelectionTarget) -> bool {
        true
    }

    fn send_selection(
        &mut self,
        _xwm: XwmId,
        selection: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
    ) {
        match selection {
            SelectionTarget::Clipboard => {
                if let Err(err) = request_data_device_client_selection(&self.seat, mime_type, fd) {
                    warn!(?err, ?selection, "Failed to transfer Wayland clipboard to XWayland client");
                }
            }
            SelectionTarget::Primary => {
                if let Err(err) = request_primary_client_selection(&self.seat, mime_type, fd) {
                    warn!(?err, ?selection, "Failed to transfer Wayland primary selection to XWayland client");
                }
            }
        }
    }

    fn new_selection(&mut self, _xwm: XwmId, selection: SelectionTarget, mime_types: Vec<String>) {
        match selection {
            SelectionTarget::Clipboard => {
                set_data_device_selection(&self.display_handle, &self.seat, mime_types, ());
            }
            SelectionTarget::Primary => {
                set_primary_selection(&self.display_handle, &self.seat, mime_types, ());
            }
        }
    }

    fn cleared_selection(&mut self, _xwm: XwmId, selection: SelectionTarget) {
        match selection {
            SelectionTarget::Clipboard => {
                if current_data_device_selection_userdata(&self.seat).is_some() {
                    clear_data_device_selection(&self.display_handle, &self.seat);
                }
            }
            SelectionTarget::Primary => {
                if current_primary_selection_userdata(&self.seat).is_some() {
                    clear_primary_selection(&self.display_handle, &self.seat);
                }
            }
        }
    }
}

delegate_xwayland_shell!(NeuzotCompState);
