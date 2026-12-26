//! Only the explicit transition subcommand can invoke this supervisor.
use super::*;
use neuzot_shell_common::keyhub::credentials;
use std::{
    io::Write,
    os::unix::fs::{MetadataExt, PermissionsExt},
    process::{Command, Stdio},
    time::Duration,
};
use zbus::blocking::{Connection, Proxy, connection::Builder, fdo::DBusProxy};
use zeroize::Zeroizing;

pub(super) trait Supervisor {
    fn active(&self, unit: &str) -> io::Result<bool>;
    fn control(&self, action: &str, unit: &str) -> io::Result<()>;
    fn provision(&self, layout: &Layout) -> io::Result<()>;
    fn initialize(&self, layout: &Layout, previous: Owner) -> io::Result<()>;
    fn verify(&self, layout: &Layout) -> io::Result<()>;
    fn expect(&self, provider: Owner) -> io::Result<()>;
    fn check_portal(&self) -> io::Result<()>;
}

pub(super) struct Desktop;

fn bus() -> io::Result<Connection> {
    Builder::session()
        .and_then(|b| b.method_timeout(Duration::from_secs(4)).build())
        .map_err(|_| fail("User bus unavailable"))
}

fn ask(label: &str) -> io::Result<Zeroizing<Vec<u8>>> {
    let result = Command::new("/usr/bin/systemd-ask-password")
        .args(["-n", "--timeout=120", label])
        .stdin(Stdio::inherit())
        .stderr(Stdio::inherit())
        .output()?;
    let value = Zeroizing::new(result.stdout);
    if !result.status.success()
        || value.len() < 12
        || value.len() > 4096
        || value.iter().any(|b| matches!(b, 0 | b'\n' | b'\r'))
    {
        return Err(fail(
            "Passphrase cancelled or invalid. Use at least 12 bytes",
        ));
    }
    Ok(value)
}

const EXECUTABLES: [&str; 5] = [
    "neuzot-keyhub",
    "neuzot-keyhub-prompt",
    "neuzot-comp",
    "neuzot-drawer",
    "neuzot-mouse-popup",
];

fn install_owner(folder: &Path, local: Option<&Path>, user: u32) -> io::Result<u32> {
    if folder == Path::new("/usr/bin") {
        Ok(0)
    } else if local == Some(folder) || folder == Path::new("/usr/local/bin") {
        Ok(user)
    } else {
        Err(fail("Run the installed KeyHub binary for a transition"))
    }
}

fn check_executables(folder: &Path, owner: u32) -> io::Result<()> {
    for bin in EXECUTABLES {
        let metadata = folder.join(bin).symlink_metadata()?;
        if !metadata.is_file()
            || metadata.permissions().mode() & 0o111 == 0
            || metadata.mode() & 0o022 != 0
            || !(metadata.uid() == 0 || metadata.uid() == owner)
        {
            return Err(fail("Invalid or missing Neuzot executable"));
        }
    }
    Ok(())
}

impl Desktop {
    pub fn preflight(&self, layout: &Layout) -> io::Result<()> {
        let folder = layout
            .bin
            .parent()
            .ok_or_else(|| fail("Missing install path"))?;
        let local = paths::home_dir().join(".local/bin").canonicalize().ok();
        let owner = install_owner(
            folder,
            local.as_deref(),
            rustix::process::geteuid().as_raw(),
        )?;
        check_executables(folder, owner)?;
        if !env::var("XDG_CURRENT_DESKTOP").is_ok_and(|s| {
            s.split(':')
                .next()
                .is_some_and(|d| d.eq_ignore_ascii_case("neuzot"))
        }) {
            return Err(fail("Run the transition from the Neuzot desktop"));
        }
        if env::var_os("XDG_DESKTOP_PORTAL_DIR").is_some() {
            return Err(fail("Check the custom portal directory before switching"));
        }
        Ok(())
    }

