//! Explorer owns the apps section. The caller locks and commits the enclosing document.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[derive(Default)]
pub enum AppsViewModeConfig {
    #[default]
    List,
    Grid,
    Files,
}

impl AppsViewModeConfig {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Grid => "grid",
            Self::Files => "files",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppsConfig {
    pub view_mode: AppsViewModeConfig,
    pub show_search: bool,
    pub show_hidden: bool,
    pub preview: bool,
}

impl Default for AppsConfig {
    fn default() -> Self {
        Self {
            view_mode: AppsViewModeConfig::List,
            show_search: true,
            show_hidden: false,
            preview: false,
        }
    }
}

/// Each action changes only the field that triggered it. This also leaves
/// unknown extensions and unrelated chat/translation settings untouched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppsChange {
    View(AppsViewModeConfig, AppsViewModeConfig),
    Search(bool),
    Hidden(bool),
    Preview(bool),
}

impl AppsChange {
    /// Read the live section under the caller's lock. Patch only the selected field.
    pub fn apply(self, section: &mut Value) -> io::Result<()> {
        use AppsChange::*;
        let cfg: AppsConfig = serde_json::from_value(section.clone())?;
        let (key, value) = match self {
            View(old, next) if old == cfg.view_mode || next == cfg.view_mode => {
                ("view_mode", serde_json::to_value(next)?)
            }
            View(..) => {
                return Err(io::Error::new(io::ErrorKind::WouldBlock, "view changed elsewhere"));
            }
            Search(v) => ("show_search", Value::Bool(v)),
            Hidden(v) => ("show_hidden", Value::Bool(v)),
            Preview(v) => ("preview", Value::Bool(v)),
        };
        section.as_object_mut().ok_or(io::ErrorKind::InvalidData)?.insert(key.into(), value);
        Ok(())
    }
}
