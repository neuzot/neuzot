//! Explicit local cutover. "prepare" never writes service or portal settings.
//! The journal is durable before any change to the running session.
mod files;
mod host;
#[cfg(test)]
mod tests;

use crate::secrets::vault;
use files::{Change, Layout, publish};
use host::{Desktop, Supervisor};
use neuzot_shell_common::paths;
use serde::{Deserialize, Serialize};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

const UNIT: &str = "neuzot-keyhub-secrets.service";
const OLD: &str = "oo7-daemon.service";
const OLD_PORTAL: &str = "oo7-portal.service";
const FRONTEND: &str = "xdg-desktop-portal.service";

fn fail(message: &'static str) -> io::Error {
    io::Error::other(message)
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
enum Phase {
    Preparing,
    Prepared,
    Refreshing(u64),
    Switching,
    Active,
    Restoring,
    RolledBack,
}

#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq)]
enum Owner {
    Oo7,
    KeyHub,
    None,
}

#[derive(Serialize, Deserialize)]
struct Journal {
    phase: Phase,
    previous: Owner,
    restart_frontend: bool,
    restore_portal: bool,
    changes: Vec<Change>,
}

impl Journal {
    fn path(layout: &Layout) -> PathBuf {
        layout.root().join("transition.json")
    }

    fn load(layout: &Layout) -> io::Result<Self> {
        let file = vault::private_file(&Self::path(layout), false)?;
        if file.metadata()?.len() > 4 * 1024 * 1024 {
            return Err(fail("Oversized transition journal"));
        }
        Ok(serde_json::from_reader(file)?)
    }

    fn save(&mut self, layout: &Layout, phase: Phase) -> io::Result<()> {
        self.phase = phase;
        publish(&Self::path(layout), &serde_json::to_vec(self)?, true)
    }
}

fn verify_snapshot(layout: &Layout, previous: Owner) -> io::Result<()> {
    let original = layout.data.join("keyrings/v1");
    if previous == Owner::None {
        if layout.data.join("keyrings").try_exists()? {
            return Err(fail("Existing keyring data prevents an empty setup"));
        }
        return Ok(());
    }
    if previous != Owner::Oo7 {
        return Err(fail("Unknown previous service"));
    }
    if snapshot(&original)? != snapshot(&layout.root().join("oo7-backup"))? {
        return Err(fail(
            "oo7 changed since preparation. Keep oo7 active and refresh the snapshot",
        ));
    }
    Ok(())
}

fn snapshot(dir: &Path) -> io::Result<std::collections::BTreeMap<String, [u8; 32]>> {
    use std::{
        io::Read,
        os::unix::fs::{MetadataExt, OpenOptionsExt},
    };
    if !dir.symlink_metadata()?.is_dir() {
        return Err(fail("Not a keyring directory"));
    }
    let mut entries = std::collections::BTreeMap::new();
    let mut remaining = 64 * 1024 * 1024;
    for entry in dir.read_dir()? {
        let entry = entry?;
        let file = fs::File::options()
            .read(true)
            .custom_flags(
                (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
            )
            .open(entry.path())?;
        let meta = file.metadata()?;
        if !meta.is_file()
            || meta.nlink() != 1
            || meta.uid() != rustix::process::geteuid().as_raw()
            || meta.mode() & 0o022 != 0
        {
            return Err(fail("Unsafe keyring entry"));
        }
        let mut bytes = Vec::new();
        file.take(remaining + 1).read_to_end(&mut bytes)?;
        remaining = remaining
            .checked_sub(bytes.len() as u64)
            .ok_or_else(|| fail("Keyring exceeds import limit"))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| fail("Invalid keyring entry"))?;
        entries.insert(name, openssl::sha::sha256(&bytes));
    }
    if !entries.contains_key("login.keyring") {
        return Err(fail("Missing login keyring"));
    }
    Ok(entries)
}

fn prepare(layout: &Layout, host: &impl Supervisor, previous: Owner) -> io::Result<()> {
    host.expect(previous)?;
    if previous == Owner::None {
        verify_snapshot(layout, previous)?;
    }
    let mut job = if Journal::path(layout).try_exists()? {
        let record = Journal::load(layout)?;
        if !matches!(record.phase, Phase::Preparing | Phase::Prepared)
            || record.previous != previous
        {
            return Err(fail(
                "Another transition already exists. Inspect its status first",
            ));
        }
        record
    } else {
        if layout.credential().try_exists()?
            || layout.root().join("vault").try_exists()?
            || layout.root().join("oo7-backup").try_exists()?
        {
            return Err(fail("Existing credentials or vault. Refusing to overwrite"));
        }
        let record = Journal {
            phase: Phase::Preparing,
            previous,
            restart_frontend: false,
            restore_portal: false,
            changes: layout.plan()?,
        };
        publish(&Journal::path(layout), &serde_json::to_vec(&record)?, false)?;
        record
    };
    layout.check(&job.changes, false)?;
    if !layout.credential().try_exists()? {
        host.provision(layout)?;
    }
    if !layout.root().join("vault").try_exists()? {
        host.initialize(layout, previous)?;
    }
    host.verify(layout)?;
    verify_snapshot(layout, previous)?;
    host.expect(previous)?;
    job.save(layout, Phase::Prepared)?;
    println!("Prepared and verified. No service settings changed.");
    Ok(())
}

/// Explicitly retain the complete previous snapshot before re-importing. A
/// crash during either rename can be resumed with the same archive ID.
fn refresh(layout: &Layout, host: &impl Supervisor) -> io::Result<()> {
    let mut job = Journal::load(layout)?;
    if job.previous != Owner::Oo7 || host.active(UNIT)? {
        return Err(fail("Refresh requires the original oo7 service"));
    }
    host.expect(Owner::Oo7)?;
    let changes = layout.plan()?;
    let root = layout.root();
    let id = match job.phase {
        Phase::Preparing | Phase::Prepared | Phase::RolledBack => {
            let mut bytes = [0; 8];
            openssl::rand::rand_bytes(&mut bytes).map_err(|_| fail("No archive identifier"))?;
            let id = u64::from_ne_bytes(bytes);
            if root.join(format!("archive-{id:016x}")).try_exists()? {
                return Err(fail("Archive already exists"));
            }
            job.save(layout, Phase::Refreshing(id))?;
            id
        }
        Phase::Refreshing(id) => id,
        _ => {
            return Err(fail(
                "Roll back an active or interrupted cutover before refreshing",
            ));
        }
    };
    let lock = vault::private_file(&root.join("writer.lock"), true)?;
    lock.try_lock()
        .map_err(|_| fail("Cannot archive a vault in use"))?;
    let archive = root.join(format!("archive-{id:016x}"));
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&archive)?;
    let meta = archive.symlink_metadata()?;
    vault::check_owner(&meta)?;
    if !meta.is_dir() {
        return Err(fail("Unsafe archive directory"));
    }
    for name in ["vault", "oo7-backup"] {
        let source = root.join(name);
        if source.try_exists()? {
            rustix::fs::renameat_with(
                rustix::fs::CWD,
                source,
                rustix::fs::CWD,
                archive.join(name),
                rustix::fs::RenameFlags::NOREPLACE,
            )?;
        }
    }
    fs::File::open(&archive)?.sync_all()?;
    fs::File::open(&root)?.sync_all()?;
    job.changes = changes;
    job.save(layout, Phase::Preparing)?;
    drop(lock);
    println!("Previous encrypted files retained in {}", archive.display());
    prepare(layout, host, Owner::Oo7)
}

