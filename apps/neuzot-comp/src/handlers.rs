use std::os::unix::io::OwnedFd;

use smithay::reexports::wayland_server::Resource;
use smithay::{
    backend::{allocator::dmabuf::Dmabuf, renderer::utils::on_commit_buffer_handler},
    delegate_alpha_modifier, delegate_compositor, delegate_cursor_shape, delegate_data_control,
    delegate_data_device, delegate_dmabuf, delegate_drm_syncobj, delegate_fractional_scale,
    delegate_idle_inhibit, delegate_idle_notify, delegate_input_method_manager,
    delegate_keyboard_shortcuts_inhibit, delegate_layer_shell, delegate_output,
    delegate_pointer_constraints, delegate_presentation, delegate_primary_selection,
    delegate_relative_pointer, delegate_seat, delegate_session_lock, delegate_shm,
    delegate_single_pixel_buffer, delegate_text_input_manager, delegate_viewporter,
    delegate_virtual_keyboard_manager, delegate_xdg_activation, delegate_xdg_decoration,
    delegate_xdg_shell,
    desktop::{
        LayerSurface as DesktopLayerSurface, PopupKeyboardGrab, PopupKind, PopupPointerGrab,
        PopupUngrabStrategy, Window, find_popup_root_surface, get_popup_toplevel_coords,
        layer_map_for_output,
    },
    input::{
        Seat, SeatHandler, SeatState,
        pointer::{CursorImageStatus, PointerHandle},
    },
    reexports::{
        wayland_protocols::xdg::{
            decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as XdgDecoMode,
            shell::server::xdg_toplevel,
        },
        wayland_server::{
            Client,
            protocol::{wl_buffer, wl_output::WlOutput, wl_seat, wl_surface::WlSurface},
        },
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER, Serial},
    wayland::{
        buffer::BufferHandler,
        compositor::{CompositorClientState, CompositorHandler, CompositorState, with_states},
        dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        drm_syncobj::{DrmSyncobjHandler, DrmSyncobjState},
        fractional_scale::{FractionalScaleHandler, with_fractional_scale},
        idle_inhibit::IdleInhibitHandler,
        idle_notify::{IdleNotifierHandler, IdleNotifierState},
        input_method::{InputMethodHandler, PopupSurface as InputMethodPopupSurface},
        keyboard_shortcuts_inhibit::{
            KeyboardShortcutsInhibitHandler, KeyboardShortcutsInhibitState,
            KeyboardShortcutsInhibitor,
        },
        output::OutputHandler,
        pointer_constraints::{PointerConstraintsHandler, with_pointer_constraint},
        selection::{
            SelectionHandler, SelectionSource, SelectionTarget,
            data_device::{
                ClientDndGrabHandler, DataDeviceHandler, DataDeviceState, ServerDndGrabHandler,
                set_data_device_focus,
            },
            primary_selection::{
                PrimarySelectionHandler, PrimarySelectionState, set_primary_focus,
            },
            wlr_data_control::{DataControlHandler, DataControlState},
        },
        session_lock::{LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker},
        shell::{
            wlr_layer::{
                KeyboardInteractivity, Layer, LayerSurface, LayerSurfaceData, WlrLayerShellHandler,
                WlrLayerShellState,
            },
            xdg::{
                PopupSurface, PositionerState, ToplevelSurface, XdgPopupSurfaceData,
                XdgShellHandler, XdgShellState, XdgToplevelSurfaceData,
                decoration::XdgDecorationHandler,
            },
        },
        shm::{ShmHandler, ShmState},
        tablet_manager::TabletSeatHandler,
        xdg_activation::{
            XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
        },
    },
    xwayland::XWaylandClientData,
};
use tracing::{info, warn};

