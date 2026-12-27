//! Keep the native comp.json structure, including nullable libinput settings.
//! The compositor, Drawer and command line all use the same reader and writer.
use neuzot_config::{Roots, paths, update_json};
use neuzot_proto::{COMP_SETTINGS_REL_PATH, CompSettings};
use serde_json::{Value, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub const RELATIVE: &str = "Compositor/comp.json";
pub type Stamp = [(PathBuf, Option<SystemTime>); 3];

#[derive(Clone)]
struct Files {
    os: PathBuf,
    host: PathBuf,
    user: PathBuf,
    legacy: PathBuf,
}

fn present(p: &Path) -> bool {
    !p.symlink_metadata()
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

fn read(path: &Path) -> io::Result<Value> {
    if !present(path) {
        return Ok(json!({}));
    }
    let bytes = fs::read(path)?;
    serde_json::from_slice::<Value>(&bytes)
        .ok()
        .filter(Value::is_object)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} is not a JSON object", path.display()),
            )
        })
}

fn apply(root: &mut Value, layer: &Value) {
    if let (Some(target), Some(fields)) = (root.as_object_mut(), layer.as_object()) {
        for (key, v) in fields {
            apply(target.entry(key).or_insert(Value::Null), v);
        }
    } else {
        *root = layer.clone();
    }
}

fn keys(values: &Value) -> Vec<String> {
    let mut out = vec![];
    for (key, value) in values.as_object().expect("CompSettings is an object") {
        if let Some(sub) = value.as_object() {
            out.extend(sub.keys().map(|k| format!("{key}.{k}")));
        } else {
            out.push(key.clone());
        }
    }
    out
}

fn get<'a>(values: &'a Value, key: &str) -> Option<&'a Value> {
    key.split('.').try_fold(values, |v, k| v.get(k))
}

fn patch(values: &mut Value, key: &str, value: Option<Value>) -> io::Result<()> {
    let (parent, key) = if let Some((field, name)) = key.split_once('.') {
        let nested = values
            .as_object_mut()
            .ok_or(io::ErrorKind::InvalidData)?
            .entry(field)
            .or_insert_with(|| json!({}));
        (nested, name)
    } else {
        (values, key)
    };
    let map = parent.as_object_mut().ok_or(io::ErrorKind::InvalidData)?;
    match value {
        Some(v) => {
            map.insert(key.to_owned(), v);
        }
        None => {
            map.remove(key);
        }
    }
    Ok(())
}

