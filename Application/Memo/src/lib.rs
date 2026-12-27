//! Memo view settings are shared by all notes. Note contents live separately.
use neuzot_config::{paths, update_json};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

const PREFS_FILE: &str = "Application/Memo/memo.json";
const LEGACY_FILE: &str = "memo.json";

fn source_path() -> PathBuf {
    paths::personal_source(PREFS_FILE, LEGACY_FILE)
}

pub fn directory() -> PathBuf {
    std::env::var_os("NEUZOT_MEMO_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| paths::data_home().join("neuzot-memo"))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Edit,
    Preview,
}

impl Mode {
    pub fn next(self) -> Self {
        match self {
            Self::Edit => Self::Preview,
            Self::Preview => Self::Edit,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Preferences {
    pub mode: Mode,
    pub always_show_markers: bool,
    pub toolbar: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            mode: Mode::default(),
            always_show_markers: false,
            toolbar: true,
        }
    }
}

fn read_document(path: &Path) -> io::Result<Value> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| ErrorKind::InvalidData.into()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e),
    }
}

impl Preferences {
    fn parse(raw: &Value) -> io::Result<Self> {
        if !raw.is_object() {
            return Err(ErrorKind::InvalidData.into());
        }
        serde_json::from_value(raw.clone()).map_err(|_| ErrorKind::InvalidData.into())
    }

    pub fn load() -> io::Result<Self> {
        Self::parse(&read_document(&source_path())?)
    }

    /// Re-read under the destination lock. Import the old file only on first
    /// save and preserve unrelated edits and extension fields in either file.
    pub fn save_changes(self, before: Self) -> io::Result<()> {
        if self == before {
            return Ok(());
        }
        let target = paths::user_file(PREFS_FILE);
        update_json(target.clone(), |raw| {
            if !target.try_exists()? {
                *raw = read_document(&paths::config_path(LEGACY_FILE))?;
            }
            Self::parse(raw)?;
            let previous = serde_json::to_value(before)?;
            let updated = serde_json::to_value(self)?;
            for (key, value) in updated.as_object().ok_or(ErrorKind::InvalidData)? {
                if previous[key] != *value {
                    raw[key] = value.clone();
                }
            }
            Ok(())
        })
    }
}

/// Only expose typed view preferences, never notes or unknown user fields.
pub fn settings_cli(args: &[String]) -> io::Result<()> {
    let source = source_path();
    let key = match args {
        [flag] if flag == "--path" => {
            println!("{}", source.display());
            return Ok(());
        }
        [flag] if flag == "--list" => None,
        [flag, key] if flag == "--get" => Some(key.as_str()),
        _ => return Err(io::Error::other("usage: --path | --list | --get KEY")),
    };
    let raw = read_document(&source)?;
    let current = serde_json::to_value(Preferences::parse(&raw)?)?;
    let defaults = json!(Preferences::default());
    let user_path = paths::user_file(PREFS_FILE);
    let fields = current.as_object().ok_or(ErrorKind::InvalidData)?;
    if key.is_some_and(|k| !fields.contains_key(k)) {
        return Err(io::Error::other("unknown memo setting (see --list)"));
    }
    for (name, value) in fields {
        if key.is_none_or(|k| k == name) {
            let origin = if raw.get(name).is_some() {
                source.to_string_lossy()
            } else {
                "default".into()
            };
            let row = json!({
                "key": name, "value": value, "default": defaults[name],
                "source": origin, "user_path": user_path,
            });
            println!("{row}");
        }
    }
    Ok(())
}
