use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub type AppId = String;

#[derive(Debug, Clone, Default)]
pub struct AppEntry {
    pub id: AppId,
    #[allow(dead_code)]
    pub desktop_file: PathBuf,
    #[allow(dead_code)]
    pub source_root: PathBuf,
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrecencyEntry {
    pub count: u32,
    pub last_used: u64,
}
