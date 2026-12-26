//! Activation owns only these paths. The previous portal selection is saved
//! verbatim. A conflicting file or a later user edit must never be overwritten.
use super::*;
use std::{
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
};

#[derive(Clone)]
pub(super) struct Layout {
    pub data: PathBuf,
    pub config: PathBuf,
    pub runtime: PathBuf,
    pub bin: PathBuf,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Target {
    Unit,
    DaemonGuard,
    PortalGuard,
    Service,
    PortalService,
    Backend,
    Selection,
    Enabled,
}
use Target::*;

#[derive(PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Change {
    target: Target,
    before: Option<String>,
    after: String,
}

fn path_text(p: &Path) -> io::Result<&str> {
    let s = p
        .to_str()
        .ok_or_else(|| fail("Non-UTF8 installation path"))?;
    if !p.is_absolute()
        || p.components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
        || !s
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-./_".contains(&c))
    {
        return Err(fail("Unsupported path in a user unit"));
    }
    Ok(s)
}

impl Layout {
    pub fn root(&self) -> PathBuf {
        self.data.join("neuzot/keyhub")
    }
    pub fn credential(&self) -> PathBuf {
        self.config
            .join("credstore.encrypted")
            .join(vault::CREDENTIAL)
    }

    fn file(&self, target: Target) -> PathBuf {
        match target {
            Unit => self.config.join("systemd/user").join(UNIT),
            DaemonGuard => self
                .config
                .join("systemd/user/oo7-daemon.service.d/90-neuzot-keyhub.conf"),
            PortalGuard => self
                .config
                .join("systemd/user/oo7-portal.service.d/90-neuzot-keyhub.conf"),
            Service => self
                .data
                .join("dbus-1/services/org.freedesktop.secrets.service"),
            PortalService => self
                .data
                .join("dbus-1/services/org.freedesktop.impl.portal.desktop.neuzot_keyhub.service"),
            Backend => self
                .data
                .join("xdg-desktop-portal/portals/neuzot-keyhub.portal"),
            Selection => self.config.join("xdg-desktop-portal/neuzot-portals.conf"),
            Enabled => self.root().join("enabled"),
        }
    }

    pub fn validate(&self) -> io::Result<()> {
        for p in [&self.data, &self.config, &self.runtime, &self.bin] {
            path_text(p)?;
        }
        Ok(())
    }

    pub fn guard(&self) -> io::Result<fs::File> {
        let dir = self.root();
        make_dir(&dir)?;
        vault::check_owner(&dir.symlink_metadata()?)?;
        let file = vault::private_file(&dir.join("transition.lock"), true)?;
        file.try_lock()
            .map_err(|_| fail("Another transition is running"))?;
        Ok(file)
    }

    pub fn plan(&self) -> io::Result<Vec<Change>> {
        self.validate()?;
        let wants = self
            .config
            .join("systemd/user/neuzot-session.target.wants")
            .join(UNIT);
        match wants.symlink_metadata() {
            Ok(_) => return Err(fail("User service link already exists")),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            Err(_) => {}
        }
        let unit = include_str!("../../activation/neuzot-keyhub-secrets.service")
            .replace("@DATA@", path_text(&self.data)?)
            .replace("@CONFIG@", path_text(&self.config)?)
            .replace("@BINARY@", path_text(&self.bin)?);
        let guard = format!(
            "[Unit]\nConditionPathExists=!%t/neuzot-keyhub-switching\nConditionPathExists=!{}\n",
            path_text(&self.file(Enabled))?
        );
        let activation = |name: &str| {
            format!("[D-BUS Service]\nName={name}\nExec=/bin/false\nSystemdService={UNIT}\n")
        };
        let before = read(&self.file(Selection))?;
        let base = match before.as_deref() {
            Some(value) => value.to_owned(),
            None => self.portal_defaults()?,
        };
        let changes = [
            (Unit, unit),
            (DaemonGuard, guard.clone()),
            (PortalGuard, guard),
            (Service, activation("org.freedesktop.secrets")),
            (
                PortalService,
                activation("org.freedesktop.impl.portal.desktop.neuzot_keyhub"),
            ),
            (
                Backend,
                include_str!("../../activation/neuzot-keyhub.portal").into(),
            ),
            (Selection, select_backend(&base)?),
            (Enabled, "KeyHub Secret Service\n".into()),
        ];
        changes
            .into_iter()
            .map(|(target, after)| {
                if target != Selection && read(&self.file(target))?.is_some() {
                    return Err(fail("An activation path already exists"));
                }
                Ok(Change {
                    target,
                    before: if target == Selection {
                        before.clone()
                    } else {
                        None
                    },
                    after,
                })
            })
            .collect()
    }

    fn portal_defaults(&self) -> io::Result<String> {
        if let Some(text) = read(&self.config.join("xdg-desktop-portal/portals.conf"))? {
            return Ok(text);
        }
        for root in ["/etc/xdg", "/usr/local/share", "/usr/share"] {
            let path = Path::new(root).join("xdg-desktop-portal/neuzot-portals.conf");
            if path.is_file() {
                return fs::read_to_string(path);
            }
        }
        Err(fail("No Neuzot portal preferences were found"))
    }

