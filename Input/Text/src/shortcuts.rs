//! Shared shortcut file, key and command validation for the compositor and drawer.
use neuzot_config::Roots;
use neuzot_proto::command::{IpcCommand, parse_ipc_command};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    env, fs,
    io::{self, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
use xkbcommon::xkb::{self, Keysym};

const KEYBINDS: &str = "Input/Keyboard/keybinds.json";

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

struct Paths {
    roots: Roots,
    legacy: Option<PathBuf>,
}

fn absent(path: &Path) -> bool {
    path.symlink_metadata()
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

impl Paths {
    fn installed() -> io::Result<Self> {
        Ok(Self {
            roots: Roots::installed()?,
            legacy: config_root().map(|root| root.join("neuzot/keybinds.json")),
        })
    }

    /// An empty or unreadable document still owns the entire binding set.
    /// Only an absent file allows a lower-priority document to take effect.
    fn source(&self) -> Option<PathBuf> {
        std::iter::once(self.roots.user.join(KEYBINDS))
            .chain(self.legacy.clone())
            .chain([self.roots.host.join(KEYBINDS), self.roots.os.join(KEYBINDS)])
            .find(|path| !absent(path))
    }

    fn effective_path(&self) -> PathBuf {
        self.source()
            .unwrap_or_else(|| self.roots.user.join(KEYBINDS))
    }

    fn prepare_edit(&self) -> io::Result<PathBuf> {
        let target = self.roots.user.join(KEYBINDS);
        let parent = target.parent().ok_or(io::ErrorKind::InvalidInput)?;
        if !target.is_absolute() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        // Never hand an editor a link back into another settings layer.
        for dir in parent
            .ancestors()
            .take_while(|p| p.starts_with(&self.roots.user))
        {
            if dir.is_symlink() {
                return Err(io::Error::other(format!("{} is a symlink", dir.display())));
            }
        }
        if !absent(&target) {
            let meta = target.symlink_metadata()?;
            if !meta.is_file() || meta.nlink() != 1 {
                return Err(io::Error::other(format!(
                    "{} is not a private file",
                    target.display()
                )));
            }
            return Ok(target);
        }
        let raw = if let Some(source) = self.source() {
            let raw = read_document(&source)?;
            parse(&raw, |_, _| {}).map_err(|err| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{}: {err}", source.display()),
                )
            })?;
            raw
        } else {
            "{\n  \"bindings\": []\n}\n".to_owned()
        };
        fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        file.write_all(raw.as_bytes())?;
        file.persist_noclobber(&target)?;
        Ok(target)
    }
}

/// Read-only lookup. When nothing is installed, watch the intended user file.
pub fn keybinds_path() -> Option<PathBuf> {
    Some(Paths::installed().ok()?.effective_path())
}

