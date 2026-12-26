use std::{env, os::unix::io::OwnedFd, process::Stdio};

use smithay::{
    delegate_xwayland_shell,
    desktop::Window,
    reexports::{calloop::LoopHandle, wayland_server::DisplayHandle},
    utils::{Logical, Rectangle},
    wayland::{
        selection::{
            data_device::{
                current_data_device_selection_userdata, request_data_device_client_selection,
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
        xwm::{Reorder, ResizeEdge, WmWindowProperty, XwmId},
        X11Surface, X11Wm, XWayland, XWaylandEvent, XwmHandler,
    },
};
use tracing::{error, info, warn};

use crate::{
    clipboard::{Origin, SelectionData},
    state::{NeuzotCompState, ResizeEdges},
};

pub(crate) fn x11_button_to_evdev(x11_button: u32) -> Option<u32> {
    match x11_button {
        1 => Some(0x110),
        2 => Some(0x112),
        3 => Some(0x111),
        4..=7 => None,
        b @ 8..=31 => Some(b - 8 + 0x113),
        _ => None,
    }
}

#[cfg(test)]
mod button_tests {
    use super::x11_button_to_evdev;

    #[test]
    fn maps_standard_wheel_and_side_buttons() {
        assert_eq!(x11_button_to_evdev(0), None);
        assert_eq!(x11_button_to_evdev(1), Some(0x110));
        assert_eq!(x11_button_to_evdev(2), Some(0x112));
        assert_eq!(x11_button_to_evdev(3), Some(0x111));
        for scroll in 4..=7 {
            assert_eq!(x11_button_to_evdev(scroll), None);
        }
        assert_eq!(x11_button_to_evdev(8), Some(0x113));
        assert_eq!(x11_button_to_evdev(9), Some(0x114));
    }
}

const GTK_IM_MODULE_SETTING: &str = "Gtk/IMModule";

/// GTK accepts a colon-separated list. Never publish native Wayland or
/// other display-specific choices into an X11 settings channel.
fn x11_gtk_im_module(value: &str) -> Option<String> {
    if value.is_empty()
        || value.len() > 128
        || value.split(':').any(|id| {
            id.is_empty()
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        })
    {
        return None;
    }

    let list = value
        .split(':')
        .filter(|id| !matches!(*id, "wayland" | "waylandgtk" | "broadway" | "ime"))
        .collect::<Vec<_>>()
        .join(":");
    (!list.is_empty()).then_some(list)
}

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
    // Resolve policy once per compositor start. An explicit empty value opts
    // out; if neither variable is configured, leave GTK's normal fallback.
    let gtk_im_module = env::var_os("NEUZOT_X11_GTK_IM_MODULE")
        .or_else(|| env::var_os("GTK_IM_MODULE"))
        .and_then(|value| value.into_string().ok())
        .and_then(|value| x11_gtk_im_module(&value));
    loop_handle.insert_source(xwayland, move |event, _, state| match event {
        XWaylandEvent::Ready {
            x11_socket,
            display_number,
        } => {
            info!(display = format!(":{display_number}"), "XWayland ready");

            match X11Wm::start_wm(wm_handle.clone(), x11_socket, client.clone()) {
                Ok(mut wm) => {
                    if let Some(module) = gtk_im_module.as_ref() {
                        if let Err(err) = wm.set_xsettings(std::iter::once((
                            GTK_IM_MODULE_SETTING.to_owned(),
                            module.clone().into(),
                        ))) {
                            warn!(%err, "Could not publish X11 GTK input-method policy");
                        }
                    }
                    let _ = wm.set_cursor(
                        &[0, 0, 0, 0],
                        smithay::utils::Size::from((1, 1)),
                        smithay::utils::Point::from((0, 0)),
                    );
                    state.x11_display = Some(display_number);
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
        info!("Mapped XWayland window");
        let win = Window::new_x11_window(window);
        self.add_window(win);
    }

    fn property_notify(&mut self, _xwm: XwmId, window: X11Surface, property: WmWindowProperty) {
        if matches!(property, WmWindowProperty::Title | WmWindowProperty::Class) {
            self.desktop.changed();
        }
        if property == WmWindowProperty::Class {
            if let Some(id) = self.find_window_id_by_x11(&window) {
                self.retry_session_placement(id);
            }
        }
    }

    fn mapped_override_redirect_window(&mut self, _xwm: XwmId, window: X11Surface) {
        let loc = window.geometry().loc;
        let win = Window::new_x11_window(window);
        self.space.map_element(win, loc, true);
    }

    fn unmapped_window(&mut self, _xwm: XwmId, window: X11Surface) {
        self.forget_x11(&window);
        if !window.is_override_redirect() {
            let _ = window.set_mapped(false);
        }
    }

    fn destroyed_window(&mut self, _xwm: XwmId, window: X11Surface) {
        self.forget_x11(&window);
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
        self.desktop.changed();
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
        } else {
            self.desktop.changed();
        }
    }

    fn unfullscreen_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(surface) = window.wl_surface() {
            self.set_window_fullscreen(&surface, false);
        }
    }

    fn fullscreen_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(surface) = window.wl_surface() {
            self.set_window_fullscreen(&surface, true);
        }
    }

    fn unmaximize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(surface) = window.wl_surface() {
            self.set_window_maximized(&surface, false);
        }
    }

    fn maximize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(surface) = window.wl_surface() {
            self.set_window_maximized(&surface, true);
        }
    }

    fn resize_request(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        button: u32,
        resize_edge: ResizeEdge,
    ) {
        let Some((pointer, serial, start_data)) = self.validate_x11_grab(&window, button) else {
            tracing::debug!(button, "Ignoring X11 resize_request: no matching active button grab");
            return;
        };
        if let Some(id) = self.find_window_id_by_x11(&window) {
            self.begin_interactive_resize(
                id,
                ResizeEdges::from(resize_edge),
                &pointer,
                serial,
                start_data,
            );
        }
    }

    fn move_request(&mut self, _xwm: XwmId, window: X11Surface, button: u32) {
        let Some((pointer, serial, start_data)) = self.validate_x11_grab(&window, button) else {
            tracing::debug!(button, "Ignoring X11 move_request: no matching active button grab");
            return;
        };
        if let Some(id) = self.find_window_id_by_x11(&window) {
            self.begin_interactive_move(id, &pointer, serial, start_data);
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
                if let Some(SelectionData::Saved(offer)) =
                    current_data_device_selection_userdata(&self.seat).as_deref()
                {
                    self.clipboard.send(*offer, mime_type, fd);
                    return;
                }
                if let Err(err) = request_data_device_client_selection(&self.seat, mime_type, fd) {
                    warn!(
                        ?err,
                        ?selection,
                        "Failed to transfer Wayland clipboard to XWayland client"
                    );
                }
            }
            SelectionTarget::Primary => {
                if let Err(err) = request_primary_client_selection(&self.seat, mime_type, fd) {
                    warn!(
                        ?err,
                        ?selection,
                        "Failed to transfer Wayland primary selection to XWayland client"
                    );
                }
            }
        }
    }

    fn selection_pending(&mut self, _xwm: XwmId, selection: SelectionTarget) {
        if selection == SelectionTarget::Clipboard {
            self.begin_clipboard_source(Origin::X11);
        }
    }

    fn new_selection(&mut self, _xwm: XwmId, selection: SelectionTarget, mime_types: Vec<String>) {
        let origin = if self
            .xwm
            .as_ref()
            .is_some_and(|xwm| xwm.is_selection_mirror(selection))
        {
            Origin::InternalMirror
        } else {
            Origin::X11
        };
        match selection {
            SelectionTarget::Clipboard => self.offer_clipboard(origin, mime_types),
            SelectionTarget::Primary if origin == Origin::InternalMirror => {}
            SelectionTarget::Primary => {
                self.primary_activity.update(!mime_types.is_empty());
                set_primary_selection(
                    &self.display_handle,
                    &self.seat,
                    mime_types,
                    SelectionData::X11,
                );
            }
        }
    }

    fn cleared_selection(&mut self, _xwm: XwmId, selection: SelectionTarget) {
        match selection {
            SelectionTarget::Clipboard => self.clipboard_owner_gone(Origin::X11),
            SelectionTarget::Primary => {
                if current_primary_selection_userdata(&self.seat).is_some() {
                    self.primary_activity.update(false);
                    clear_primary_selection(&self.display_handle, &self.seat);
                }
            }
        }
    }
}