use crate::{
    config::resolve_decoration_mode,
    state::{ClientState, NeuzotCompState, ResizeEdges},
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

    fn new_surface(&mut self, surface: &WlSurface) {
        use smithay::{
            backend::renderer::sync::Fence,
            reexports::calloop::Interest,
            wayland::{
                compositor::{BufferAssignment, SurfaceAttributes, add_blocker, add_pre_commit_hook},
                dmabuf::get_dmabuf,
                drm_syncobj::DrmSyncobjCachedState,
            },
        };

        // Smithay expects the acquire fence to be ready before applying a
        // surface transaction. Keep displaying the last completed buffer.
        add_pre_commit_hook::<Self, _>(surface, |state, dh, surface| {
            // add_blocker takes the surface lock too. Leave with_states first.
            let Some((dmabuf, acquire)) = with_states(surface, |states| {
                let mut attrs = states.cached_state.get::<SurfaceAttributes>();
                let BufferAssignment::NewBuffer(buffer) = attrs.pending().buffer.as_ref()? else {
                    return None;
                };
                let dmabuf = get_dmabuf(buffer).ok()?.clone();
                let mut sync = states.cached_state.get::<DrmSyncobjCachedState>();
                Some((dmabuf, sync.pending().acquire_point.clone()))
            }) else {
                return;
            };
            let Some(client) = surface.client() else {
                return;
            };
            let dh = dh.clone();
            let ready = move |state: &mut Self| {
                state.client_compositor_state(&client).blocker_cleared(state, &dh);
                Ok(())
            };
            if let Some(point) = acquire {
                if point.is_signaled() {
                    return;
                }
                match point.generate_blocker() {
                    Ok((blocker, source)) => {
                        let result = state.loop_handle.insert_source(source, move |(), _, s| ready(s));
                        if result.is_ok() {
                            add_blocker(surface, blocker);
                        } else {
                            warn!("failed to register DRM acquire fence");
                        }
                    }
                    Err(err) => warn!(%err, "failed to create DRM acquire fence source"),
                }
            } else if let Ok((blocker, source)) = dmabuf.generate_blocker(Interest::READ) {
                let result = state.loop_handle.insert_source(source, move |(), _, s| ready(s));
                if result.is_ok() {
                    add_blocker(surface, blocker);
                } else {
                    warn!("failed to register DMA-BUF readiness source");
                }
            }
        });
    }

    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);
        self.popups.commit(surface);

        let scale = self.output.current_scale().fractional_scale();
        with_states(surface, |states| {
            with_fractional_scale(states, |fs| {
                fs.set_preferred_scale(scale);
            });
        });

        // Handle xdg popup initial configure.
        if let Some(PopupKind::Xdg(ref popup)) = self.popups.find_popup(surface) {
            let initial_configure_sent = with_states(surface, |states| {
                states
                    .data_map
                    .get::<XdgPopupSurfaceData>()
                    .map(|d| d.lock().unwrap().initial_configure_sent)
                    .unwrap_or(true)
            });
            if !initial_configure_sent {
                let _ = popup.send_configure();
            }
            return;
        }

        // Handle xdg toplevel commits.
        self.map_deferred_toplevel(surface);
        if let Some(window) = self.find_window_by_surface(surface) {
            window.on_commit();
            // A client may acknowledge a new size after the layout was published.
            let size = window.geometry().size;
            let previous = window.user_data().get_or_insert(|| std::cell::Cell::new(None));
            if previous.replace(Some(size)) != Some(size) {
                self.desktop.changed();
            }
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
        let layer_focus_changed = {
            let mut map = layer_map_for_output(&self.output);
            let found = map.layers().find(|l| l.wl_surface() == surface).cloned();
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
                // Drawer focus can change while the exclusive zone stays fixed.
                // Remember the previous committed mode on this layer alone.
                let mode = (layer.layer(), layer.cached_state().keyboard_interactivity);
                let previous = layer.user_data().get_or_insert(|| {
                    std::cell::Cell::new((layer.layer(), KeyboardInteractivity::None))
                });
                let changed = previous.replace(mode) != mode;
                if changed {
                    if mode == (Layer::Bottom, KeyboardInteractivity::OnDemand)
                        && layer.namespace() == "rice-shell-drawer"
                    {
                        self.drawer_focus = Some(surface.clone());
                    } else if self.drawer_focus.as_ref() == Some(surface) {
                        self.drawer_focus = None;
                    }
                }
                Some(changed)
            } else {
                None
            }
        };

        if let Some(focus_changed) = layer_focus_changed {
            // Layer surfaces (drawer/OSD/popups) commit on every animation frame.
            // Only re-tile clients when the usable area actually changed; otherwise
            // this floods every toplevel with configure events and causes flicker.
            if self.layout_zone != Some(self.non_exclusive_zone()) {
                self.retile();
            } else if focus_changed {
                self.sync_keyboard_focus(SERIAL_COUNTER.next_serial());
            }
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

impl NeuzotCompState {
    fn popup_geometry(
        &self,
        kind: &PopupKind,
        positioner: &PositionerState,
    ) -> Rectangle<i32, Logical> {
        if let Ok(root) = find_popup_root_surface(kind) {
            if let Some(win) = self.find_window_by_surface(&root) {
                if let Some(win_geo) = self.space.element_geometry(&win) {
                    let mut target = Rectangle::from_size(self.output_size);
                    target.loc -= get_popup_toplevel_coords(kind);
                    target.loc -= win_geo.loc;
                    positioner.get_unconstrained_geometry(target)
                } else {
                    positioner.get_geometry()
                }
            } else {
                positioner.get_geometry()
            }
        } else {
            positioner.get_geometry()
        }
    }
}

impl XdgShellHandler for NeuzotCompState {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        // Most clients supply the app ID and parent after creating the role.
        if self.defer_for_restore(&surface) {
            return;
        }
        let window = Window::new_wayland_window(surface);
        self.add_window(window);
    }

    fn app_id_changed(&mut self, surface: ToplevelSurface) {
        if let Some(id) = self.find_window_id_by_surface(surface.wl_surface()) {
            self.desktop.changed();
            self.retry_session_placement(id);
        }
    }

    fn title_changed(&mut self, _surface: ToplevelSurface) {
        self.desktop.changed();
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        self.forget_deferred_toplevel(&surface);
        // Match the role itself. A late destroy must not remove a replacement
        // role on the same wl_surface, or an unrelated XWayland window.
        let id = self.workspaces.iter().flatten().find_map(|entry| {
            (entry.window.toplevel()?.xdg_toplevel() == surface.xdg_toplevel()).then_some(entry.id)
        });
        if let Some(id) = id {
            self.detach_toplevel(id);
        } else {
            tracing::debug!(role = ?surface.xdg_toplevel().id(), "Toplevel already absent");
        }
    }

    fn move_request(&mut self, surface: ToplevelSurface, seat: wl_seat::WlSeat, serial: Serial) {
        let Some((pointer, start_data)) =
            self.validate_wayland_grab(&seat, surface.wl_surface(), serial)
        else {
            tracing::debug!(?serial, "Ignoring move_request: invalid or expired grab serial");
            return;
        };
        if let Some(id) = self.find_window_id_by_surface(surface.wl_surface()) {
            self.begin_interactive_move(id, &pointer, serial, start_data);
        }
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        seat: wl_seat::WlSeat,
        serial: Serial,
        edges: xdg_toplevel::ResizeEdge,
    ) {
        let Some((pointer, start_data)) =
            self.validate_wayland_grab(&seat, surface.wl_surface(), serial)
        else {
            tracing::debug!(?serial, "Ignoring resize_request: invalid or expired grab serial");
            return;
        };
        if let Some(id) = self.find_window_id_by_surface(surface.wl_surface()) {
            self.begin_interactive_resize(id, ResizeEdges::from(edges), &pointer, serial, start_data);
        }
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        self.set_window_maximized(surface.wl_surface(), true);
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        self.set_window_maximized(surface.wl_surface(), false);
    }

    fn fullscreen_request(&mut self, surface: ToplevelSurface, _output: Option<WlOutput>) {
        self.set_window_fullscreen(surface.wl_surface(), true);
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        self.set_window_fullscreen(surface.wl_surface(), false);
    }

    fn new_popup(&mut self, surface: PopupSurface, positioner: PositionerState) {
        let kind = PopupKind::Xdg(surface.clone());
        let geo = self.popup_geometry(&kind, &positioner);
        surface.with_pending_state(|state| {
            state.geometry = geo;
            state.positioner = positioner;
        });

        if let Err(err) = self.popups.track_popup(kind) {
            warn!(%err, "Failed to track XDG popup");
        }
    }

    fn grab(&mut self, surface: PopupSurface, _seat: wl_seat::WlSeat, serial: Serial) {
        let kind = PopupKind::Xdg(surface);
        let Ok(root) = find_popup_root_surface(&kind) else {
            return;
        };
        let seat = self.seat.clone();
        if let Ok(mut grab) = self.popups.grab_popup(root, kind, &seat, serial) {
            if self.locked || self.active_grab.is_some() {
                grab.ungrab(PopupUngrabStrategy::All);
                return;
            }
            if let Some(keyboard) = seat.get_keyboard() {
                if keyboard.is_grabbed()
                    && !(keyboard.has_grab(serial)
                        || keyboard.has_grab(grab.previous_serial().unwrap_or(serial)))
                {
                    grab.ungrab(PopupUngrabStrategy::All);
                    return;
                }
                keyboard.set_focus(self, grab.current_grab(), serial);
                keyboard.set_grab(self, PopupKeyboardGrab::new(&grab), serial);
            }
            if let Some(pointer) = seat.get_pointer() {
                if pointer.is_grabbed()
                    && !(pointer.has_grab(serial)
                        || pointer.has_grab(grab.previous_serial().unwrap_or(serial)))
                {
                    grab.ungrab(PopupUngrabStrategy::All);
                    return;
                }
                pointer.set_grab(
                    self,
                    PopupPointerGrab::new(&grab),
                    serial,
                    smithay::input::pointer::Focus::Keep,
                );
            }
        }
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        let geo = self.popup_geometry(&PopupKind::Xdg(surface.clone()), &positioner);
        surface.with_pending_state(|state| {
            state.geometry = geo;
            state.positioner = positioner;
        });
        surface.send_repositioned(token);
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
    }

    fn layer_destroyed(&mut self, surface: LayerSurface) {
        if self.drawer_focus.as_ref() == Some(surface.wl_surface()) {
            self.drawer_focus = None;
        }
        {
            let mut map = layer_map_for_output(&self.output);
            let found = map
                .layers()
                .find(|l| l.layer_surface() == &surface)
                .cloned();
            if let Some(layer) = found {
                map.unmap_layer(&layer);
                self.layout_pending = true;
            }
        }
    }
}

