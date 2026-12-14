use super::{AppEntry, appimage, catalog};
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

pub fn watch_apps(send: impl Fn(Vec<AppEntry>) -> bool + Send + 'static) {
    std::thread::spawn(move || {
        let images = paths::home_dir().join("Applications");
        let entries = paths::data_home().join("applications");
        let mut dirs = catalog::collect_data_dirs("applications");
        dirs.push(images.clone());
        loop {
            let _ = std::fs::create_dir_all(&images);
            let _ = std::fs::create_dir_all(&entries);
            // Arm before scanning to catch changes during discovery.
            let listener = listen(dirs.clone());
            if let Err(e) = appimage::sync(&images, &entries) {
                eprintln!("[apps] AppImage registration: {e}");
            }
            if !send(catalog::load_desktop_apps()) {
                break;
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
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_install_replace_remove() {
        let dir = std::env::temp_dir().join(format!("nz-live-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (_watcher, rx) = listen(vec![dir.clone()]).unwrap();
        let path = dir.join("test.desktop");
        for name in ["Alpha", "Beta", ""] {
            if name.is_empty() {
                std::fs::remove_file(&path).unwrap();
            } else {
                std::fs::write(&path, name).unwrap();
            }
            rx.recv_timeout(Duration::from_secs(2)).unwrap();
            while rx.recv_timeout(Duration::from_millis(20)).is_ok() {}
        }
        std::fs::remove_dir(dir).unwrap();
    }
}
