//! Event-loop controller for `SurfaceMode::ControlCenter`.

use smithay_client_toolkit::shell::{
    WaylandSurface,
    wlr_layer::{Anchor, KeyboardInteractivity, Layer},
};

use crate::AppState;
use crate::services::control_backend::{ControlEvent, ControlRequest};
use crate::state::control_state::{CONTROL_HEIGHT, CONTROL_WIDTH, ControlSection};
use crate::state::drawer::SurfaceMode;
use crate::ui::ClickAction;

impl AppState {
    pub(crate) fn open_control_center(&mut self, section: Option<ControlSection>) {
        if let Some(sec) = section {
            self.domain.control.set_section(sec);
        }
        if self.domain.drawer.surface_mode == SurfaceMode::ControlCenter {
            self.runtime.control_client.send(ControlRequest::RefreshAll);
            self.domain.drawer.dirty = true;
            return;
        }
        if self.domain.drawer.surface_mode != SurfaceMode::None {
            self.close_drawer();
        }

        self.domain.control.loading = true;
        self.runtime.control_client.send(ControlRequest::RefreshAll);

        let surface = self
            .runtime
            .wl
            .compositor_state
            .create_surface(&self.runtime.wl.qh);
        let layer_surface = self.runtime.wl.layer_shell.create_layer_surface(
            &self.runtime.wl.qh,
            surface,
            Layer::Overlay,
            Some("neuzot-control-center"),
            None,
        );
        let ui = (self.domain.drawer.font_size / 13.0).clamp(1.0, 1.65);
        layer_surface.set_anchor(Anchor::empty());
        layer_surface.set_size(
            (CONTROL_WIDTH as f32 * ui).round() as u32,
            (CONTROL_HEIGHT as f32 * ui).round() as u32,
        );
        layer_surface.set_exclusive_zone(-1);
        layer_surface.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer_surface.commit();

        self.runtime.wl.layer_surface = Some(layer_surface);
        self.domain.drawer.configured = false;
        self.domain.drawer.surface_mode = SurfaceMode::ControlCenter;
        self.domain.drawer.drawer_focused = true;
        self.domain.drawer.dirty = true;
    }

    pub(crate) fn handle_control_event(&mut self, ev: ControlEvent) {
        match ev {
            ControlEvent::Snapshot(snap) => {
                self.domain.control.snapshot = snap;
                self.domain.control.loading = false;
                self.domain.control.clamp_selection();
                if self.domain.drawer.surface_mode == SurfaceMode::ControlCenter {
                    self.domain.drawer.dirty = true;
                }
            }
            ControlEvent::Feedback { message, refresh } => {
                self.domain.control.set_flash(message);
                if refresh {
                    self.runtime.control_client.send(ControlRequest::RefreshAll);
                }
                if self.domain.drawer.surface_mode == SurfaceMode::ControlCenter {
                    self.domain.drawer.dirty = true;
                }
            }
        }
    }

    pub(crate) fn handle_control_click(&mut self, act: ClickAction) {
        match act {
            ClickAction::ControlSelectSection(idx) => {
                self.domain
                    .control
                    .set_section(ControlSection::from_index(idx));
                self.domain.drawer.dirty = true;
            }
            ClickAction::ControlActivateItem(idx) => {
                self.domain.control.selected = idx;
                self.activate_control_selected();
            }
            ClickAction::ControlAudioVol(id, delta_pct) => {
                self.runtime
                    .control_client
                    .send(ControlRequest::AdjustAudioVolume { id, delta_pct });
            }
            ClickAction::ControlAudioMute(id) => {
                self.runtime
                    .control_client
                    .send(ControlRequest::ToggleAudioMute(id));
            }
            ClickAction::ControlToggleWifi => {
                if let Some(en) = self.domain.control.snapshot.wifi_enabled {
                    self.runtime
                        .control_client
                        .send(ControlRequest::ToggleWifiRadio(!en));
                }
            }
            ClickAction::ControlToggleBtPower => {
                let powered = self.domain.control.snapshot.bluetooth.powered;
                self.runtime
                    .control_client
                    .send(ControlRequest::ToggleBtPower(!powered));
            }
            ClickAction::ControlToggleDnd => {
                let dnd = self.domain.control.snapshot.dnd_enabled;
                self.runtime
                    .control_client
                    .send(ControlRequest::ToggleDnd(!dnd));
            }
            ClickAction::ControlClearNotifications => {
                self.runtime
                    .control_client
                    .send(ControlRequest::ClearNotifications);
            }
            ClickAction::ControlMediaPrev => {
                self.runtime
                    .control_client
                    .send(ControlRequest::MediaCommand("previous".into()));
            }
            ClickAction::ControlMediaPlayPause => {
                self.runtime
                    .control_client
                    .send(ControlRequest::MediaCommand("play-pause".into()));
            }
            ClickAction::ControlMediaNext => {
                self.runtime
                    .control_client
                    .send(ControlRequest::MediaCommand("next".into()));
            }
            _ => {}
        }
    }