impl SeatHandler for NeuzotCompState {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seat_state
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&WlSurface>) {
        let dh = &self.display_handle;
        let client = focused.and_then(|s| dh.get_client(s.id()).ok());
        self.primary_activity.update(false);
        set_data_device_focus(dh, seat, client.clone());
        set_primary_focus(dh, seat, client);
    }

    fn cursor_image(&mut self, _seat: &Seat<Self>, image: CursorImageStatus) {
        self.cursor_status = image;
    }
}

impl SelectionHandler for NeuzotCompState {
    type SelectionUserData = crate::clipboard::SelectionData;

    fn new_selection(
        &mut self,
        ty: SelectionTarget,
        source: Option<SelectionSource>,
        _seat: Seat<Self>,
    ) {
        if matches!(ty, SelectionTarget::Primary) {
            self.primary_activity.update(source.is_some());
            self.primary_activity.owner = source.as_ref().and_then(|s| s.primary_client()).map(|c| c.id());
            self.mirror_selection(ty, source.map(|s| s.mime_types()));
        } else if let Some(source) = source {
            let origin = crate::clipboard::Origin::Wayland;
            self.begin_clipboard_source(origin);
            self.offer_clipboard(origin, source.mime_types());
        } else {
            self.clear_clipboard();
        }
    }