impl Files {
    fn new(roots: Roots, legacy: PathBuf) -> Self {
        Self {
            os: roots.os.join(RELATIVE),
            host: roots.host.join(RELATIVE),
            user: roots.user.join(RELATIVE),
            legacy,
        }
    }
    fn installed() -> io::Result<Self> {
        Ok(Self::new(
            Roots::installed()?,
            paths::config_home().join(COMP_SETTINGS_REL_PATH),
        ))
    }
    fn source(&self) -> &Path {
        if !present(&self.user) && present(&self.legacy) {
            &self.legacy
        } else {
            &self.user
        }
    }
    fn stamp(&self) -> Stamp {
        [self.os.as_path(), self.host.as_path(), self.source()].map(|p| {
            (
                p.to_owned(),
                fs::metadata(p).and_then(|m| m.modified()).ok(),
            )
        })
    }
    fn resolve(&self, user: &Value) -> io::Result<CompSettings> {
        let mut raw = serde_json::to_value(CompSettings::default())?;
        for layer in [&read(&self.os)?, &read(&self.host)?, user] {
            apply(&mut raw, layer);
        }
        Ok(serde_json::from_value(raw)?)
    }
    fn load(&self) -> io::Result<CompSettings> {
        self.resolve(&read(self.source())?)
    }
    fn check_target(&self) -> io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        for p in self.user.ancestors().take(3) {
            match p.symlink_metadata() {
                Ok(m) if m.is_symlink() || (p == self.user && (!m.is_file() || m.nlink() != 1)) => {
                    return Err(io::Error::other(format!(
                        "{} is not a private config path",
                        p.display()
                    )));
                }
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }
    fn edit(
        &self,
        previous: &CompSettings,
        changes: &[(String, Option<Value>)],
    ) -> io::Result<CompSettings> {
        let before = serde_json::to_value(previous)?;
        let allowed = keys(&before);
        if changes.iter().any(|(k, _)| !allowed.contains(k)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unknown compositor setting",
            ));
        }
        self.check_target()?;
        // A new file supersedes the legacy file even after resetting every key.
        update_json(self.user.clone(), |raw| {
            if !present(&self.user) {
                *raw = read(&self.legacy)?;
            }
            let latest = serde_json::to_value(self.resolve(raw)?)?;
            for (key, value) in changes {
                if get(&before, key) != get(&latest, key) {
                    return Err(io::Error::new(
                        io::ErrorKind::WouldBlock,
                        format!("{key} changed, reload before saving"),
                    ));
                }
                if let Some(v) = value {
                    let valid = match key.as_str() {
                        "gap_inner" | "gap_outer" => {
                            v.as_i64().is_some_and(|n| (0..=64).contains(&n))
                        }
                        "master_ratio" => v.as_f64().is_some_and(|n| (0.25..=0.8).contains(&n)),
                        "unfocused_opacity" => v.as_f64().is_some_and(|n| (0.4..=1.0).contains(&n)),
                        "blur_passes" => v.as_u64().is_some_and(|n| (1..=4).contains(&n)),
                        "blur_radius" => v.as_u64().is_some_and(|n| (1..=32).contains(&n)),
                        "corner_radius" => v.as_u64().is_some_and(|n| n <= 32),
                        _ => true,
                    };
                    if !valid {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            format!("{key} outside supported range"),
                        ));
                    }
                }
                patch(raw, key, value.clone())?;
            }
            // Deserialize the whole result before any rename. This validates
            // modes, nullable booleans and signed pointer speeds too.
            self.resolve(raw)?;
            Ok(())
        })?;
        self.load()
    }
    fn describe(&self, filter: Option<&str>) -> io::Result<()> {
        let builtin = serde_json::to_value(CompSettings::default())?;
        let os = read(&self.os)?;
        let host = read(&self.host)?;
        let own = read(self.source())?;
        let mut default = builtin.clone();
        apply(&mut default, &os);
        let effective = serde_json::to_value(self.resolve(&own)?)?;
        let mut found = false;
        for key in keys(&builtin) {
            if filter.is_some_and(|wanted| wanted != key) {
                continue;
            }
            let overridden = get(&own, &key).is_some();
            let source = if overridden {
                self.source()
            } else if get(&host, &key).is_some() {
                &self.host
            } else if get(&os, &key).is_some() {
                &self.os
            } else {
                Path::new("builtin:CompSettings")
            };
            println!(
                "{}",
                json!({"key":key,"value":get(&effective,&key),"default":get(&default,&key),
                "overridden":overridden,"source":source,"user_path":self.user,"host_path":self.host,"os_path":self.os})
            );
            found = true;
        }
        if !found {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unknown compositor setting",
            ));
        }
        Ok(())
    }
}

pub fn stamp() -> Option<Stamp> {
    Files::installed().ok().map(|files| files.stamp())
}
pub fn load() -> io::Result<CompSettings> {
    Files::installed()?.load()
}

pub fn save(previous: &CompSettings, next: &CompSettings) -> io::Result<CompSettings> {
    let before = serde_json::to_value(previous)?;
    let after = serde_json::to_value(next)?;
    let changes = keys(&before)
        .into_iter()
        .filter_map(|key| {
            let v = get(&after, &key);
            (get(&before, &key) != v).then(|| (key, v.cloned()))
        })
        .collect::<Vec<_>>();
    if changes.is_empty() {
        return load();
    }
    Files::installed()?.edit(previous, &changes)
}

pub fn edit_path() -> io::Result<PathBuf> {
    let files = Files::installed()?;
    files.check_target()?;
    if !present(&files.user) {
        let previous = files.load()?;
        // Explicit raw-file editing starts with the user's own overrides.
        files.edit(&previous, &[])?;
    }
    Ok(files.user)
}

