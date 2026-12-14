//! Simulate the supervisor, including failures between file and service changes.
//! This suite never contacts systemd, the user's bus, the TPM or login keyring.
use super::*;
use std::{
    cell::{Cell, RefCell},
    os::unix::fs::symlink,
};

const ORIGINAL: &str = "# preserve\n[preferred]\ndefault=neuzot;wlr\norg.freedesktop.impl.portal.Secret=oo7\norg.freedesktop.impl.portal.Settings=neuzot\n";

#[derive(Copy, Clone, PartialEq, Eq)]
enum Fault {
    No,
    Stale,
    Start,
    Portal,
}

struct Fake {
    owner: Cell<Owner>,
    portal: Cell<bool>,
    fault: Cell<Fault>,
    source: PathBuf,
    trace: RefCell<Vec<String>>,
}
impl Supervisor for Fake {
    fn active(&self, unit: &str) -> io::Result<bool> {
        Ok(match unit {
            OLD_PORTAL => self.portal.get(),
            UNIT => self.owner.get() == Owner::KeyHub,
            FRONTEND => true,
            _ => self.owner.get() == Owner::Oo7,
        })
    }
    fn control(&self, action: &str, unit: &str) -> io::Result<()> {
        self.trace.borrow_mut().push(format!("{action} {unit}"));
        match (action, unit) {
            ("start", UNIT) if self.fault.get() == Fault::Start => {
                return Err(fail("start failed"));
            }
            ("start", UNIT) => {
                self.expect(Owner::None)?;
                self.owner.set(Owner::KeyHub);
            }
            ("stop", UNIT) => self.owner.set(Owner::None),
            ("start", OLD) => self.owner.set(Owner::Oo7),
            ("stop", OLD) => {
                let data = self.source.ancestors().nth(3).unwrap();
                assert!(!data.join("neuzot/keyhub/enabled").exists());
                assert!(
                    data.parent()
                        .unwrap()
                        .join("runtime/neuzot-keyhub-switching")
                        .exists()
                );
                assert!(
                    !data
                        .join("dbus-1/services/org.freedesktop.secrets.service")
                        .exists()
                );
                self.owner.set(Owner::None);
                if self.fault.get() == Fault::Stale {
                    fs::write(&self.source, b"last-write")?;
                }
            }
            ("stop", OLD_PORTAL) => self.portal.set(false),
            ("start", OLD_PORTAL) => self.portal.set(true),
            ("enable" | "disable", UNIT) | ("daemon-reload", "") | ("restart", FRONTEND) => {}
            _ => panic!("Unexpected operation {action} {unit}"),
        }
        Ok(())
    }
    fn provision(&self, layout: &Layout) -> io::Result<()> {
        publish(&layout.credential(), b"synthetic-encrypted-blob", false)
    }
    fn initialize(&self, layout: &Layout, previous: Owner) -> io::Result<()> {
        if previous == Owner::Oo7 {
            publish(
                &layout.root().join("oo7-backup/login.keyring"),
                &fs::read(&self.source)?,
                false,
            )?;
        }
        publish(&layout.root().join("vault"), b"synthetic-vault", false)
    }
    fn verify(&self, layout: &Layout) -> io::Result<()> {
        assert!(layout.root().join("vault").is_file() && layout.credential().is_file());
        Ok(())
    }
    fn expect(&self, provider: Owner) -> io::Result<()> {
        if self.owner.get() != provider {
            return Err(fail("wrong provider"));
        }
        Ok(())
    }
    fn check_portal(&self) -> io::Result<()> {
        if self.fault.get() == Fault::Portal {
            return Err(fail("portal failed"));
        }
        Ok(())
    }
}

fn selection(layout: &Layout) -> PathBuf {
    layout.config.join("xdg-desktop-portal/neuzot-portals.conf")
}

fn fixture() -> (tempfile::TempDir, Layout, Fake) {
    let dir = tempfile::tempdir().unwrap();
    let layout = Layout {
        runtime: dir.path().join("runtime"),
        data: dir.path().join("data"),
        config: dir.path().join("config"),
        bin: dir.path().join("bin/neuzot-keyhub"),
    };
    publish(&selection(&layout), ORIGINAL.as_bytes(), false).unwrap();
    let source = layout.data.join("keyrings/v1/login.keyring");
    publish(&source, b"encrypted-original", false).unwrap();
    let host = Fake {
        owner: Cell::new(Owner::Oo7),
        portal: Cell::new(true),
        source,
        fault: Cell::new(Fault::No),
        trace: RefCell::default(),
    };
    drop(layout.guard().unwrap());
    (dir, layout, host)
}

