//! Shared Explorer operations. The provider and the native Drawer adapter
//! use the same desktop IDs, history store and filesystem identity checks.
use neuzot_config::paths;

pub mod apps;
pub mod files;
pub mod attachment;
pub mod pane;
pub mod preview;
pub mod transport;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Apps,
    Files,
}

pub use neuzot_explorer_protocol::{BUS, VIEW};

fn start(mut command: std::process::Command) -> std::io::Result<()> {
    use std::process::Stdio;
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    std::thread::spawn(move || { let _ = child.wait(); });
    Ok(())
}
