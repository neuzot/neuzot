//! Open the memo editor through the installed drawer's regular IPC client.
use std::{env, io, os::unix::process::CommandExt, process::Command};

fn main() -> io::Result<()> {
    let drawer = env::current_exe()?.with_file_name("neuzot-drawer");
    Err(Command::new(drawer).args(["ipc", "tab", "memo"]).exec())
}
