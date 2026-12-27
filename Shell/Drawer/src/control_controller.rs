//! System tab control actions and background updates.

use crate::AppState;
use crate::services::control_backend::{ControlEvent, ControlRequest};
use crate::state::control_state::ControlSection;
use crate::state::drawer::SurfaceMode;
use crate::ui::ClickAction;
use neuzot_device_controls::media::MediaAction;

impl AppState {
    pub(crate) fn refresh_control(&mut self) {
        self.domain.control.loading = true;
        if self.domain.control.needs_device_probe() {
            self.runtime.control_client.send(ControlRequest::ProbeDevices);
        }
        self.runtime.control_client.send(ControlRequest::RefreshAll);
        self.domain.drawer.dirty = true;
    }

    pub(crate) fn refresh_sidebar(&mut self) {
        // SAFETY: localtime_r writes to caller-owned memory and we check for failure.
        let time = unsafe {
            let now = libc::time(std::ptr::null_mut());
            let mut local = std::mem::MaybeUninit::uninit();
            if libc::localtime_r(&now, local.as_mut_ptr()).is_null() {
                return;
            }
            local.assume_init()
        };
        let clock = format!("{:02}:{:02}", time.tm_hour, time.tm_min);
        let day = match self.domain.theme.ui_config.language {
            crate::config::UiLanguage::Ko => ["일", "월", "화", "수", "목", "금", "토"],
            crate::config::UiLanguage::En => ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"],
        }[time.tm_wday as usize];
        let date = format!("{:02}.{:02} {day}", time.tm_mon + 1, time.tm_mday);
        let changed = self.domain.control.calendar.set_today(
            time.tm_year + 1900, time.tm_mon + 1, time.tm_mday,
        );
        if changed || self.domain.control.sidebar_time != clock || self.domain.control.sidebar_date != date {
            self.domain.control.sidebar_date = date;
            self.domain.control.sidebar_time = clock;
            self.domain.drawer.dirty = true;
        }
        if !self.domain.control.sidebar_pending {
            self.domain.control.sidebar_pending = true;
            self.runtime.control_client.send(ControlRequest::RefreshSidebar);
        }
    }

    pub(crate) fn handle_control_event(&mut self, ev: ControlEvent) {
        match ev {
            ControlEvent::Quota(snapshot) => {
                self.domain.control.quotas = *snapshot;
                if self.domain.ai.dashboard_return.is_some() {
                    self.domain.drawer.dirty = true;
                }
            }
            ControlEvent::Git(token, answer) => {
                let control = &mut self.domain.control;
                if let Some(view) = &mut control.git {
                    self.domain.drawer.dirty |= view.receive(&control.status.git, token, *answer);
                }
            }
            ControlEvent::GitCopied(id, ok) => {
                if let Some(view) = &mut self.domain.control.git {
                    self.domain.drawer.dirty |= view.copied(id, ok);
                }
            }
            ControlEvent::Activity(epoch, feed) => {
                if self.domain.ai.dashboard_return.is_some()
                    && !self.domain.drawer.compact
                    && self.domain.drawer.surface_mode == SurfaceMode::Drawer
                    && self.domain.control.update_activity(epoch, feed)
                {
                    self.domain.drawer.dirty = true;
                }
            }
            ControlEvent::Metrics(report) => {
                if self.domain.ai.dashboard_return.is_some()
                    && report.query.week == self.domain.control.dashboard_week
                    && self.domain.drawer.surface_mode == SurfaceMode::Drawer
                {
                    let c = &mut self.domain.control;
                    if c.report.as_ref().map(|r| r.analytics.read_at) != Some(report.analytics.read_at) {
                        c.dashboard_bucket = None;
                    }
                    c.report = Some(report);
                    self.domain.drawer.dirty = true;
                }
            }
            ControlEvent::Sidebar(notes, media, status) => {
                self.domain.control.sidebar_pending = false;
                if let Some(view) = &mut self.domain.control.git {
                    view.refresh(&self.domain.control.status.git, &status.git);
                }
                let snap = &mut self.domain.control.snapshot;
                if (self.domain.drawer.sidebar_open || self.domain.ai.dashboard_return.is_some()) && self.domain.drawer.surface_mode == SurfaceMode::Drawer
                    && (notes != snap.notifications || media != snap.media || self.domain.control.status != *status) {
                    snap.media = media;
                    self.domain.control.update_notifications(notes);
                    self.domain.control.status = *status;
                    self.domain.drawer.dirty = true;
                }
            }
            ControlEvent::Snapshot(snap) => {
                self.domain.control.update_snapshot(*snap);
                if self.domain.control_active() || self.domain.drawer.sidebar_open {
                    self.domain.drawer.dirty = true;
                }
            }
            ControlEvent::InitialDevices(devices) => {
                if self.domain.control.seed_devices(devices) && self.domain.control_active() {
                    self.domain.drawer.dirty = true;
                }
            }
            ControlEvent::Audio(sinks, sources) => {
                if self.domain.control.seed_audio(sinks, sources) && self.domain.control_active() {
                    self.domain.drawer.dirty = true;
                }
            }
            ControlEvent::Feedback { message, refresh } => {
                self.domain.control.set_flash(message);
                if refresh {
                    self.runtime.control_client.send(ControlRequest::RefreshAll);
                }
                if self.domain.control_active() {
                    self.domain.drawer.dirty = true;
                }
            }
        }
    }

