use std::{
    fs,
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Component, PathBuf},
};

use serde_json::{Value, json};

use crate::{Kind, Resolved, Roots};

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
    /// Pin a user override, including a value identical to the current default.
    /// None removes only this key. The owner validates its command vocabulary.
    pub fn update_user(
        &self,
        relative: &str,
        previous: &Resolved,
        key: &str,
        value: Option<Value>,
        valid_command: fn(&str, &str) -> bool,
    ) -> io::Result<()> {
        let mut path = self.user.clone();
        for component in std::path::Path::new(relative).components() {
            let Component::Normal(name) = component else {
                return Err(io::ErrorKind::InvalidInput.into());
            };
            path.push(name);
            match path.symlink_metadata() {
                Ok(meta) if meta.is_symlink() => {
                    return Err(io::Error::other(format!(
                        "{} [{key}] unexpected symlink",
                        path.display()
                    )));
                }
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        if previous.definition != self.os.join(relative) || previous.user_path != path {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let Some(field) = previous.schema().get(key) else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        if let Some(v) = &value
            && (!field.accepts(v)
                || (field.kind == Kind::Command
                    && v.as_str().is_some_and(|id| !valid_command(key, id))))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{} [{key}] invalid setting, not saved", path.display()),
            ));
        }

        let expected = previous.user_value(key);
        if value.is_none() && expected.is_none() && !path.try_exists()? {
            return Ok(());
        }
        update_json(path.clone(), |raw| {
            let map = raw.as_object_mut().ok_or(io::ErrorKind::InvalidData)?;
            if map.get(key) != expected {
                return Err(io::Error::other(format!(
                    "{} [{key}] changed, reload before saving",
                    path.display()
                )));
            }
            if let Some(value) = value {
                map.insert(key.to_owned(), value);
            } else {
                map.remove(key);
            }
            Ok(())
        })
    }
}