    fn send_selection(
        &mut self,
        ty: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
        _seat: Seat<Self>,
        user_data: &Self::SelectionUserData,
    ) {
        if let crate::clipboard::SelectionData::Saved(offer) = user_data {
            self.clipboard.send(*offer, mime_type, fd);
            return;
        }
        if let Some(xwm) = self.xwm.as_mut() {
            if let Err(err) = xwm.send_selection(ty, mime_type, fd, self.loop_handle.clone()) {
                warn!(
                    ?err,
                    ?ty,
                    "Failed to transfer XWayland selection to Wayland client"
                );
            }
        }
    }
}

impl DataDeviceHandler for NeuzotCompState {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data_device_state
    }
}

impl PrimarySelectionHandler for NeuzotCompState {
    fn primary_selection_state(&self) -> &PrimarySelectionState {
        &self.primary_selection_state
    }
}

pub(crate) const CLIPBOARD_RESTORE_HINT: &str = "application/x-kde-onlyReplaceEmpty";

impl DataControlHandler for NeuzotCompState {
    fn data_control_state(&self) -> &DataControlState {
        &self.data_control_state
    }

    fn accept_clipboard_offer(mime_types: &mut Vec<String>, occupied: bool) -> bool {
        // Explicit copies and history picks can replace any owner. A delayed
        // automatic restore may only fill an empty seat. Never export the hint.
        let count = mime_types.len();
        mime_types.retain(|mime| mime != CLIPBOARD_RESTORE_HINT);
        let automatic = count != mime_types.len();
        !automatic || (!occupied && !mime_types.is_empty())
    }
}