    pub(crate) fn handle_control_click(&mut self, act: ClickAction) {
        if let ClickAction::ControlAudioVol(id, _) | ClickAction::ControlAudioMute(id) = act
            && self.domain.control.selected_audio_node().is_none_or(|node| node.id != id)
        {
            return;
        }
        match act {
            ClickAction::ControlRefresh => self.refresh_control(),
            ClickAction::ControlSelectSection(idx) => {
                self.domain
                    .control
                    .set_section(ControlSection::from_index(idx));
                self.domain.drawer.dirty = true;
            }
            ClickAction::ControlActivateItem(idx) => {
                self.domain.control.selected = idx;
                self.domain.drawer.dirty = true;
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
                    .send(ControlRequest::MediaCommand(MediaAction::Previous));
            }
            ClickAction::ControlMediaPlayPause => {
                self.runtime
                    .control_client
                    .send(ControlRequest::MediaCommand(MediaAction::PlayPause));
            }
            ClickAction::ControlMediaNext => {
                self.runtime
                    .control_client
                    .send(ControlRequest::MediaCommand(MediaAction::Next));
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
                if let Some(out) = self.domain.control.snapshot.displays.first()
                    && let Some(mode) = out.modes.get(self.domain.control.selected)
                {
                    self.runtime
                        .control_client
                        .send(ControlRequest::SetDisplayMode {
                            output: out.name.clone(),
                            mode_arg: mode.wlr_arg(),
                        });
                }
            }
            ControlSection::Network => {}
            ControlSection::Notifications => {
                let key = self.domain.control.notification_key(self.domain.control.selected);
                let action = ClickAction::ControlNotification(key);
                if self.domain.drawer.hitboxes.iter().any(|hit| hit.action == action) {
                    self.dispatch(crate::app::AppCommand::Click(action));
                }
            }
        }
    }

    pub(crate) fn handle_control_key(&mut self, key: u32) {
        let shift = self.runtime.wl.shift_down;
        match key {
            1 => self.dispatch(crate::app::AppCommand::ControlClose),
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
                self.domain
                    .control
                    .set_section(ControlSection::Notifications);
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
            12 | 13 if self.domain.control.section == ControlSection::Display => {
                let action = if key == 12 {
                    ClickAction::ControlBrightnessDown
                } else {
                    ClickAction::ControlBrightnessUp
                };
                self.dispatch(crate::app::AppCommand::Click(action));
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
                if self.domain.control.section == ControlSection::Audio
                    && let Some(node) = self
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
            19 => {
                // R -> refresh all
                self.refresh_control();
                self.domain.control.set_flash(self.domain.theme.ui_config.language.pick("새로고침 중…", "Refreshing..."));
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
