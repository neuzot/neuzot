//! Pure domain state for the Neuzot 0S Unified Control Center (`SurfaceMode::ControlCenter`).

use std::time::{Duration, Instant};

use crate::services::control_backend::{AudioNode, ControlSnapshot};

pub const CONTROL_WIDTH: u32 = 760;
pub const CONTROL_HEIGHT: u32 = 510;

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

    pub fn label(self) -> &'static str {
        match self {
            Self::Audio => "Audio",
            Self::Network => "Network",
            Self::Bluetooth => "Bluetooth",
            Self::Display => "Display",
            Self::Notifications => "Alerts",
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
