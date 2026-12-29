//! Shared Explorer operations. The provider and the native Drawer adapter
//! use the same desktop IDs, history store and filesystem identity checks.
#[cfg(any(feature = "service", feature = "host"))]
use neuzot_config::paths;

#[cfg(any(feature = "service", feature = "host"))]
pub mod apps;
pub mod files;
pub mod attachment;
#[cfg(feature = "host")]
pub mod pane;
pub mod preview;
pub mod transport;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Apps,
    Files,
}

pub use neuzot_explorer_protocol::{BUS, VIEW};

#[cfg(any(feature = "service", feature = "host"))]
fn start(mut command: std::process::Command) -> std::io::Result<()> {
    use std::process::Stdio;
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    std::thread::spawn(move || { let _ = child.wait(); });
    Ok(())
}