fn restored(layout: &Layout, host: &Fake) {
    assert_eq!(Journal::load(layout).unwrap().phase, Phase::RolledBack);
    assert_eq!(host.owner.get(), Owner::Oo7);
    assert!(host.portal.get() && !layout.installed());
    assert_eq!(fs::read_to_string(selection(layout)).unwrap(), ORIGINAL);
    assert!(!layout.root().join("enabled").exists());
    assert!(
        !layout
            .data
            .join("dbus-1/services/org.freedesktop.secrets.service")
            .exists()
    );
    assert!(layout.root().join("oo7-backup/login.keyring").is_file());
}

#[test]
fn reversible_opt_in_preserves_preferences_and_new_data() {
    let (_dir, layout, host) = fixture();
    let _lock = layout.guard().unwrap();
    assert!(layout.guard().is_err());
    prepare(&layout, &host, Owner::Oo7).unwrap();
    assert!(host.trace.borrow().is_empty() && !layout.installed());
    assert_eq!(fs::read_to_string(selection(&layout)).unwrap(), ORIGINAL);
    assert!(!layout.root().join("enabled").exists());
    activate(&layout, &host).unwrap();
    assert_eq!(host.owner.get(), Owner::KeyHub);
    assert!(!host.portal.get());
    assert!(layout.root().join("enabled").exists());
    let config = fs::read_to_string(selection(&layout)).unwrap();
    assert_eq!(
        config,
        ORIGINAL.replace("Secret=oo7", "Secret=neuzot-keyhub")
    );
    let unit = fs::read_to_string(layout.config.join("systemd/user").join(UNIT)).unwrap();
    assert!(unit.contains("BusName=org.freedesktop.secrets") && !unit.contains('@'));
    assert!(unit.contains("LoadCredentialEncrypted=neuzot-keyhub.password:"));
    assert!(!unit.contains("synthetic"));
    assert!(activate(&layout, &host).is_err());
    fs::write(layout.root().join("vault"), b"new-encrypted-data").unwrap();
    rollback(&layout, &host).unwrap();
    rollback(&layout, &host).unwrap();
    restored(&layout, &host);
    assert_eq!(
        fs::read(layout.root().join("vault")).unwrap(),
        b"new-encrypted-data"
    );
    assert_eq!(fs::read(&host.source).unwrap(), b"encrypted-original");
}

#[test]
fn restores_service_on_late_write_start_or_portal_failure() {
    for fault in [Fault::Stale, Fault::Start, Fault::Portal] {
        let (_dir, layout, host) = fixture();
        prepare(&layout, &host, Owner::Oo7).unwrap();
        host.fault.set(fault);
        assert!(activate(&layout, &host).is_err());
        restored(&layout, &host);
        if fault == Fault::Stale {
            assert_eq!(fs::read(&host.source).unwrap(), b"last-write");
            assert!(!host.trace.borrow().contains(&format!("start {UNIT}")));
        }
    }
}

#[test]
fn conflicts_are_detected_before_service_changes() {
    let (_dir, layout, host) = fixture();
    prepare(&layout, &host, Owner::Oo7).unwrap();
    let moved = Layout {
        bin: layout.bin.with_file_name("other-version"),
        ..layout.clone()
    };
    assert!(activate(&moved, &host).is_err());
    fs::write(&host.source, b"changed").unwrap();
    assert!(activate(&layout, &host).is_err());
    fs::write(&host.source, b"encrypted-original").unwrap();
    fs::write(selection(&layout), "edited").unwrap();
    assert!(activate(&layout, &host).is_err());
    assert!(host.trace.borrow().is_empty());
    fs::write(selection(&layout), ORIGINAL).unwrap();
    activate(&layout, &host).unwrap();
    fs::write(selection(&layout), "new edits").unwrap();
    assert!(rollback(&layout, &host).is_err());
    assert_eq!(host.owner.get(), Owner::KeyHub);
    assert_eq!(fs::read_to_string(selection(&layout)).unwrap(), "new edits");
}

#[test]
fn interrupted_install_is_recoverable_and_symlinks_are_refused() {
    let (_dir, layout, host) = fixture();
    symlink(&host.source, layout.root().join("enabled")).unwrap();
    assert!(prepare(&layout, &host, Owner::Oo7).is_err());
    fs::remove_file(layout.root().join("enabled")).unwrap();
    prepare(&layout, &host, Owner::Oo7).unwrap();
    let mut job = Journal::load(&layout).unwrap();
    job.save(&layout, Phase::Switching).unwrap();
    layout.install(&job.changes[..2], false).unwrap();
    rollback(&layout, &host).unwrap();
    restored(&layout, &host);
}

