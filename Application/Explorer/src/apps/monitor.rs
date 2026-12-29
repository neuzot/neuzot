use super::{catalog, model::AppEntry};
#[cfg(feature = "service")]
use super::appimage;
use crate::paths;
use notify::{Event, EventKind, RecursiveMode, Watcher};
use std::{path::PathBuf, sync::mpsc, time::Duration};

// Watch a parent while a package tree (e.g. the first Flatpak export) is missing.
fn listen(dirs: Vec<PathBuf>) -> notify::Result<(notify::RecommendedWatcher, mpsc::Receiver<()>)> {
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
    std::thread::spawn(move || loop {
        let listener = listen(dirs.clone());
        if !on_change() {
            return;
        }
        match listener {
            Ok((_watcher, rx)) => {
                if rx.recv().is_err() {
                    break;
                }
                while rx.recv_timeout(Duration::from_millis(150)).is_ok() {}
            }
            Err(e) => {
                eprintln!("[apps] watch: {e}");
                std::thread::sleep(Duration::from_secs(10));
            }
        }
    });
}

pub fn watch_apps(send: impl Fn(Vec<AppEntry>) -> bool + Send + 'static) {
    let entries = paths::data_home().join("applications");
    let _ = std::fs::create_dir_all(&entries);
    watch(catalog::collect_data_dirs("applications"), move || {
        send(catalog::load_desktop_apps())
    });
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
