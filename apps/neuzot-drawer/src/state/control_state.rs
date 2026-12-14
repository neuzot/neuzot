//! Pure domain state for the Neuzot 0S Unified Control Center.

use std::time::{Duration, Instant};

use crate::services::control_backend::{AudioNode, ControlSnapshot};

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

pub struct ControlState {
    pub return_to: Option<ReturnTo>,
    pub visible: bool,
    pub sidebar_time: String,
    pub sidebar_date: String,
    pub sidebar_pending: bool,
    pub status: crate::services::sidebar_status::Status,
    pub section: ControlSection,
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
            return_to: None,
            visible: false,
            sidebar_time: String::new(),
            sidebar_date: String::new(),
            sidebar_pending: false,
            status: Default::default(),
            section: ControlSection::Audio,
            snapshot: ControlSnapshot::default(),
            selected: 0,
            loading: false,
            status_flash: None,
        }
    }

    pub fn set_section(&mut self, section: ControlSection) {
        self.section = section;
        self.selected = 0;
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
        self.snapshot
            .sinks
            .iter()
            .find(|s| s.is_default)
            .or_else(|| self.snapshot.sinks.first())
    }

    pub fn item_label(&self, i: usize, lang: crate::config::UiLanguage) -> Option<String> {
        let snap = &self.snapshot;
        let mark = |active: bool| if active { "✓ " } else { "" };
        Some(match self.section {
            ControlSection::Audio => {
                let (node, kind) = if i < snap.sinks.len() {
                    (&snap.sinks[i], lang.pick("출력", "Output"))
                } else {
                    (
                        snap.sources.get(i - snap.sinks.len())?,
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
            ControlSection::Audio => self.snapshot.sinks.len() + self.snapshot.sources.len(),
            ControlSection::Network => self.snapshot.net_devices.len(),
            ControlSection::Bluetooth => self.snapshot.bluetooth.devices.len(),
            ControlSection::Display => self
                .snapshot
                .displays
                .first()
                .map(|d| d.modes.len().min(8))
                .unwrap_or(0),
            ControlSection::Notifications => self.snapshot.notifications.len().min(12),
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
        if self.selected < self.snapshot.sinks.len() {
            self.snapshot.sinks.get(self.selected)
        } else {
            self.snapshot
                .sources
                .get(self.selected - self.snapshot.sinks.len())
        }
    }
}
