use super::catalog;
#[cfg(feature = "service")]
use {super::appimage, crate::paths};
use notify::{Event, EventKind, RecursiveMode, Watcher};
use std::{path::PathBuf, sync::mpsc, time::Duration};

type Listener = (notify::RecommendedWatcher, mpsc::Receiver<()>);

// Watch a parent while a package tree (e.g. the first Flatpak export) is missing.
fn listen(dirs: Vec<PathBuf>) -> notify::Result<Listener> {
    let (tx, rx) = mpsc::sync_channel(1);
    let targets = dirs.clone();
    let mut watcher = notify::recommended_watcher(move |e: notify::Result<Event>| {
        if e.map_or(true, |e| {
            e.need_rescan()
                || (!matches!(e.kind, EventKind::Access(_))
                    && e.paths.iter().any(|p| {
                        targets.iter().any(|dir| {
                            dir.starts_with(p)
                                || (p.parent() == Some(dir)
                                    && p.extension().is_some_and(|ext| {
                                        ext == "desktop" || ext.eq_ignore_ascii_case("appimage")
                                    }))
                        })
                    }))
        }) {
            let _ = tx.try_send(());
        }
    })?;
    for dir in dirs {
        if let Some(parent) = dir.ancestors().find(|p| p.is_dir()) {
            watcher.watch(parent, RecursiveMode::NonRecursive)?;
        }
    }
    Ok((watcher, rx))
}

/// Metadata extraction can run several subprocesses. It must never delay
/// indexing existing desktop entries or the first response to a search.
fn watch(dirs: Vec<PathBuf>, mut on_change: impl FnMut() -> bool + Send + 'static) {
    std::thread::spawn(move || {
        let mut refresh = true;
        loop {
            let listener = listen(dirs.clone());
            // A broken watcher must not keep Explorer awake with periodic
            // requests. Refresh once on recovery for events we may have missed.
            if (refresh || listener.is_ok()) && !on_change() {
                return;
            }
            match listener {
                Ok((_watcher, rx)) => {
                    if rx.recv().is_err() {
                        break;
                    }
                    while rx.recv_timeout(Duration::from_millis(150)).is_ok() {}
                    refresh = true;
                }
                Err(e) => {
                    eprintln!("[apps] watch: {e}");
                    refresh = false;
                    std::thread::sleep(Duration::from_secs(10));
                }
            }
        }
    });
}

/// Register before requesting the first snapshot. This worker never reads entries.
#[cfg(feature = "host")]
pub(super) fn watch_catalog(refresh: impl FnMut() -> bool + Send + 'static) {
    watch(catalog::collect_data_dirs("applications"), refresh);
}

/// The service drains its pending invalidation *before* serving a snapshot.
/// Two independent debounced rescans could return the old list to the host.
#[cfg(feature = "service")]
pub struct CatalogWatch(Option<Listener>);

#[cfg(feature = "service")]
impl CatalogWatch {
    pub fn arm() -> Self {
        Self(listen(catalog::collect_data_dirs("applications")).ok())
    }

    pub fn changed(&mut self) -> bool {
        if let Some((_, pending)) = &self.0
            && matches!(pending.try_recv(), Err(mpsc::TryRecvError::Empty))
        {
            return false;
        }
        // Follow newly created directory trees and retry a failed watcher.
        // Arm first so changes during the scan trigger another refresh.
        *self = Self::arm();
        true
    }
}

#[cfg(feature = "service")]
pub fn watch_appimages() {
    let images = paths::home_dir().join("Applications");
    let entries = paths::data_home().join("applications");
    let _ = std::fs::create_dir_all(&images);
    let _ = std::fs::create_dir_all(&entries);
    watch(vec![images.clone()], move || {
        if let Err(e) = appimage::sync(&images, &entries) {
            eprintln!("[apps] AppImage registration: {e}");
        }
        true
    });
}
