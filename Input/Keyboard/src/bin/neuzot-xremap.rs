//! Start the optional keyboard remapper with the same ordered paths as Drawer.
use neuzot_keyboard::xremap;
use std::{env, io, os::unix::process::CommandExt, path::PathBuf, process::Command};

fn main() -> io::Result<()> {
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("Expected an absolute HOME"))?;
    let root = xremap::config_dir();
    let files = xremap::rule_paths(&root)?;
    if files.is_empty() {
        eprintln!("No xremap rules in {}", root.display());
        return Ok(());
    }
    // Mouse owns pointer input. Never feed its virtual events back into xremap.
    Err(Command::new(home.join(".local/bin/xremap"))
        .args(["--ignore", "neuzot-mouse-out"])
        .args(["--ignore", "neuzot-virtual-wheel"])
        .args(["--ignore", "Ulanzi Dial Keyboard"])
        .args(["--ignore", "Neuzot Dial Keyboard"])
        .args(["--allow-launch", "true", "--watch=config,device"])
        .args(files)
        .exec())
}