delegate_xwayland_shell!(NeuzotCompState);

impl NeuzotCompState {
    fn forget_x11(&mut self, window: &X11Surface) {
        let id = self.find_window_id_by_x11(window);
        if let Some(id) = id {
            self.remove_window_by_id(id);
        } else {
            let unmanaged = self
                .space
                .elements()
                .find(|w| w.x11_surface() == Some(window))
                .cloned();
            if let Some(win) = unmanaged {
                self.space.unmap_elem(&win);
            }
        }
    }
}

#[cfg(test)]
mod gtk_im_tests {
    use super::x11_gtk_im_module;

    #[test]
    fn preserves_user_choice_and_order_without_forcing_fcitx() {
        for input in [
            "fcitx",
            "fcitx5",
            "ibus",
            "xim",
            "fcitx:ibus:xim",
            "gtk-im-context-none",
        ] {
            assert_eq!(x11_gtk_im_module(input).as_deref(), Some(input));
        }
    }

    #[test]
    fn native_display_module_is_not_written_to_xsettings() {
        assert_eq!(x11_gtk_im_module("wayland:waylandgtk"), None);
        assert_eq!(
            x11_gtk_im_module("wayland:fcitx:ime:broadway").as_deref(),
            Some("fcitx")
        );
    }

    #[test]
    fn invalid_or_explicitly_empty_values_leave_xsettings_alone() {
        for input in ["", "fcitx:", "fcitx: ibus", "한글", "fcitx\nxim"] {
            assert_eq!(x11_gtk_im_module(input), None);
        }
        assert_eq!(x11_gtk_im_module(&"a".repeat(129)), None);
    }
}
