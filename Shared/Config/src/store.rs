use std::{
    fs,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Component, Path, PathBuf},
};

use serde_json::{Value, json};

use crate::{Document, Kind, Resolved, Roots, merge};

/// One setting that used to live in another document. A present key, even
/// an explicit null (inherit), always takes precedence over that document.
#[derive(Clone, Debug)]
pub struct LegacyKey {
    pub name: &'static str,
    pub path: PathBuf,
}

impl LegacyKey {
    pub fn fallback(&self, existing: Option<&Value>, schema: &Resolved) -> Option<Value> {
        if existing.is_some() {
            return None;
        }
        let field = schema.schema().get(self.name)?;
        if field.kind == Kind::Command || !self.path.symlink_metadata().ok()?.is_file() {
            return None;
        }
        let value = Document::read(self.path.clone(), false).fields.ok()?.remove(self.name)?;
        field.accepts(&value).then_some(value)
    }
}

/// Serialize the read/modify/rename sequence across the drawer, popup and
/// KeyHub. Lock a stable sibling: the JSON inode changes on every rename.
pub fn update_json(
    path: PathBuf,
    change: impl FnOnce(&mut Value) -> io::Result<()>,
) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path.with_extension("json.lock"))?;
    lock.lock()?;
    let mut data = match fs::read(&path) {
        Ok(b) => serde_json::from_slice::<Value>(&b)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e),
    };
    if !data.is_object() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    change(&mut data)?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::File::options()
        .create_new(true)
        .mode(0o600)
        .write(true)
        .open(&temp)?;
    let result = file
        .write_all(&serde_json::to_vec_pretty(&data)?)
        .and_then(|_| fs::rename(&temp, &path));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

impl Roots {
    /// The native document (even {}) retires the old document. A key that
    /// used to live in a different file can arrive after that migration.
    pub fn load_with_legacy(
        &self,
        relative: &str,
        bundled: &str,
        legacy: &Path,
        legacy_key: Option<LegacyKey>,
        previous: Option<&Resolved>,
    ) -> Resolved {
        let absent = |path: &Path| {
            path.symlink_metadata()
                .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
        };
        let os = self.os.join(relative);
        let user = self.user.join(relative);
        let import = absent(&user) && !absent(legacy);
        // An older installed definition can lack fields added by this build.
        let embedded = || Document::parse(format!("embedded:{relative}").into(), bundled);
        let mut definition = if absent(&os) {
            embedded()
        } else {
            Document::read(os.clone(), true)
        };
        let mut added = None;
        if definition.path == os
            && let Some(key) = legacy_key.as_ref().map(|k| k.name)
            && let Ok(fields) = &mut definition.fields
            && !fields.contains_key(key)
            && let Ok(mut bundled) = embedded().fields
            && let Some(field) = bundled.remove(key)
        {
            fields.insert(key.into(), field);
            added = Some(key);
        }
        let mut personal = if import {
            Document::read(legacy.to_owned(), true)
        } else {
            Document::read(user.clone(), false)
        };
        // An explicit reset must not resurrect the separate legacy value.
        let mut inherit = false;
        if let Some(key) = legacy_key.as_ref().map(|k| k.name)
            && let Ok(values) = &mut personal.fields
            && values.get(key).is_some_and(Value::is_null)
        {
            values.remove(key);
            inherit = true;
        }
        let mut current = merge(
            definition,
            Document::read(self.host.join(relative), false),
            personal,
            previous,
        );
        if let Some(entry) = added.and_then(|key| current.entries.get_mut(key))
            && entry.path == os
        {
            entry.path = format!("embedded:{relative}").into();
        }
        current.definition = os;
        current.user_path = user;
        current.legacy_path = import.then(|| legacy.to_owned());
        current.legacy_key = legacy_key;
        if !inherit
            && let Some(key) = &current.legacy_key
            && let Some(value) = key.fallback(current.user_value(key.name), &current)
        {
            current.user_values.insert(key.name.into(), value.clone());
            current.entries.insert(
                key.name.into(),
                crate::Entry {
                    path: key.path.clone(),
                    value: Some(value),
                },
            );
        }
        current
    }

