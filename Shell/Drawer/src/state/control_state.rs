//! Pure domain state for the Neuzot 0S Unified Control Center.

use std::time::{Duration, Instant};

use crate::services::agent_metrics::{Metric, Report, activity::{Feed, Task}};
use std::sync::Arc;
use crate::services::control_backend::{ControlSnapshot, NotificationItem};
use neuzot_proto::desktop::{AudioNode, Devices};

use super::{TabId, kbd_state::SystemSubTab};

#[derive(Clone, Copy)]
pub struct ReturnTo {
    pub tab: TabId,
    pub sub: SystemSubTab,
    pub compact: bool,
    pub focused: bool,
    pub closed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlSection {
    Audio = 0,
    Network = 1,
    Bluetooth = 2,
    Display = 3,
    Notifications = 4,
}

impl ControlSection {
    pub const ALL: [ControlSection; 5] = [
        ControlSection::Audio,
        ControlSection::Network,
        ControlSection::Bluetooth,
        ControlSection::Display,
        ControlSection::Notifications,
    ];

    pub fn from_index(idx: usize) -> Self {
        match idx % 5 {
            0 => Self::Audio,
            1 => Self::Network,
            2 => Self::Bluetooth,
            3 => Self::Display,
            _ => Self::Notifications,
        }
    }

    pub fn label(self, lang: crate::config::UiLanguage) -> &'static str {
        match self {
            Self::Audio => lang.pick("오디오", "Audio"),
            Self::Network => lang.pick("네트워크", "Network"),
            Self::Bluetooth => lang.pick("블루투스", "Bluetooth"),
            Self::Display => lang.pick("디스플레이", "Display"),
            Self::Notifications => lang.pick("알림", "Alerts"),
        }
    }

    pub fn next(self) -> Self {
        Self::from_index(self as usize + 1)
    }