fn activate(layout: &Layout, host: &impl Supervisor) -> io::Result<()> {
    let mut job = Journal::load(layout)?;
    if !matches!(job.phase, Phase::Prepared | Phase::RolledBack) {
        return Err(fail("Expected a prepared transition"));
    }
    host.expect(job.previous)?;
    host.verify(layout)?;
    layout.check(&job.changes, false)?;
    if job.changes != layout.plan()? {
        return Err(fail(
            "Installation paths or portal defaults changed since preparation",
        ));
    }
    verify_snapshot(layout, job.previous)?;
    job.restart_frontend = host.active(FRONTEND)?;
    job.restore_portal = host.active(OLD_PORTAL)?;
    if host.active(UNIT)? {
        return Err(fail("KeyHub unit already active"));
    }
    job.save(layout, Phase::Switching)?;
    let result = (|| -> io::Result<()> {
        layout.install(&job.changes, false)?;
        layout.switching(true)?;
        host.control("daemon-reload", "")?;
        host.control("enable", UNIT)?;
        if job.restore_portal {
            host.control("stop", OLD_PORTAL)?;
        }
        if job.previous == Owner::Oo7 {
            host.control("stop", OLD)?;
        }
        host.expect(Owner::None)?;
        // The original daemon has now flushed and exited. Close the race with
        // writes made between the preflight snapshot and the stop operation.
        verify_snapshot(layout, job.previous)?;
        layout.install(&job.changes, true)?;
        layout.switching(false)?;
        host.control("start", UNIT)?;
        host.expect(Owner::KeyHub)?;
        if job.restart_frontend {
            host.control("restart", FRONTEND)?;
            host.check_portal()?;
        }
        job.save(layout, Phase::Active)
    })();
    if let Err(err) = result {
        rollback(layout, host).map_err(|_| fail("Cutover interrupted. Resolve file conflicts and retry transition rollback --confirm"))?;
        return Err(err);
    }
    println!("KeyHub is active. The original keyring and backup are retained.");
    Ok(())
}

