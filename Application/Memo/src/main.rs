//! Open the memo tab via Drawer IPC or query settings without a live desktop.
use std::{env, io, os::unix::process::CommandExt, process::Command};

fn main() -> io::Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    if !args.is_empty() {
        return neuzot_memo::settings_cli(&args);
    }
    let drawer = env::current_exe()?.with_file_name("neuzot-drawer");
    Err(Command::new(drawer).args(["ipc", "tab", "memo"]).exec())
}