#[test]
fn empty_setup_refuses_existing_source_and_restores_absent_override() {
    let (_dir, layout, host) = fixture();
    host.owner.set(Owner::None);
    host.portal.set(false);
    fs::rename(
        selection(&layout),
        layout.config.join("xdg-desktop-portal/portals.conf"),
    )
    .unwrap();
    assert!(prepare(&layout, &host, Owner::None).is_err());
    fs::rename(layout.data.join("keyrings"), layout.data.join("test-away")).unwrap();
    prepare(&layout, &host, Owner::None).unwrap();
    activate(&layout, &host).unwrap();
    assert!(selection(&layout).exists());
    rollback(&layout, &host).unwrap();
    assert!(!selection(&layout).exists());
    assert_eq!(host.owner.get(), Owner::None);
}

#[test]
fn refresh_retains_previous_encrypted_files_and_recovers_partial_import() {
    let (_dir, layout, host) = fixture();
    prepare(&layout, &host, Owner::Oo7).unwrap();
    fs::write(&host.source, b"newer").unwrap();
    assert!(activate(&layout, &host).is_err());
    refresh(&layout, &host).unwrap();
    let archive = fs::read_dir(layout.root())
        .unwrap()
        .filter_map(Result::ok)
        .find(|e| e.file_name().to_string_lossy().starts_with("archive-"))
        .unwrap()
        .path();
    assert_eq!(fs::read(archive.join("vault")).unwrap(), b"synthetic-vault");
    assert_eq!(
        fs::read(archive.join("oo7-backup/login.keyring")).unwrap(),
        b"encrypted-original"
    );
    assert_eq!(
        fs::read(layout.root().join("oo7-backup/login.keyring")).unwrap(),
        b"newer"
    );
    assert!(host.trace.borrow().is_empty());
    // Crash after preserving the original backup but before the vault write.
    let mut job = Journal::load(&layout).unwrap();
    job.save(&layout, Phase::Preparing).unwrap();
    fs::rename(
        layout.root().join("vault"),
        layout.root().join("test-aside"),
    )
    .unwrap();
    refresh(&layout, &host).unwrap();
    activate(&layout, &host).unwrap();
    assert!(refresh(&layout, &host).is_err());
    rollback(&layout, &host).unwrap();
    assert!(!layout.runtime.join("neuzot-keyhub-switching").exists());
    restored(&layout, &host);
}

#[test]
fn systemd_can_load_the_generated_user_unit_offline() {
    let (dir, layout, host) = fixture();
    fs::create_dir_all(layout.bin.parent().unwrap()).unwrap();
    fs::copy("/usr/bin/true", &layout.bin).unwrap();
    prepare(&layout, &host, Owner::Oo7).unwrap();
    activate(&layout, &host).unwrap();
    // An offline parser invocation in the lab. No session manager is started.
    let output = std::process::Command::new("/usr/bin/systemd-analyze")
        .args([
            "--user",
            "--man=no",
            "--generators=no",
            "--recursive-errors=no",
            "verify",
        ])
        .arg(layout.config.join("systemd/user").join(UNIT))
        .env_clear()
        .env("HOME", dir.path())
        .env("XDG_CONFIG_HOME", &layout.config)
        .env("XDG_RUNTIME_DIR", &layout.runtime)
        .env("PATH", "/usr/bin")
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent-keyhub-bus",
        )
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn reseal_needs_the_original_password_and_never_rewrites_the_vault() {
    let (_dir, layout, host) = fixture();
    let password = b"fixture-passphrase";
    let vault = vault::Vault::create(layout.root(), password, |_, _| Ok(())).unwrap();
    host.provision(&layout).unwrap();
    let before = fs::read(layout.root().join("vault")).unwrap();
    let never = |_: &[u8]| -> io::Result<Vec<u8>> { panic!("unexpected sealing") };
    assert!(reseal(&layout, password, never).is_err());
    drop(vault);
    assert!(reseal(&layout, b"wrong", never).is_err());
    assert!(reseal(&layout, password, |_| Err(fail("TPM unavailable"))).is_err());
    assert_eq!(
        fs::read(layout.credential()).unwrap(),
        b"synthetic-encrypted-blob"
    );
    reseal(&layout, password, |_| Ok(b"new-synthetic-blob".to_vec())).unwrap();
    assert_eq!(
        fs::read(layout.credential()).unwrap(),
        b"new-synthetic-blob"
    );
    let backups: Vec<_> = fs::read_dir(layout.root())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().ends_with(".encrypted"))
        .collect();
    assert_eq!(backups.len(), 1);
    assert_eq!(
        fs::read(backups[0].path()).unwrap(),
        b"synthetic-encrypted-blob"
    );
    assert_eq!(fs::read(layout.root().join("vault")).unwrap(), before);
    assert!(host.trace.borrow().is_empty());
}
