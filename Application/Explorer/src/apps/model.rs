use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub type AppId = String;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppEntry {
    pub id: AppId,
    #[allow(dead_code)]
    pub desktop_file: PathBuf,
    pub name: String,
    pub local_name: String,
    pub generic_name: String,
    pub exec: String,
    pub exec_argv: Vec<String>,
    pub exec_bin: String,
    pub comment: String,
    pub keywords: String,
    pub icon: String,
    pub startup_wm_class: String,
}

impl AppEntry {
    // Notification clicks must never use the desktop-file fallback of the Apps view.
    pub fn notification_launchable(&self) -> bool {
        self.exec_argv.first().is_some_and(|program| !program.is_empty())
    }
}

/// Catalog1's entire wire representation. Keep commands and source paths on the owner.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, zbus::zvariant::Type)]
pub struct AppMetadata {
    pub id: String,
    pub name: String,
    pub local_name: String,
    pub icon: String,
    pub startup_wm_class: String,
    pub exec_bin: String,
    pub launchable: bool,
}

impl From<&AppEntry> for AppMetadata {
    fn from(app: &AppEntry) -> Self {
        Self {
            id: app.id.clone(),
            name: app.name.clone(),
            local_name: app.local_name.clone(),
            icon: app.icon.clone(),
            startup_wm_class: app.startup_wm_class.clone(),
            exec_bin: app.exec_bin.clone(),
            launchable: app.notification_launchable(),
        }
    }
}

#[cfg(feature = "service")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrecencyEntry {
    pub count: u32,
    pub last_used: u64,
}