    pub fn prev(self) -> Self {
        Self::from_index(self as usize + 4)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SidebarPage {
    #[default]
    Alerts,
    Calendar,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DashboardPage {
    #[default]
    Overview,
    Usage,
    Quotas(Option<usize>),
    Billing,
    Outcomes,
    Local,
    Chart(Metric),
    Limits,
    Status,
    Activity,
}

impl DashboardPage {
    pub const MAIN: [Self; 5] = [
        Self::Overview,
        Self::Usage,
        Self::Quotas(None),
        Self::Billing,
        Self::Outcomes,
    ];

    pub fn section(self) -> Self {
        match self {
            Self::Quotas(_) | Self::Limits => Self::Quotas(None),
            Self::Chart(Metric::Cost) => Self::Billing,
            Self::Chart(Metric::Runs | Metric::Hours) | Self::Activity => Self::Outcomes,
            Self::Chart(_) | Self::Local => Self::Usage,
            Self::Status => Self::Overview,
            _ => self,
        }
    }

    pub fn step(self, forward: bool) -> Self {
        if matches!(self, Self::Local | Self::Chart(_)) {
            let count = Metric::ALL.len() + 1;
            let index = if let Self::Chart(m) = self { m as usize + 1 } else { 0 };
            return match (index + if forward { 1 } else { count - 1 }) % count {
                0 => Self::Local,
                n => Self::Chart(Metric::ALL[n - 1]),
            };
        }
        let index = Self::MAIN.iter().position(|p| *p == self.section()).unwrap_or(0);
        let count = Self::MAIN.len();
        Self::MAIN[(index + if forward { 1 } else { count - 1 }) % count]
    }

}

/// Notification IDs can be reused across replacements and daemon restarts.
/// Only dispatch clicks against the exact list that produced their hitboxes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotificationKey {
    pub index: usize,
    revision: u64,
}

#[derive(Default)]
pub struct ActivityView {
    pub epoch: u64,
    pub feed: Option<Arc<Feed>>,
    pub detail: Option<Arc<Task>>,
}

impl ActivityView {
    pub fn clear(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.feed = None;
        self.detail = None;
    }

    pub fn tasks(&self) -> &[Arc<Task>] {
        self.feed.as_ref().map_or(&[], |feed| feed.tasks.as_slice())
    }

    pub fn find(&self, id: u64) -> Option<&Arc<Task>> {
        self.tasks().iter().find(|task| task.id == id)
    }
}

pub struct ControlState {
    notification_revision: u64,
    has_shared_devices: bool,
    pub return_to: Option<ReturnTo>,
    pub visible: bool,
    pub sidebar_page: SidebarPage,
    pub calendar: super::calendar::Calendar,
    pub sidebar_time: String,
    pub sidebar_date: String,
    pub sidebar_pending: bool,
    pub status: crate::services::sidebar_status::Status,
    pub git: Option<super::git_files::GitView>,
    pub report: Option<Box<Report>>,
    pub quotas: crate::services::quota::Snapshot,
    pub dashboard_page: DashboardPage,
    pub dashboard_week: bool,
    pub dashboard_bucket: Option<usize>,
    pub dashboard_offset: usize,
    pub activity: ActivityView,
    pub section: ControlSection,
    pub devices: Devices,
    pub snapshot: ControlSnapshot,
    pub selected: usize,
    pub loading: bool,
    pub status_flash: Option<(String, Instant)>,
}

impl Default for ControlState {
    fn default() -> Self {
        Self::new()
    }
}

impl ControlState {
    pub fn new() -> Self {
        Self {
            notification_revision: 0,
            has_shared_devices: false,
            return_to: None,
            visible: false,
            sidebar_page: SidebarPage::default(),
            calendar: Default::default(),
            sidebar_time: String::new(),
            sidebar_date: String::new(),
            sidebar_pending: false,
            status: Default::default(),
            git: None,
            report: None,
            quotas: Default::default(),
            dashboard_page: DashboardPage::default(),
            dashboard_week: false,
            dashboard_bucket: None,
            dashboard_offset: 0,
            activity: ActivityView::default(),
            section: ControlSection::Audio,
            devices: Devices::default(),
            snapshot: ControlSnapshot::default(),
            selected: 0,
            loading: false,
            status_flash: None,
        }
    }

    pub fn update_activity(&mut self, epoch: u64, feed: Arc<Feed>) -> bool {
        let view = &mut self.activity;
        if self.dashboard_page != DashboardPage::Activity || view.epoch != epoch {
            return false;
        }
        // A refresh may reorder the list. Keep reading the same task, including
        // when the source rotates or temporarily fails during an active write.
        if let Some(task) = &view.detail {
            if let Some(updated) = feed.tasks.iter().find(|t| t.id == task.id) {
                view.detail = Some(updated.clone());
            }
        } else if self.dashboard_offset > 0 {
            let old = view.tasks().get(self.dashboard_offset);
            self.dashboard_offset = old.and_then(|task| feed.tasks.iter().position(|t| t.id == task.id))
                .unwrap_or_else(|| self.dashboard_offset.min(feed.tasks.len().saturating_sub(1)));
        }
        view.feed = Some(feed);
        true
    }

    pub fn notification_key(&self, index: usize) -> NotificationKey {
        NotificationKey { index, revision: self.notification_revision }
    }

    pub fn notification(&self, key: NotificationKey) -> Option<&NotificationItem> {
        if key.revision != self.notification_revision { return None; }
        self.snapshot.notifications.get(key.index)
    }

    pub fn update_notifications(&mut self, notes: Vec<NotificationItem>) {
        self.track_notifications(&notes);
        self.snapshot.notifications = notes;
    }

    pub fn update_snapshot(&mut self, snapshot: ControlSnapshot) {
        self.track_notifications(&snapshot.notifications);
        self.snapshot = snapshot;
        self.loading = false;
        self.clamp_selection();
    }

    pub fn observe_devices(&mut self, devices: Devices) -> bool {
        self.has_shared_devices = true;
        self.replace_devices(devices)
    }

    pub fn needs_device_probe(&self) -> bool {
        !self.has_shared_devices
    }

    // Local reads bootstrap the panel without the Store. Once subscribed, only
    // shared values may replace it, even when a local read finishes later.
    pub fn seed_devices(&mut self, devices: Devices) -> bool {
        self.needs_device_probe() && self.replace_devices(devices)
    }

    pub fn seed_audio(&mut self, sinks: Vec<AudioNode>, sources: Vec<AudioNode>) -> bool {
        self.seed_devices(Devices { sinks, sources, brightness: self.devices.brightness })
    }

    fn replace_devices(&mut self, devices: Devices) -> bool {
        if self.devices == devices {
            return false;
        }
        if self.section == ControlSection::Audio {
            let previous = self.selected_audio_node();
            let following_default = self.selected < self.devices.sinks.len()
                && previous.is_some_and(|node| node.is_default);
            self.selected = previous
                .filter(|_| !following_default)
                .and_then(|old| devices.sinks.iter().chain(&devices.sources).position(|node| node.id == old.id))
                .or_else(|| devices.sinks.iter().position(|node| node.is_default))
                .unwrap_or(0);
        }
        self.devices = devices;
        true
    }

    fn track_notifications(&mut self, notes: &[NotificationItem]) {
        if self.snapshot.notifications == notes { return; }
        if self.visible && self.section == ControlSection::Notifications {
            self.selected = self.snapshot.notifications.get(self.selected)
                .and_then(|current| notes.iter().position(|item| item == current))
                .unwrap_or(0);
        }
        self.notification_revision = self.notification_revision.wrapping_add(1);
    }

    pub fn set_section(&mut self, section: ControlSection) {
        self.section = section;
        self.selected = if section == ControlSection::Audio {
            self.devices.sinks.iter().position(|node| node.is_default).unwrap_or(0)
        } else {
            0
        };
    }

    pub fn set_flash(&mut self, msg: impl Into<String>) {
        self.status_flash = Some((msg.into(), Instant::now() + Duration::from_secs(3)));
    }

    pub fn active_flash(&self) -> Option<&str> {
        let (msg, until) = self.status_flash.as_ref()?;
        if Instant::now() <= *until {
            Some(msg.as_str())
        } else {
            None
        }
    }

    pub fn default_sink(&self) -> Option<&AudioNode> {
        self.devices
            .sinks
            .iter()
            .find(|s| s.is_default)
            .or_else(|| self.devices.sinks.first())
    }

    pub fn item_label(&self, i: usize, lang: crate::config::UiLanguage) -> Option<String> {
        let snap = &self.snapshot;
        let mark = |active: bool| if active { "✓ " } else { "" };
        Some(match self.section {
            ControlSection::Audio => {
                let (node, kind) = if i < self.devices.sinks.len() {
                    (&self.devices.sinks[i], lang.pick("출력", "Output"))
                } else {
                    (
                        self.devices.sources.get(i - self.devices.sinks.len())?,
                        lang.pick("입력", "Input"),
                    )
                };
                format!("{}{kind} · {}", mark(node.is_default), node.name)
            }
            ControlSection::Bluetooth => {
                let dev = snap.bluetooth.devices.get(i)?;
                format!("{}{}", mark(dev.connected), dev.name)
            }
            ControlSection::Display => {
                let mode = snap.displays.first()?.modes.get(i)?;
                format!("{}{}", mark(mode.current), mode.label())
            }
            _ => return None,
        })
    }

    pub fn item_count(&self) -> usize {
        match self.section {
            ControlSection::Audio => self.devices.sinks.len() + self.devices.sources.len(),
            ControlSection::Network => self.snapshot.net_devices.len(),
            ControlSection::Bluetooth => self.snapshot.bluetooth.devices.len(),
            ControlSection::Display => self
                .snapshot
                .displays
                .first()
                .map(|d| d.modes.len().min(8))
                .unwrap_or(0),
            ControlSection::Notifications => self.snapshot.notifications.len(),
        }
    }

    pub fn clamp_selection(&mut self) {
        let count = self.item_count();
        if count == 0 {
            self.selected = 0;
        } else if self.selected >= count {
            self.selected = count - 1;
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        let count = self.item_count();
        if count == 0 {
            self.selected = 0;
            return;
        }
        self.selected = (self.selected as isize + delta).rem_euclid(count as isize) as usize;
    }

    /// Returns the currently selected AudioNode (sink or source) if in Audio section.
    pub fn selected_audio_node(&self) -> Option<&AudioNode> {
        if self.section != ControlSection::Audio {
            return None;
        }
        if self.selected < self.devices.sinks.len() {
            self.devices.sinks.get(self.selected)
        } else {
            self.devices
                .sources
                .get(self.selected - self.devices.sinks.len())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sink(id: u32, is_default: bool) -> AudioNode {
        AudioNode { id, name: format!("Sink {id}"), volume: Some(0.), muted: false, is_default }
    }

    #[test]
    fn shared_devices_survive_late_probes_and_control_refresh() {
        let mut state = ControlState::new();
        let local = Devices { sinks: vec![sink(1, true)], ..Default::default() };
        assert!(state.seed_devices(local.clone()));
        let shared = Devices { brightness: Some(0), sinks: vec![sink(2, true)], ..Default::default() };
        assert!(state.observe_devices(shared.clone()));
        assert!(!state.seed_audio(local.sinks.clone(), Vec::new()));
        assert!(!state.observe_devices(shared.clone()));
        assert!(!state.seed_devices(local));
        state.update_snapshot(ControlSnapshot::default());
        assert_eq!(state.devices, shared);
        assert!(state.observe_devices(Devices::default()));
        assert!(state.selected_audio_node().is_none());
        assert_eq!(state.devices.brightness, None);
    }

    #[test]
    fn an_empty_initial_observation_rejects_a_late_probe() {
        let mut state = ControlState::new();
        assert!(!state.observe_devices(Devices::default()));
        assert!(!state.seed_devices(Devices { brightness: Some(80), ..Default::default() }));
        assert_eq!(state.devices.brightness, None);
    }

    #[test]
    fn a_change_to_the_default_output_follows_the_hardware_shortcut_target() {
        let mut state = ControlState::new();
        for default in [1u32, 2] {
            state.observe_devices(Devices {
                sinks: vec![sink(1, default == 1), sink(2, default == 2)],
                ..Default::default()
            });
            assert_eq!(state.selected_audio_node().unwrap().id, default);
        }
    }

    #[test]
    fn selected_output_survives_reordering_and_audio_confirmation_keeps_brightness() {
        let mut state = ControlState::new();
        state.seed_devices(Devices {
            sinks: vec![sink(1, false), sink(2, true)],
            brightness: Some(70),
            ..Default::default()
        });
        assert_eq!(state.selected_audio_node().unwrap().id, 2);
        state.move_selection(-1);
        state.seed_audio(vec![sink(2, true), sink(1, false)], Vec::new());
        assert_eq!(state.selected_audio_node().unwrap().id, 1);
        assert_eq!(state.devices.brightness, Some(70));
        state.seed_audio(vec![sink(2, true)], Vec::new());
        assert_eq!(state.selected_audio_node().unwrap().id, 2);
    }
}
