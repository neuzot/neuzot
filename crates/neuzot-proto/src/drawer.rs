//! Drawer socket naming shared by blocking and asynchronous IPC clients.
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Explicit overrides target just one listener. Only a default address may
/// fall back to a pre-upgrade drawer, and only before any command is sent.
pub fn socket_paths(
    runtime: &Path,
    current: Option<OsString>,
    legacy: Option<OsString>,
) -> (PathBuf, Option<PathBuf>) {
    if let Some(path) = [current, legacy].into_iter().flatten().find(|s| !s.is_empty()) {
        return (path.into(), None);
    }
    (
        runtime.join("neuzot-drawer.sock"),
        Some(runtime.join("rice-shell.sock")),
    )
}
