use std::os::unix::io::OwnedFd;

use smithay::{
    backend::{
        allocator::dmabuf::Dmabuf,
        renderer::utils::on_commit_buffer_handler,
    },
    delegate_compositor, delegate_data_control, delegate_data_device, delegate_dmabuf,
    delegate_input_method_manager, delegate_layer_shell, delegate_output, delegate_seat,
    delegate_session_lock, delegate_shm, delegate_text_input_manager,
    delegate_virtual_keyboard_manager, delegate_xdg_decoration, delegate_xdg_shell,
    desktop::{layer_map_for_output, LayerSurface as DesktopLayerSurface, Window},
    input::{pointer::CursorImageStatus, Seat, SeatHandler, SeatState},
    reexports::{
        wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as XdgDecoMode,
        wayland_server::{
            protocol::{wl_buffer, wl_output::WlOutput, wl_seat, wl_surface::WlSurface},
            Client,
        },
    },
    utils::{Logical, Rectangle, Serial, SERIAL_COUNTER},
    wayland::{
        buffer::BufferHandler,
        compositor::{with_states, CompositorClientState, CompositorHandler, CompositorState},
        dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        input_method::{InputMethodHandler, PopupSurface as InputMethodPopupSurface},
        output::OutputHandler,
        selection::{
            data_device::{
                ClientDndGrabHandler, DataDeviceHandler, DataDeviceState, ServerDndGrabHandler,
            },
            wlr_data_control::{DataControlHandler, DataControlState},
            SelectionHandler,
        },
        session_lock::{
            LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker,
        },
        shell::{
            wlr_layer::{
                Layer, LayerSurface, LayerSurfaceData, WlrLayerShellHandler, WlrLayerShellState,
            },
            xdg::{
                decoration::XdgDecorationHandler, PopupSurface, PositionerState, ToplevelSurface,
                XdgShellHandler, XdgShellState, XdgToplevelSurfaceData,
            },
        },
        shm::{ShmHandler, ShmState},
    },
    xwayland::XWaylandClientData,
};
use tracing::info;

use crate::{
    config::resolve_decoration_mode,
    state::{ClientState, NeuzotCompState},
};

impl BufferHandler for NeuzotCompState {
    fn buffer_destroyed(&mut self, _buffer: &wl_buffer::WlBuffer) {}
}

impl CompositorHandler for NeuzotCompState {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        if let Some(data) = client.get_data::<XWaylandClientData>() {
            return &data.compositor_state;
        }
        &client.get_data::<ClientState>().unwrap().compositor_state
    }

    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);

        // Handle xdg toplevel commits.
        if let Some(window) = self.find_window_by_surface(surface) {
            window.on_commit();
            let initial_configure_sent = with_states(surface, |states| {
                states
                    .data_map
                    .get::<XdgToplevelSurfaceData>()
                    .map(|d| d.lock().unwrap().initial_configure_sent)
                    .unwrap_or(true)
            });
            if !initial_configure_sent {
                if let Some(toplevel) = window.toplevel() {
                    toplevel.send_configure();
                }
            }
            return;
        }

        // Handle wlr-layer-shell commits (e.g. neuzot-drawer, neuzot-notify).
        let is_layer = {
            let mut map = layer_map_for_output(&self.output);
            let found = map
                .layers()
                .find(|l| l.wl_surface() == surface)
                .cloned();
            if let Some(layer) = found {
                let initial_configure_sent = with_states(surface, |states| {
                    states
                        .data_map
                        .get::<LayerSurfaceData>()
                        .map(|d| d.lock().unwrap().initial_configure_sent)
                        .unwrap_or(true)
                });
                map.arrange();
                if !initial_configure_sent {
                    layer.layer_surface().send_configure();
                }
                true
            } else {
                false
            }
        };

        if is_layer {
            self.retile();
        }
    }
}

impl ShmHandler for NeuzotCompState {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}

impl DmabufHandler for NeuzotCompState {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf_state
    }

    fn dmabuf_imported(
        &mut self,
        _global: &DmabufGlobal,
        _dmabuf: Dmabuf,
        notifier: ImportNotifier,
    ) {
        let _ = notifier.successful::<Self>();
    }
}

impl XdgShellHandler for NeuzotCompState {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        let window = Window::new_wayland_window(surface);
        self.add_window(window);
    }

    fn toplevel_destroyed(&mut self, _surface: ToplevelSurface) {
        self.remove_dead_windows();
    }

    fn new_popup(&mut self, _surface: PopupSurface, _positioner: PositionerState) {}

    fn grab(&mut self, _surface: PopupSurface, _seat: wl_seat::WlSeat, _serial: Serial) {}

    fn reposition_request(
        &mut self,
        _surface: PopupSurface,
        _positioner: PositionerState,
        _token: u32,
    ) {
    }
}