    fn run_unit(&self, layout: &Layout, args: &[&str], old: bool) -> io::Result<()> {
        let mut cmd = Command::new("/usr/bin/systemd-run");
        cmd.args([
            "--user",
            "--quiet",
            "--wait",
            "--collect",
            "--pipe",
            "--expand-environment=no",
            "--property=UMask=0077",
            "--property=LimitCORE=0",
            "--property=PrivateTmp=yes",
            "--property=NoNewPrivileges=yes",
            "--property=RuntimeMaxSec=300",
        ])
        .arg(format!("--setenv=XDG_DATA_HOME={}", layout.data.display()))
        .arg(format!(
            "--setenv=XDG_CONFIG_HOME={}",
            layout.config.display()
        ))
        .arg(format!(
            "--property=LoadCredentialEncrypted={}:{}",
            vault::CREDENTIAL,
            layout.credential().display()
        ));
        if old {
            cmd.arg("--property=ImportCredential=oo7.keyring-encryption-password");
        }
        let result = cmd
            .arg(&layout.bin)
            .args(args)
            .stdin(Stdio::null())
            .status()?;
        if !result.success() {
            return Err(fail("Isolated KeyHub verification or import failed"));
        }
        Ok(())
    }
}

fn seal(value: &[u8]) -> io::Result<Vec<u8>> {
    let mut child = Command::new("/usr/bin/systemd-creds")
        .args([
            "encrypt",
            "--user",
            "--with-key=host+tpm2",
            "--name=neuzot-keyhub.password",
            "-",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let written = child.stdin.take().unwrap().write_all(value);
    let sealed = child.wait_with_output()?;
    written?;
    if !sealed.status.success() || sealed.stdout.is_empty() {
        return Err(fail("Could not seal the new user credential with TPM2"));
    }
    // Check the new host/TPM binding before publishing the encrypted blob.
    let mut check = Command::new("/usr/bin/systemd-creds")
        .args([
            "decrypt",
            "--user",
            "--name=neuzot-keyhub.password",
            "-",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let written = check.stdin.take().unwrap().write_all(&sealed.stdout);
    let check = check.wait_with_output()?;
    let actual = Zeroizing::new(check.stdout);
    written?;
    if !check.status.success()
        || actual.len() != value.len()
        || !openssl::memcmp::eq(&actual, value)
    {
        return Err(fail("The new encrypted credential failed verification"));
    }
    Ok(sealed.stdout)
}

pub(super) fn recover(layout: &Layout) -> io::Result<()> {
    let password = ask("Original KeyHub recovery passphrase:")?;
    super::reseal(layout, &password, seal)
}

impl Supervisor for Desktop {
    fn active(&self, unit: &str) -> io::Result<bool> {
        let status = Command::new("/usr/bin/systemctl")
            .args(["--user", "is-active", "--quiet", unit])
            .status()?;
        match status.code() {
            Some(0) => Ok(true),
            Some(3 | 4) => Ok(false),
            _ => Err(fail("Could not query user service")),
        }
    }

    fn control(&self, action: &str, unit: &str) -> io::Result<()> {
        let mut ctl = Command::new("/usr/bin/systemctl");
        ctl.args(["--user", "--no-ask-password", action]);
        if !unit.is_empty() {
            ctl.arg(unit);
        }
        if !ctl.status()?.success() {
            return Err(fail("User service operation failed"));
        }
        Ok(())
    }

    fn provision(&self, layout: &Layout) -> io::Result<()> {
        let value = ask("New KeyHub recovery passphrase (at least 12 bytes):")?;
        let confirm = ask("Repeat KeyHub recovery passphrase:")?;
        if confirm.len() != value.len() || !openssl::memcmp::eq(&confirm, &value) {
            return Err(fail("Passphrases did not match"));
        }
        drop(confirm);
        publish(&layout.credential(), &seal(&value)?, false)
    }

    fn initialize(&self, layout: &Layout, previous: Owner) -> io::Result<()> {
        if previous == Owner::Oo7 {
            self.run_unit(layout, &["init", "--from-oo7"], true)
        } else {
            self.run_unit(layout, &["init"], false)
        }
    }

    fn verify(&self, layout: &Layout) -> io::Result<()> {
        self.run_unit(layout, &["verify"], false)
    }

    fn expect(&self, provider: Owner) -> io::Result<()> {
        let conn = bus()?;
        let dbus = DBusProxy::new(&conn).map_err(|_| fail("User bus unavailable"))?;
        let name = "org.freedesktop.secrets".try_into().unwrap();
        let mismatch = || fail("Unexpected Secret Service owner");
        if provider == Owner::None {
            return if dbus.name_has_owner(name).map_err(|_| mismatch())? {
                Err(mismatch())
            } else {
                Ok(())
            };
        }
        let pid = dbus
            .get_connection_unix_process_id(name)
            .map_err(|_| mismatch())?;
        if provider == Owner::Oo7 {
            let peer = fs::metadata(format!("/proc/{pid}/exe"))?;
            let expected = fs::metadata("/usr/libexec/oo7-daemon")?;
            if !self.active(OLD)? || peer.dev() != expected.dev() || peer.ino() != expected.ino() {
                return Err(mismatch());
            }
        } else {
            let (locked, _): (bool, Vec<String>) = credentials::endpoint()?
                .call("Status", &())
                .map_err(|_| mismatch())?;
            let portal_pid = dbus
                .get_connection_unix_process_id(
                    "org.freedesktop.impl.portal.desktop.neuzot_keyhub"
                        .try_into()
                        .unwrap(),
                )
                .map_err(|_| mismatch())?;
            if portal_pid != pid || !self.active(UNIT)? || locked {
                return Err(mismatch());
            }
        }
        Ok(())
    }

    fn check_portal(&self) -> io::Result<()> {
        let conn = bus()?;
        let front = Proxy::new(
            &conn,
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Secret",
        )
        .map_err(|_| fail("Portal unavailable"))?;
        if !front.get_property::<u32>("version").is_ok_and(|v| v >= 1) {
            return Err(fail("Secret portal did not start"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rpm_preflight_requires_exact_install_directory() {
        let local = Path::new("/home/test/.local/bin");
        let owner = |path| install_owner(Path::new(path), Some(local), 1000);
        assert_eq!(owner("/usr/bin").unwrap(), 0);
        assert_eq!(
            install_owner(Path::new("/usr/bin"), Some(Path::new("/usr/bin")), 1000).unwrap(),
            0
        );
        assert_eq!(owner("/usr/local/bin").unwrap(), 1000);
        assert_eq!(owner("/home/test/.local/bin").unwrap(), 1000);
        for path in [
            "/usr/bin-old",
            "/usr/bin/sub",
            "/other/usr/bin",
            "usr/bin",
            "/bin",
        ] {
            assert!(owner(path).is_err(), "{path}");
        }
    }

    #[test]
    fn rpm_preflight_checks_every_executable_in_place() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let folder = dir.path();
        let owner = rustix::process::geteuid().as_raw();
        for bin in EXECUTABLES {
            let path = folder.join(bin);
            fs::write(&path, b"")?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        }
        check_executables(folder, owner)?;
        if owner != 0 {
            assert!(check_executables(folder, 0).is_err());
        }
        for bin in EXECUTABLES {
            let path = folder.join(bin);
            for mode in [0o644, 0o775, 0o757] {
                fs::set_permissions(&path, fs::Permissions::from_mode(mode))?;
                assert!(check_executables(folder, owner).is_err());
            }
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
            let moved = folder.join("other");
            fs::rename(&path, &moved)?;
            assert!(check_executables(folder, owner).is_err());
            std::os::unix::fs::symlink(&moved, &path)?;
            assert!(check_executables(folder, owner).is_err());
            fs::remove_file(&path)?;
            fs::create_dir(&path)?;
            assert!(check_executables(folder, owner).is_err());
            fs::remove_dir(&path)?;
            fs::rename(&moved, &path)?;
        }
        Ok(())
    }
}
