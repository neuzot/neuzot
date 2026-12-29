use std::path::PathBuf;

#[cfg(feature = "service")]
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

#[cfg(feature = "service")]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrecencyEntry {
    pub count: u32,
    pub last_used: u64,
}