pub fn cli(args: &[String]) -> io::Result<()> {
    let files = Files::installed()?;
    match args {
        [flag] if flag == "--list" => files.describe(None),
        [flag] if flag == "--path" => {
            println!("{}", files.source().display());
            Ok(())
        }
        [flag] if flag == "--edit-path" => {
            println!("{}", edit_path()?.display());
            Ok(())
        }
        [flag, key] if flag == "--get" => files.describe(Some(key)),
        [flag, key, ..]
            if (flag == "--set" && args.len() == 3) || (flag == "--reset" && args.len() == 2) =>
        {
            let value = args.get(2).map(|s| serde_json::from_str(s)).transpose()?;
            let previous = files.load()?;
            files.edit(&previous, &[(key.clone(), value)])?;
            files.describe(Some(key))
        }
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "settings compositor --list | --get KEY | --set KEY JSON | --reset KEY | --path | --edit-path",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, Files) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let files = Files::new(
            Roots {
                os: dir.join("os"),
                host: dir.join("etc"),
                user: dir.join("Config"),
            },
            dir.join("old.json"),
        );
        (tmp, files)
    }
    fn write(path: &Path, data: Value) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data.to_string()).unwrap();
    }
    #[test]
    fn first_save_imports_only_personal_overrides_and_preserves_device_defaults() {
        let (_tmp, f) = fixture();
        write(&f.os, json!({"gap_outer":3}));
        write(
            &f.host,
            json!({"gap_inner":12,"pointer":{"mouse_speed":-60,"touchpad_tap":true}}),
        );
        let old = json!({"gap_inner":4,"pointer":{"mouse_speed":null},"ext":1});
        write(&f.legacy, old.clone());
        let before = f.load().unwrap();
        assert_eq!(before.gap_outer, 3);
        assert_eq!(before.pointer.mouse_speed, None);
        assert_eq!(before.pointer.touchpad_tap, Some(true));
        assert!(!f.user.exists());
        let updated = f
            .edit(
                &before,
                &[
                    ("pointer.mouse_speed".into(), None),
                    ("gap_inner".into(), None),
                ],
            )
            .unwrap();
        assert_eq!(updated.pointer.mouse_speed.map(i8::from), Some(-60));
        assert_eq!(updated.gap_inner, 12);
        assert_eq!(read(&f.user).unwrap(), json!({"pointer":{},"ext":1}));
        assert_eq!(read(&f.legacy).unwrap(), old);
    }
    #[test]
    fn simultaneous_edits_do_not_clobber_other_keys_or_write_invalid_values() {
        let (_tmp, f) = fixture();
        let original = f.load().unwrap();
        write(
            &f.user,
            json!({"gap_inner":16,"pointer":{"mouse_speed":-20}}),
        );
        let change = |k: &str, v: Value| (k.to_owned(), Some(v));
        f.edit(&original, &[change("pointer.touchpad_speed", json!(40))])
            .unwrap();
        let current = fs::read(&f.user).unwrap();
        assert_eq!(
            read(&f.user).unwrap(),
            json!({"gap_inner":16,"pointer":{"mouse_speed":-20,"touchpad_speed":40}})
        );
        let err = f
            .edit(
                &original,
                &[change("gap_outer", json!(2)), change("gap_inner", json!(1))],
            )
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        for (k, v) in [
            ("pointer.mouse_speed", json!(101)),
            ("pointer", json!(false)),
            ("unfocused_opacity", json!(5)),
            ("default_layout", json!("bad")),
        ] {
            assert!(f.edit(&f.load().unwrap(), &[change(k, v)]).is_err());
            assert_eq!(fs::read(&f.user).unwrap(), current);
        }
    }
    #[test]
    fn malformed_files_and_links_do_not_fall_back_or_overwrite_the_original() {
        let (_tmp, f) = fixture();
        write(&f.legacy, json!({"gap_inner":9}));
        let before = f.load().unwrap();
        write(&f.user, json!([]));
        assert!(f.load().is_err());
        assert!(f.edit(&before, &[]).is_err());
        fs::remove_file(&f.user).unwrap();
        std::os::unix::fs::symlink(&f.legacy, &f.user).unwrap();
        assert!(f.edit(&before, &[("gap_inner".into(), None)]).is_err());
        assert_eq!(f.load().unwrap().gap_inner, 9);
    }
}