fn rollback(layout: &Layout, host: &impl Supervisor) -> io::Result<()> {
    let mut job = Journal::load(layout)?;
    if job.phase == Phase::RolledBack {
        return host.expect(job.previous);
    }
    if !matches!(
        job.phase,
        Phase::Switching | Phase::Active | Phase::Restoring
    ) {
        return Err(fail("No active or interrupted cutover to restore"));
    }
    layout.check(&job.changes, true)?;
    job.save(layout, Phase::Restoring)?;
    layout.switching(true)?;
    layout.disarm(&job.changes)?;
    if layout.installed() {
        host.control("daemon-reload", "")?;
        if host.active(UNIT)? {
            host.control("stop", UNIT)?;
        }
        host.control("disable", UNIT)?;
    }
    layout.restore(&job.changes)?;
    layout.switching(false)?;
    host.control("daemon-reload", "")?;
    if job.previous == Owner::Oo7 {
        host.control("start", OLD)?;
    }
    if job.restore_portal {
        host.control("start", OLD_PORTAL)?;
    }
    if job.restart_frontend {
        host.control("restart", FRONTEND)?;
    }
    host.expect(job.previous)?;
    job.save(layout, Phase::RolledBack)?;
    println!("Previous configuration restored. New KeyHub data remains separate.");
    Ok(())
}

fn reseal(
    layout: &Layout,
    password: &[u8],
    seal: impl FnOnce(&[u8]) -> io::Result<Vec<u8>>,
) -> io::Result<()> {
    use std::io::Read;
    // Opening the existing file validates the recovery passphrase and holds
    // the writer lock. Never rewrite the vault or restart another service.
    let _guard = vault::Vault::load(layout.root(), password)?;
    let encrypted = seal(password)?;
    let path = layout.credential();
    let exists = path.try_exists()?;
    if exists {
        let mut old = Vec::new();
        vault::private_file(&path, false)?
            .take(65537)
            .read_to_end(&mut old)?;
        if old.len() > 65536 {
            return Err(fail("Unexpected credential size"));
        }
        let backup = layout.root().join(format!(
            "credential-{}-{}.encrypted",
            vault::now(),
            std::process::id()
        ));
        publish(&backup, &old, false)?;
    }
    publish(&path, &encrypted, exists)?;
    println!("KeyHub credential resealed. Vault and running services unchanged.");
    Ok(())
}

pub fn command(args: &[String]) -> io::Result<()> {
    let layout = Layout {
        data: paths::data_home(),
        config: paths::config_home(),
        runtime: paths::runtime_dir(),
        bin: env::current_exe()?,
    };
    if args == ["status"] {
        if Journal::path(&layout).try_exists()? {
            let job = Journal::load(&layout)?;
            println!(
                "Transition: {:?}. Previous provider: {:?}.",
                job.phase, job.previous
            );
        } else {
            println!("No KeyHub transition prepared.");
        }
        return Ok(());
    }
    let action = match args {
        [op] if op == "prepare" => "prepare",
        [op, opt] if op == "prepare" && opt == "--empty" => "empty",
        [op, flag]
            if flag == "--confirm"
                && matches!(op.as_str(), "activate" | "rollback" | "refresh" | "reseal") =>
        {
            op.as_str()
        }
        _ => {
            return Err(fail(
                "Usage: transition status | prepare [--empty] | refresh --confirm | activate --confirm | rollback --confirm | reseal --confirm",
            ));
        }
    };
    layout.validate()?;
    let _lock = layout.guard()?;
    let host = Desktop;
    if action == "rollback" {
        return rollback(&layout, &host);
    }
    if action == "reseal" {
        return host::recover(&layout);
    }
    host.preflight(&layout)?;
    match action {
        "refresh" => refresh(&layout, &host),
        "activate" => activate(&layout, &host),
        "empty" => prepare(&layout, &host, Owner::None),
        _ => prepare(&layout, &host, Owner::Oo7),
    }
}