#[test]
fn a_delayed_restore_never_replaces_a_newer_copy() {
    for occupied in [false, true] {
        let mut explicit = vec!["text/plain".to_string()];
        assert!(NeuzotCompState::accept_clipboard_offer(&mut explicit, occupied));
        let mut restore = vec![CLIPBOARD_RESTORE_HINT.to_string(), "text/plain".to_string()];
        assert_eq!(
            NeuzotCompState::accept_clipboard_offer(&mut restore, occupied),
            !occupied
        );
        assert_eq!(restore, explicit);
        let mut empty = vec![CLIPBOARD_RESTORE_HINT.to_string()];
        assert!(!NeuzotCompState::accept_clipboard_offer(&mut empty, occupied));
    }
}

impl ClientDndGrabHandler for NeuzotCompState {}

impl ServerDndGrabHandler for NeuzotCompState {
    fn send(&mut self, _mime_type: String, _fd: OwnedFd, _seat: Seat<Self>) {}
}

impl OutputHandler for NeuzotCompState {}

impl IdleNotifierHandler for NeuzotCompState {
    fn idle_notifier_state(&mut self) -> &mut IdleNotifierState<Self> {
        &mut self.idle_notifier_state
    }
}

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
        self.overview = false;
        self.locked = true;
        self.release_all_pointer_buttons_and_grabs(false);
        self.lock_watchers.revoke();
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

impl DrmSyncobjHandler for NeuzotCompState {
    fn drm_syncobj_state(&mut self) -> Option<&mut DrmSyncobjState> {
        self.drm_syncobj_state.as_mut()
    }
}

impl FractionalScaleHandler for NeuzotCompState {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        let scale = self.output.current_scale().fractional_scale();
        with_states(&surface, |states| {
            with_fractional_scale(states, |fs| {
                fs.set_preferred_scale(scale);
            });
        });
    }
}

impl IdleInhibitHandler for NeuzotCompState {
    fn inhibit(&mut self, surface: WlSurface) {
        if !self.idle_inhibitors.contains(&surface) {
            self.idle_inhibitors.push(surface);
        }
        self.refresh_idle_inhibit();
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        self.idle_inhibitors.retain(|s| *s != surface);
        self.refresh_idle_inhibit();
    }
}