/// Only an explicit edit may create a personal copy. Preserve all metadata,
/// extensions and formatting in the selected document.
pub fn prepare_keybinds_for_edit() -> io::Result<PathBuf> {
    Paths::installed()?.prepare_edit()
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

fn read_document(path: &Path) -> io::Result<String> {
    if !path.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    fs::read_to_string(path)
}

/// File deletion clears configured bindings. Other errors let the caller
/// retain the previous snapshot across a partial write.
pub fn load(path: &Path, skipped: impl FnMut(usize, &str)) -> io::Result<Vec<KeyBinding>> {
    match read_document(path) {
        Ok(raw) => parse(&raw, skipped).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound && absent(path) => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

fn lookup<'a>(bindings: &'a [KeyBinding], chord: &str) -> Option<&'a KeyBinding> {
    let mut parts = chord.rsplit('+');
    let key = parts.next()?.trim();
    let sym = parse_key_name(key);
    let mods = parts.map(Modifier::parse).collect::<Option<Vec<_>>>()?;
    bindings.iter().find(|b| {
        (key.eq_ignore_ascii_case(&b.key_name) || sym == Some(b.key))
            && mods.len() == b.mods.len()
            && b.mods.iter().all(|m| mods.contains(m))
    })
}

fn query(paths: &Paths, chord: Option<&str>) -> Result<Vec<Value>, String> {
    let source = paths.effective_path();
    let user = paths.roots.user.join(KEYBINDS);
    let bindings = load(&source, |index, reason| {
        eprintln!("{}: bindings[{index}]: {reason}", source.display());
    })
    .map_err(|e| format!("{}: {e}", source.display()))?;
    let rows = match chord {
        None => bindings.as_slice(),
        Some(chord) => std::slice::from_ref(
            lookup(&bindings, chord).ok_or_else(|| format!("Unknown shortcut: {chord}"))?,
        ),
    };
    Ok(rows
        .iter()
        .map(|b| {
            let mods: Vec<_> = b.mods.iter().map(|m| m.label()).collect();
            let mut parts = mods.clone();
            parts.push(&b.key_name);
            json!({
                "chord": parts.join("+"), "mods": mods, "key": b.key_name,
                "action": b.action_text, "category": b.category, "desc": b.desc,
                "source": source.to_string_lossy(), "user_path": user.to_string_lossy(),
                "legacy_path": paths.legacy.as_deref().map(Path::to_string_lossy),
                "host_path": paths.roots.host.join(KEYBINDS).to_string_lossy(),
                "os_path": paths.roots.os.join(KEYBINDS).to_string_lossy(),
                "overridden": source == user || Some(&source) == paths.legacy.as_ref(),
            })
        })
        .collect())
}

/// Inspect shortcut documents offline. Never dispatch configured actions.
pub fn settings_cli(args: &[String]) -> Result<(), String> {
    let chord = match args {
        [] => return crate::edit_file(&prepare_keybinds_for_edit().map_err(|e| e.to_string())?),
        [flag] if flag == "--edit-path" => {
            println!(
                "{}",
                prepare_keybinds_for_edit()
                    .map_err(|e| e.to_string())?
                    .display()
            );
            return Ok(());
        }
        [flag] if flag == "--path" => {
            println!("{}", keybinds_path().ok_or("No home directory")?.display());
            return Ok(());
        }
        [flag] if flag == "--list" => None,
        [flag, chord] if flag == "--get" => Some(chord.as_str()),
        _ => return Err("usage: shortcuts [--list | --get CHORD | --path | --edit-path]".into()),
    };
    for row in query(&Paths::installed().map_err(|e| e.to_string())?, chord)? {
        println!("{row}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"note":"keep","bindings":[
        {"mods":["super"],"key":"q","action":"close","desc":"Close"},
        {"key":"WheelDown","action":"ws next"},
        {"mods":["Alt","Ctrl"],"key":"Return","action":"spawn-terminal"},
        {"key":"q","mods":["logo"],"action":"quit"},
        {"key":"bad","action":"invalid"}
    ]}"#;

    fn fixture(dir: &Path) -> Paths {
        Paths {
            roots: Roots {
                os: dir.join("os"),
                host: dir.join("host"),
                user: dir.join("Config"),
            },
            legacy: Some(dir.join("xdg/neuzot/keybinds.json")),
        }
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn highest_present_document_wins_even_if_empty_or_malformed() {
        let dir = tempfile::tempdir().unwrap();
        let paths = fixture(dir.path());
        let user = paths.roots.user.join(KEYBINDS);
        assert_eq!(paths.effective_path(), user);
        assert!(query(&paths, None).unwrap().is_empty());
        assert!(!paths.roots.user.exists());
        for path in [
            paths.roots.os.join(KEYBINDS),
            paths.roots.host.join(KEYBINDS),
            paths.legacy.clone().unwrap(),
            user.clone(),
        ] {
            write(&path, SAMPLE);
            assert_eq!(paths.effective_path(), path);
        }
        write(&user, r#"{"bindings":[]}"#);
        assert!(query(&paths, None).unwrap().is_empty());
        write(&user, "{");
        assert!(query(&paths, None).is_err());
        fs::remove_file(&user).unwrap();
        assert_eq!(paths.source(), paths.legacy);
    }

    #[test]
    fn query_uses_parsed_bindings_and_never_creates_a_copy() {
        let dir = tempfile::tempdir().unwrap();
        let paths = fixture(dir.path());
        write(paths.legacy.as_ref().unwrap(), SAMPLE);
        let rows = query(&paths, None).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["chord"], "Super+q");
        assert_eq!(rows[0]["action"], "close");
        assert_eq!(rows[0]["source"], json!(paths.legacy));
        assert_eq!(rows[0]["user_path"], json!(paths.roots.user.join(KEYBINDS)));
        for (index, chord) in ["META+Q", "wheeldown", "control + ALT + enter"]
            .iter()
            .enumerate()
        {
            assert_eq!(query(&paths, Some(chord)).unwrap()[0], rows[index]);
        }
        assert!(query(&paths, Some("q")).is_err());
        assert!(query(&paths, Some("Super+Shift+q")).is_err());
        assert!(!paths.roots.user.exists());
    }

    #[test]
    fn explicit_edit_preserves_original_bytes_and_never_replaces_personal_changes() {
        let dir = tempfile::tempdir().unwrap();
        let paths = fixture(dir.path());
        let host = paths.roots.host.join(KEYBINDS);
        let legacy = paths.legacy.as_ref().unwrap();
        write(&host, SAMPLE);
        write(legacy, "{");
        assert!(paths.prepare_edit().is_err());
        assert!(!paths.roots.user.exists());
        write(legacy, SAMPLE);
        let target = paths.prepare_edit().unwrap();
        assert_eq!(target, paths.roots.user.join(KEYBINDS));
        assert_eq!(fs::read_to_string(&target).unwrap(), SAMPLE);
        write(&target, r#"{"bindings":[]}"#);
        assert_eq!(paths.prepare_edit().unwrap(), target);
        assert!(query(&paths, None).unwrap().is_empty());
        assert_eq!(fs::read_to_string(legacy).unwrap(), SAMPLE);
        assert_eq!(fs::read_to_string(host).unwrap(), SAMPLE);
    }

    #[test]
    fn editor_rejects_linked_targets_and_linked_parents() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let paths = fixture(dir.path());
        let host = paths.roots.host.join(KEYBINDS);
        let user = paths.roots.user.join(KEYBINDS);
        write(&host, SAMPLE);
        fs::create_dir_all(user.parent().unwrap()).unwrap();
        symlink(&host, &user).unwrap();
        assert!(paths.prepare_edit().is_err());
        fs::remove_file(&user).unwrap();
        fs::hard_link(&host, &user).unwrap();
        assert!(paths.prepare_edit().is_err());
        fs::remove_dir_all(&paths.roots.user).unwrap();
        symlink(&paths.roots.host, &paths.roots.user).unwrap();
        assert!(paths.prepare_edit().is_err());
    }
}
