//! Resolve only installed desktop entries. A client-supplied identifier is
//! neither a command nor a path. Let GIO interpret the installed launcher.
use super::valid_id;
use std::{
    collections::HashSet,
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
};
use tracing::warn;

const MAX_LAUNCHES: usize = 32;
const MAX_ENTRY: u64 = 256 * 1024;

struct App {
    path: PathBuf,
    id: String,
    class: Option<String>,
}

fn data_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    if let Some(data) = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home.as_ref().map(|p| p.join(".local/share")))
    {
        roots.push(data);
    }
    if let Some(home) = home {
        roots.push(home.join(".local/share/flatpak/exports/share"));
    }
    roots.push(PathBuf::from("/var/lib/flatpak/exports/share"));
    let dirs = env::var_os("XDG_DATA_DIRS")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    roots.extend(env::split_paths(&dirs).filter(|p| p.is_absolute()));
    roots
}

fn entry(path: &Path, id: String) -> Option<App> {
    if !path.is_file() {
        return None;
    }
    let mut contents = String::new();
    fs::File::open(path)
        .ok()?
        .take(MAX_ENTRY + 1)
        .read_to_string(&mut contents)
        .ok()?;
    if contents.len() as u64 > MAX_ENTRY {
        return None;
    }
    let mut main = false;
    let mut application = false;
    let mut executable = false;
    let mut class = None;
    for line in contents.lines().map(str::trim) {
        if line.starts_with('[') {
            main = line == "[Desktop Entry]";
        } else if main {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "Type" => application = value == "Application",
                "Exec" => executable = !value.is_empty(),
                "DBusActivatable" if value == "true" => executable = true,
                "Hidden" | "NoDisplay" | "Terminal" if value.eq_ignore_ascii_case("true") => {
                    return None
                }
                "StartupWMClass" if valid_id(value) => class = Some(value.to_owned()),
                _ => {}
            }
        }
    }
    (application && executable).then(|| App {
        path: path.to_owned(),
        id,
        class,
    })
}

fn catalog(roots: Vec<PathBuf>) -> Vec<App> {
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for root in roots {
        let Ok(entries) = fs::read_dir(root.join("applications")) else {
            continue;
        };
        for item in entries.flatten() {
            let path = item.path();
            if path.extension().is_none_or(|ext| ext != "desktop") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            // A hidden user override must still shadow a system entry.
            if valid_id(id) && seen.insert(id.to_owned()) {
                if let Some(app) = entry(&path, id.to_owned()) {
                    apps.push(app);
                }
            }
        }
    }
    apps
}

fn resolve<'a>(apps: &'a [App], id: &str) -> Option<&'a App> {
    if let Some(app) = apps.iter().find(|a| a.id == id) {
        return Some(app);
    }
    let mut matches = apps.iter().filter(|a| {
        a.id.eq_ignore_ascii_case(id)
            || a.class
                .as_ref()
                .is_some_and(|class| class.eq_ignore_ascii_case(id))
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn launch_list<'a>(apps: &'a [App], ids: &[String], running: &[String]) -> Vec<&'a Path> {
    let mut seen: HashSet<_> = running
        .iter()
        .filter_map(|id| resolve(apps, id))
        .map(|app| &app.id)
        .collect();
    ids.iter()
        .filter_map(|id| resolve(apps, id))
        // Browsers and single-instance apps often restore their own windows.
        // The two system terminals create one fresh shell per activation.
        .filter(|app| matches!(app.id.as_str(), "foot" | "kitty") || seen.insert(&app.id))
        .take(MAX_LAUNCHES)
        .map(|a| a.path.as_path())
        .collect()
}

pub(super) fn restore(ids: Vec<String>, running: Vec<String>, socket: String, x11: Option<u32>) {
    if ids.is_empty() {
        return;
    }
    let result = thread::Builder::new()
        .name("session-launch".into())
        .spawn(move || {
            let apps = catalog(data_roots());
            for path in launch_list(&apps, &ids, &running) {
                let mut cmd = Command::new("/usr/bin/gio");
                cmd.arg("launch")
                    .arg(path)
                    .env("WAYLAND_DISPLAY", &socket)
                    .env_remove("WAYLAND_SOCKET")
                    .env_remove("XDG_ACTIVATION_TOKEN")
                    .env_remove("DESKTOP_STARTUP_ID")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                if let Some(display) = x11 {
                    cmd.env("DISPLAY", format!(":{display}"));
                } else {
                    cmd.env_remove("DISPLAY");
                }
                match cmd.spawn() {
                    Ok(child) => super::super::reap_in_background(child),
                    Err(err) => warn!(%err, "Could not start desktop launcher"),
                }
            }
        });
    if let Err(err) = result {
        warn!(%err, "Session launcher unavailable");
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::PrivateDir;
    use super::*;

    fn install(root: &Path, id: &str, more: &str) {
        let apps = root.join("applications");
        fs::create_dir_all(&apps).unwrap();
        fs::write(
            apps.join(format!("{id}.desktop")),
            format!("[Desktop Entry]\nName=Demo\nType=Application\nExec=example %U\n{more}\n"),
        )
        .unwrap();
    }

    #[test]
    fn user_mask_and_ambiguous_classes_block_unintended_launches() {
        let user = PrivateDir::new();
        let system = PrivateDir::new();
        install(&user.0, "masked", "Hidden=true");
        install(&system.0, "masked", "StartupWMClass=MaskedProgram");
        install(&system.0, "terminal", "Terminal=true");
        install(&system.0, "internal", "NoDisplay=true");
        install(&system.0, "oversized", &" ".repeat(MAX_ENTRY as usize));
        install(&system.0, "org.example.One", "StartupWMClass=Shared");
        install(&system.0, "org.example.Two", "StartupWMClass=Shared");
        install(
            &system.0,
            "org.example.Editor",
            "StartupWMClass=My Editor\n[Desktop Action Other]\nStartupWMClass=Bad",
        );
        let apps = catalog(vec![user.0.clone(), system.0.clone()]);
        for id in [
            "masked",
            "MaskedProgram",
            "terminal",
            "internal",
            "oversized",
            "Shared",
            "Bad",
            "sh",
            "../other",
        ] {
            assert!(resolve(&apps, id).is_none(), "{id}");
        }
        assert_eq!(
            resolve(&apps, "my editor").unwrap().id,
            "org.example.Editor"
        );
        assert_eq!(
            resolve(&apps, "org.example.One").unwrap().id,
            "org.example.One"
        );
    }

    #[test]
    fn one_activation_per_launcher_except_bounded_fresh_terminals() {
        let dir = PrivateDir::new();
        install(&dir.0, "org.example.Browser", "StartupWMClass=Browser");
        install(&dir.0, "foot", "");
        let apps = catalog(vec![dir.0.clone()]);
        let ids = [
            "Browser",
            "org.example.Browser",
            "foot",
            "foot",
            "uninstalled",
        ]
        .map(str::to_owned);
        assert_eq!(launch_list(&apps, &ids, &[]).len(), 3);
        assert_eq!(launch_list(&apps, &ids, &["Browser".into()]).len(), 2);
        assert_eq!(
            launch_list(&apps, &vec!["foot".into(); 128], &[]).len(),
            MAX_LAUNCHES
        );
    }
}