impl XdgActivationHandler for NeuzotCompState {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.xdg_activation_state
    }

    fn request_activation(
        &mut self,
        token: XdgActivationToken,
        token_data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        // GTK can supply a serial even for a self-activation at startup.
        // Honor requests from another client, such as the app launcher.
        let self_activation = token_data.client_id == surface.client().map(|c| c.id());
        if let Some(id) = self
            .find_window_id_by_surface(&surface)
            .filter(|id| !self_activation || !self.is_startup_activation(*id))
        {
            info!(window_id = id, "Activating window via xdg_activation_v1");
            self.focus_by_id(id);
        }
        self.xdg_activation_state.remove_token(&token);
    }
}

impl TabletSeatHandler for NeuzotCompState {}

impl PointerConstraintsHandler for NeuzotCompState {
    fn new_constraint(&mut self, surface: &WlSurface, pointer: &PointerHandle<Self>) {
        if pointer.current_focus().as_ref() == Some(surface) {
            with_pointer_constraint(surface, pointer, |constraint| {
                if let Some(constraint) = constraint {
                    constraint.activate();
                }
            });
        }
    }

    fn cursor_position_hint(
        &mut self,
        surface: &WlSurface,
        pointer: &PointerHandle<Self>,
        location: Point<f64, Logical>,
    ) {
        with_pointer_constraint(surface, pointer, |constraint| {
            if let Some(constraint) = constraint {
                if constraint.is_active() {
                    if let Some(win) = self.find_window_by_surface(surface) {
                        if let Some(geo) = self.space.element_geometry(&win) {
                            self.pointer_location = geo.loc.to_f64() + location;
                        }
                    }
                }
            }
        });
    }
}

impl KeyboardShortcutsInhibitHandler for NeuzotCompState {
    fn keyboard_shortcuts_inhibit_state(&mut self) -> &mut KeyboardShortcutsInhibitState {
        &mut self.keyboard_shortcuts_inhibit_state
    }

    fn new_inhibitor(&mut self, inhibitor: KeyboardShortcutsInhibitor) {
        inhibitor.activate();
        self.active_shortcut_inhibitors.push(inhibitor);
        info!("Activated zwp_keyboard_shortcuts_inhibit_v1 inhibitor");
    }

    fn inhibitor_destroyed(&mut self, inhibitor: KeyboardShortcutsInhibitor) {
        self.active_shortcut_inhibitors
            .retain(|existing| existing.wl_surface() != inhibitor.wl_surface());
    }
}

delegate_compositor!(NeuzotCompState);
delegate_shm!(NeuzotCompState);
delegate_dmabuf!(NeuzotCompState);
delegate_drm_syncobj!(NeuzotCompState);
delegate_viewporter!(NeuzotCompState);
delegate_fractional_scale!(NeuzotCompState);
delegate_presentation!(NeuzotCompState);
delegate_single_pixel_buffer!(NeuzotCompState);
delegate_alpha_modifier!(NeuzotCompState);
delegate_xdg_shell!(NeuzotCompState);
delegate_xdg_decoration!(NeuzotCompState);
delegate_layer_shell!(NeuzotCompState);
delegate_seat!(NeuzotCompState);
delegate_data_device!(NeuzotCompState);
delegate_primary_selection!(NeuzotCompState);
delegate_data_control!(NeuzotCompState);
delegate_output!(NeuzotCompState);
delegate_idle_notify!(NeuzotCompState);
delegate_idle_inhibit!(NeuzotCompState);
delegate_xdg_activation!(NeuzotCompState);
delegate_cursor_shape!(NeuzotCompState);
delegate_pointer_constraints!(NeuzotCompState);
delegate_relative_pointer!(NeuzotCompState);
delegate_keyboard_shortcuts_inhibit!(NeuzotCompState);
delegate_text_input_manager!(NeuzotCompState);
delegate_input_method_manager!(NeuzotCompState);
delegate_virtual_keyboard_manager!(NeuzotCompState);
delegate_session_lock!(NeuzotCompState);