    /// Pin a user override, including a value identical to the current default.
    /// None restores inheritance. The owner validates its command vocabulary.
    pub fn update_user(
        &self,
        relative: &str,
        previous: &Resolved,
        key: &str,
        value: Option<Value>,
        valid_command: fn(&str, &str) -> bool,
    ) -> io::Result<()> {
        self.update_user_changes(relative, previous, &[(key, value)], valid_command)
    }

    /// Check the whole edit before replacing the file once. Unrelated keys
    /// from a concurrent editor must survive, including unknown extensions.
    pub fn update_user_changes(
        &self,
        relative: &str,
        previous: &Resolved,
        changes: &[(&str, Option<Value>)],
        valid_command: fn(&str, &str) -> bool,
    ) -> io::Result<()> {
        if changes.is_empty() {
            return Ok(());
        }
        let mut path = self.user.clone();
        for component in std::path::Path::new(relative).components() {
            let Component::Normal(name) = component else {
                return Err(io::ErrorKind::InvalidInput.into());
            };
            path.push(name);
            match path.symlink_metadata() {
                Ok(meta) if meta.is_symlink() => {
                    return Err(io::Error::other(format!(
                        "{} [{}] unexpected symlink",
                        path.display(),
                        changes[0].0
                    )));
                }
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        if previous.definition != self.os.join(relative) || previous.user_path != path {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        for &(key, ref value) in changes {
            let Some(field) = previous.schema().get(key) else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unknown setting [{key}]"),
                ));
            };
            if let Some(v) = value
                && (!field.accepts(v)
                    || (field.kind == Kind::Command
                        && v.as_str().is_some_and(|id| !valid_command(key, id))))
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{} [{key}] invalid setting, not saved", path.display()),
                ));
            }
        }
        if changes
            .iter()
            .all(|(key, v)| v.is_none() && previous.user_value(key).is_none())
            && !path.try_exists()?
        {
            return Ok(());
        }

        update_json(path.clone(), |raw| {
            let map = raw.as_object_mut().ok_or(io::ErrorKind::InvalidData)?;
            let import = if path.try_exists()? {
                None
            } else {
                previous.legacy_path()
            };
            if let Some(legacy) = import {
                // Re-read under the destination lock, including invalid values
                // that this edit may repair or reset.
                let bytes = fs::read(legacy)?;
                *map = serde_json::from_slice(&bytes).map_err(|_| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("{} invalid settings", legacy.display()),
                    )
                })?;
            }
            let separate = previous.legacy_key.as_ref().map(|k| k.name);
            if let Some(key) = &previous.legacy_key
                && let Some(value) = key.fallback(map.get(key.name), previous)
            {
                map.insert(key.name.into(), value);
            }
            for &(key, _) in changes {
                let stored = map.get(key).filter(|v| Some(key) != separate || !v.is_null());
                if stored != previous.user_value(key) {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        format!("{} [{key}] changed, reload before saving", path.display()),
                    ));
                }
            }
            if import.is_some() {
                // Never copy unrelated fields, commands or malformed legacy
                // values. Leave extensions of an existing new file alone.
                map.retain(|key, value| {
                    (separate == Some(key.as_str()) && value.is_null())
                        || previous.schema().get(key).is_some_and(|field| {
                            field.kind != Kind::Command && field.accepts(value)
                        })
                });
            }
            for &(key, ref value) in changes {
                if let Some(value) = value {
                    map.insert(key.to_owned(), value.clone());
                } else if separate == Some(key) {
                    map.insert(key.to_owned(), Value::Null);
                } else {
                    map.remove(key);
                }
            }
            Ok(())
        })
    }
}
