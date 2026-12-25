//! Shared shortcut file, key and command validation for the compositor and drawer.
use neuzot_proto::command::{IpcCommand, parse_ipc_command};
use serde_json::Value;
use std::{
    collections::HashSet,
    env, fs, io,
    path::{Path, PathBuf},
};
use xkbcommon::xkb::{self, Keysym};

pub fn config_root() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .filter(|h| !h.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })
}

pub fn keybinds_path() -> Option<PathBuf> {
    config_root().map(|root| root.join("neuzot/keybinds.json"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Modifier {
    Super,
    Ctrl,
    Alt,
    Shift,
}

impl Modifier {
    fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "super" | "logo" | "mod4" | "meta" => Some(Self::Super),
            "ctrl" | "control" => Some(Self::Ctrl),
            "alt" | "mod1" => Some(Self::Alt),
            "shift" => Some(Self::Shift),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Super => "Super",
            Self::Ctrl => "Ctrl",
            Self::Alt => "Alt",
            Self::Shift => "Shift",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyBinding {
    pub mods: Vec<Modifier>,
    pub key: Keysym,
    pub wheel_down: Option<bool>,
    pub action: IpcCommand,
    pub key_name: String,
    pub action_text: String,
    pub category: Option<String>,
    pub desc: Option<String>,
}

fn parse_key_name(name: &str) -> Option<Keysym> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }

    let alias = match trimmed.to_ascii_lowercase().as_str() {
        "enter" | "return" => Some(Keysym::Return),
        "esc" | "escape" => Some(Keysym::Escape),
        "space" => Some(Keysym::space),
        "tab" => Some(Keysym::Tab),
        "backspace" => Some(Keysym::BackSpace),
        "delete" | "del" => Some(Keysym::Delete),
        "left" => Some(Keysym::Left),
        "right" => Some(Keysym::Right),
        "up" => Some(Keysym::Up),
        "down" => Some(Keysym::Down),
        _ => None,
    };
    if alias.is_some() {
        return alias;
    }

    let exact = xkb::keysym_from_name(trimmed, xkb::KEYSYM_NO_FLAGS);
    if exact != Keysym::NoSymbol {
        return Some(exact);
    }

    let ci = xkb::keysym_from_name(trimmed, xkb::KEYSYM_CASE_INSENSITIVE);
    if ci != Keysym::NoSymbol {
        return Some(ci);
    }

    None
}

fn parse_row(item: &Value) -> Result<KeyBinding, &'static str> {
    let mut mods = Vec::new();
    if let Some(raw) = item.get("mods") {
        for entry in raw.as_array().ok_or("invalid modifier list")? {
            let modifier = entry
                .as_str()
                .and_then(Modifier::parse)
                .ok_or("invalid modifier")?;
            if !mods.contains(&modifier) {
                mods.push(modifier);
            }
        }
    }
    let text = |field: &str| {
        item.get(field)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let key_name = item
        .get("key")
        .and_then(Value::as_str)
        .ok_or("missing key")?;
    let (key, wheel_down) = match key_name {
        "WheelUp" => (Keysym::NoSymbol, Some(false)),
        "WheelDown" => (Keysym::NoSymbol, Some(true)),
        name => (parse_key_name(name).ok_or("unknown key")?, None),
    };
    let action_text = text("action").ok_or("missing action")?;
    let action = parse_ipc_command(action_text).map_err(|_| "invalid action")?;
    Ok(KeyBinding {
        mods,
        key,
        wheel_down,
        action,
        key_name: key_name.trim().to_owned(),
        action_text: action_text.to_owned(),
        category: text("category").map(str::to_owned),
        desc: text("desc").map(str::to_owned),
    })
}

/// Invalid rows do not hide valid ones. The first valid assignment wins,
/// regardless of modifier order. Preserve the original order for display.
pub fn parse(raw: &str, mut skipped: impl FnMut(usize, &str)) -> Result<Vec<KeyBinding>, String> {
    let root: Value = serde_json::from_str(raw).map_err(|err| err.to_string())?;
    let rows = root
        .get("bindings")
        .and_then(Value::as_array)
        .ok_or("missing bindings array")?;
    let mut seen = HashSet::new();
    let mut bindings = Vec::new();
    for (idx, row) in rows.iter().enumerate() {
        match parse_row(row) {
            Err(reason) => skipped(idx, reason),
            Ok(binding) => {
                let mut mods = binding.mods.clone();
                mods.sort_unstable();
                if seen.insert((mods, binding.key, binding.wheel_down)) {
                    bindings.push(binding);
                } else {
                    skipped(idx, "duplicate binding");
                }
            }
        }
    }
    Ok(bindings)
}

/// File deletion clears configured bindings. Other errors let the caller
/// retain the previous snapshot across a partial write.
pub fn load(path: &Path, skipped: impl FnMut(usize, &str)) -> io::Result<Vec<KeyBinding>> {
    match fs::read_to_string(path) {
        Ok(raw) => parse(&raw, skipped).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}