impl XdgDecorationHandler for NeuzotCompState {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        let mode = resolve_decoration_mode(self.settings.decoration_mode, None);
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(mode);
        });
        toplevel.send_configure();
    }

    fn request_mode(&mut self, toplevel: ToplevelSurface, requested: XdgDecoMode) {
        let mode = resolve_decoration_mode(self.settings.decoration_mode, Some(requested));
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(mode);
        });
        toplevel.send_configure();
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        let mode = resolve_decoration_mode(self.settings.decoration_mode, None);
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(mode);
        });
        toplevel.send_configure();
    }
}

impl WlrLayerShellHandler for NeuzotCompState {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layer_shell_state
    }

    fn new_layer_surface(
        &mut self,
        surface: LayerSurface,
        _output: Option<WlOutput>,
        layer: Layer,
        namespace: String,
    ) {
        info!(?layer, %namespace, "Mapped wlr-layer-shell surface");
        let desktop_layer = DesktopLayerSurface::new(surface, namespace);
        {
            let mut map = layer_map_for_output(&self.output);
            let _ = map.map_layer(&desktop_layer);
            map.arrange();
        }
        self.retile();
        self.sync_keyboard_focus(SERIAL_COUNTER.next_serial());
    }

    fn layer_destroyed(&mut self, surface: LayerSurface) {
        {
            let mut map = layer_map_for_output(&self.output);
            let found = map
                .layers()
                .find(|l| l.layer_surface() == &surface)
                .cloned();
            if let Some(layer) = found {
                map.unmap_layer(&layer);
                map.arrange();
            }
        }
        self.retile();
    }
}

impl SeatHandler for NeuzotCompState {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seat_state
    }

    fn focus_changed(&mut self, _seat: &Seat<Self>, _focused: Option<&WlSurface>) {}

    fn cursor_image(&mut self, _seat: &Seat<Self>, _image: CursorImageStatus) {}
}

impl SelectionHandler for NeuzotCompState {
    type SelectionUserData = ();
}

impl DataDeviceHandler for NeuzotCompState {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data_device_state
    }
}

impl DataControlHandler for NeuzotCompState {
    fn data_control_state(&self) -> &DataControlState {
        &self.data_control_state
    }
}

impl ClientDndGrabHandler for NeuzotCompState {}

impl ServerDndGrabHandler for NeuzotCompState {
    fn send(&mut self, _mime_type: String, _fd: OwnedFd, _seat: Seat<Self>) {}
}

impl OutputHandler for NeuzotCompState {}

impl InputMethodHandler for NeuzotCompState {
    fn new_popup(&mut self, _surface: InputMethodPopupSurface) {}

    fn dismiss_popup(&mut self, _surface: InputMethodPopupSurface) {}

    fn popup_repositioned(&mut self, _surface: InputMethodPopupSurface) {}

    fn parent_geometry(&self, parent: &WlSurface) -> Rectangle<i32, Logical> {
        self.find_window_by_surface(parent)
            .and_then(|win| self.space.element_geometry(&win))
            .unwrap_or_default()
    }
}

impl SessionLockHandler for NeuzotCompState {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.session_lock_state
    }

    fn lock(&mut self, confirmation: SessionLocker) {
        self.locked = true;
        confirmation.lock();
        self.sync_keyboard_focus(SERIAL_COUNTER.next_serial());
    }

    fn unlock(&mut self) {
        self.locked = false;
        self.lock_surface = None;
        self.sync_keyboard_focus(SERIAL_COUNTER.next_serial());
    }

    fn new_surface(&mut self, surface: LockSurface, _output: WlOutput) {
        surface.with_pending_state(|state| {
            state.size = Some((self.output_size.w as u32, self.output_size.h as u32).into());
        });
        surface.send_configure();
        self.lock_surface = Some(surface);
        self.sync_keyboard_focus(SERIAL_COUNTER.next_serial());
    }
}

delegate_compositor!(NeuzotCompState);
delegate_shm!(NeuzotCompState);
delegate_dmabuf!(NeuzotCompState);
delegate_xdg_shell!(NeuzotCompState);
delegate_xdg_decoration!(NeuzotCompState);
delegate_layer_shell!(NeuzotCompState);
delegate_seat!(NeuzotCompState);
delegate_data_device!(NeuzotCompState);
delegate_data_control!(NeuzotCompState);
delegate_output!(NeuzotCompState);
delegate_text_input_manager!(NeuzotCompState);
delegate_input_method_manager!(NeuzotCompState);
delegate_virtual_keyboard_manager!(NeuzotCompState);
delegate_session_lock!(NeuzotCompState);