    pub fn check(&self, changes: &[Change], restoring: bool) -> io::Result<()> {
        for change in changes {
            let current = read(&self.file(change.target))?;
            if current != change.before && !(restoring && current.as_ref() == Some(&change.after)) {
                return Err(fail(
                    "Activation file conflict. Preserve the edited file before continuing",
                ));
            }
        }
        Ok(())
    }

    // A runtime guard suppresses oo7 reactivation only during the critical
    // section. A reboot before verification cannot start the new service.
    pub fn switching(&self, enabled: bool) -> io::Result<()> {
        let path = self.runtime.join("neuzot-keyhub-switching");
        match (read(&path)?.as_deref(), enabled) {
            (None, true) => publish(&path, b"KeyHub\n", false),
            (Some("KeyHub\n"), false) => fs::remove_file(path),
            (None, false) | (Some("KeyHub\n"), true) => Ok(()),
            _ => Err(fail("Unexpected transition guard")),
        }
    }

    pub fn disarm(&self, changes: &[Change]) -> io::Result<()> {
        let marker = changes
            .iter()
            .find(|c| c.target == Enabled)
            .ok_or_else(|| fail("Missing activation record"))?;
        self.restore(std::slice::from_ref(marker))
    }

    pub fn install(&self, changes: &[Change], route: bool) -> io::Result<()> {
        for c in changes.iter().filter(|c| {
            let setup = matches!(c.target, Unit | DaemonGuard | PortalGuard);
            setup != route
        }) {
            let path = self.file(c.target);
            if read(&path)? != c.before {
                return Err(fail("Configuration changed during activation"));
            }
            publish(&path, c.after.as_bytes(), c.before.is_some())?;
        }
        Ok(())
    }

    pub fn restore(&self, changes: &[Change]) -> io::Result<()> {
        for c in changes.iter().rev() {
            let path = self.file(c.target);
            let current = read(&path)?;
            if current == c.before {
                continue;
            }
            if current.as_ref() != Some(&c.after) {
                return Err(fail("Refusing to overwrite a user edit"));
            }
            match &c.before {
                Some(original) => publish(&path, original.as_bytes(), true)?,
                None => {
                    fs::remove_file(&path)?;
                    fs::File::open(path.parent().unwrap())?.sync_all()?;
                }
            }
        }
        Ok(())
    }

    pub fn installed(&self) -> bool {
        self.file(Unit).is_file()
    }
}

fn select_backend(text: &str) -> io::Result<String> {
    const KEY: &str = "org.freedesktop.impl.portal.Secret";
    let mut preferred = false;
    let mut section_end = None;
    let mut replaced = false;
    let mut updated = String::new();
    for line in text.lines() {
        let s = line.trim();
        if s.starts_with('[') {
            preferred = s == "[preferred]";
            if preferred
                && section_end
                    .replace(updated.len() + line.len() + 1)
                    .is_some()
            {
                return Err(fail("Duplicate portal preference section"));
            }
        }
        if preferred
            && s.split_once('=')
                .is_some_and(|(name, _)| name.trim() == KEY)
        {
            if replaced {
                return Err(fail("Duplicate Secret backend selection"));
            }
            replaced = true;
            updated.push_str(&format!("{KEY}=neuzot-keyhub\n"));
        } else {
            updated.push_str(line);
            updated.push('\n');
        }
    }
    let end = section_end.ok_or_else(|| fail("Expected one [preferred] portal section"))?;
    if !replaced {
        updated.insert_str(end, &format!("{KEY}=neuzot-keyhub\n"));
    }
    Ok(updated)
}

fn make_dir(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    let meta = path.symlink_metadata()?;
    if !meta.is_dir()
        || meta.uid() != rustix::process::geteuid().as_raw()
        || meta.mode() & 0o022 != 0
    {
        return Err(fail("Unsafe configuration directory"));
    }
    Ok(())
}

fn read(path: &Path) -> io::Result<Option<String>> {
    let file = match fs::File::options()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.uid() != rustix::process::geteuid().as_raw()
        || meta.mode() & 0o022 != 0
        || meta.len() > 1024 * 1024
    {
        return Err(fail("Unsafe configuration file"));
    }
    let mut text = String::new();
    file.take(1024 * 1024 + 1).read_to_string(&mut text)?;
    if text.len() > 1024 * 1024 {
        return Err(fail("Configuration file too large"));
    }
    Ok(Some(text))
}

pub(super) fn publish(path: &Path, bytes: &[u8], replace: bool) -> io::Result<()> {
    let parent = path.parent().ok_or_else(|| fail("No parent directory"))?;
    make_dir(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    if replace {
        tmp.persist(path)
    } else {
        tmp.persist_noclobber(path)
    }
    .map_err(|e| e.error)?;
    fs::File::open(parent)?.sync_all()
}