    fn activate_control_selected(&mut self) {
        match self.domain.control.section {
            ControlSection::Audio => {
                if let Some(node) = self.domain.control.selected_audio_node().cloned() {
                    self.runtime
                        .control_client
                        .send(ControlRequest::SetDefaultAudio(node.id));
                }
            }
            ControlSection::Bluetooth => {
                if let Some(dev) = self
                    .domain
                    .control
                    .snapshot
                    .bluetooth
                    .devices
                    .get(self.domain.control.selected)
                    .cloned()
                {
                    self.runtime
                        .control_client
                        .send(ControlRequest::ToggleBtDevice {
                            mac: dev.mac,
                            connect: !dev.connected,
                        });
                }
            }
            ControlSection::Display => {
                if let Some(out) = self.domain.control.snapshot.displays.first() {
                    if let Some(mode) = out.modes.get(self.domain.control.selected) {
                        self.runtime
                            .control_client
                            .send(ControlRequest::SetDisplayMode {
                                output: out.name.clone(),
                                mode_arg: mode.wlr_arg(),
                            });
                    }
                }
            }
            ControlSection::Network => {}
            ControlSection::Notifications => {
                let dnd = self.domain.control.snapshot.dnd_enabled;
                self.runtime
                    .control_client
                    .send(ControlRequest::ToggleDnd(!dnd));
            }
        }
    }

    pub(crate) fn handle_control_key(&mut self, key: u32) {
        let shift = self.runtime.wl.shift_down;
        match key {
            1 => self.close_drawer(), // Esc
            2 => {
                self.domain.control.set_section(ControlSection::Audio);
                self.domain.drawer.dirty = true;
            }
            3 => {
                self.domain.control.set_section(ControlSection::Network);
                self.domain.drawer.dirty = true;
            }
            4 => {
                self.domain.control.set_section(ControlSection::Bluetooth);
                self.domain.drawer.dirty = true;
            }
            5 => {
                self.domain.control.set_section(ControlSection::Display);
                self.domain.drawer.dirty = true;
            }
            6 => {
                self.domain.control.set_section(ControlSection::Notifications);
                self.domain.drawer.dirty = true;
            }
            15 => {
                // Tab / Shift+Tab cycles sections
                let next = if shift {
                    self.domain.control.section.prev()
                } else {
                    self.domain.control.section.next()
                };
                self.domain.control.set_section(next);
                self.domain.drawer.dirty = true;
            }
            103 => {
                // Up
                self.domain.control.move_selection(-1);
                self.domain.drawer.dirty = true;
            }
            108 => {
                // Down
                self.domain.control.move_selection(1);
                self.domain.drawer.dirty = true;
            }
            105 | 12 => {
                // Left or '-' -> volume down in Audio, else prev section
                if self.domain.control.section == ControlSection::Audio {
                    if let Some(node) = self
                        .domain
                        .control
                        .selected_audio_node()
                        .or_else(|| self.domain.control.default_sink())
                    {
                        self.runtime
                            .control_client
                            .send(ControlRequest::AdjustAudioVolume {
                                id: node.id,
                                delta_pct: -5,
                            });
                    }
                } else {
                    let prev = self.domain.control.section.prev();
                    self.domain.control.set_section(prev);
                    self.domain.drawer.dirty = true;
                }
            }
            106 | 13 => {
                // Right or '=' -> volume up in Audio, else next section
                if self.domain.control.section == ControlSection::Audio {
                    if let Some(node) = self
                        .domain
                        .control
                        .selected_audio_node()
                        .or_else(|| self.domain.control.default_sink())
                    {
                        self.runtime
                            .control_client
                            .send(ControlRequest::AdjustAudioVolume {
                                id: node.id,
                                delta_pct: 5,
                            });
                    }
                } else {
                    let next = self.domain.control.section.next();
                    self.domain.control.set_section(next);
                    self.domain.drawer.dirty = true;
                }
            }
            50 => {
                // M -> mute toggle in Audio
                if self.domain.control.section == ControlSection::Audio {
                    if let Some(node) = self
                        .domain
                        .control
                        .selected_audio_node()
                        .or_else(|| self.domain.control.default_sink())
                    {
                        self.runtime
                            .control_client
                            .send(ControlRequest::ToggleAudioMute(node.id));
                    }
                }
            }
            19 => {
                // R -> refresh all
                self.runtime.control_client.send(ControlRequest::RefreshAll);
                self.domain.control.set_flash("Refreshing...");
                self.domain.drawer.dirty = true;
            }
            28 | 96 => {
                // Enter
                self.activate_control_selected();
            }
            _ => {}
        }
    }
}
