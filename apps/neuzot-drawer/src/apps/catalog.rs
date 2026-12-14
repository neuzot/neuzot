use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::paths;

use super::launch::{ExecParse, parse_exec};
use super::model::AppEntry;

/// XDG user data, then Flatpak user/system exports, then distro packages.
/// Earlier roots win when two `.desktop` files share the same display name.
pub fn collect_data_roots() -> Vec<PathBuf> {
    vec![
        paths::data_home(),
        paths::home_dir().join(".local/share/flatpak/exports/share"),
        PathBuf::from("/var/lib/flatpak/exports/share"),
        PathBuf::from("/usr/local/share"),
        PathBuf::from("/usr/share"),
    ]
}

pub fn collect_data_dirs(subdir: &str) -> Vec<PathBuf> {
    collect_data_roots()
        .into_iter()
        .map(|root| root.join(subdir))
        .collect()
}

pub fn load_desktop_apps() -> Vec<AppEntry> {
    let roots = collect_data_roots();
    load_desktop_apps_from_roots(&roots)
}

pub(super) fn load_desktop_apps_from_roots(roots: &[PathBuf]) -> Vec<AppEntry> {
    let mut seen_ids = HashSet::new();
    let mut apps = Vec::new();

    for root in roots {
        let dir = root.join("applications");
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|s| s.to_str()) != Some("desktop") {
                continue;
            }
            let Some(file_id) = p.file_stem().and_then(|s| s.to_str()).map(str::to_string) else {
                continue;
            };
            // XDG Desktop Entry spec: an earlier directory's entry (even Hidden/NoDisplay)
            // shadows identically named entries in lower-priority directories.
            if !seen_ids.insert(file_id) {
                continue;
            }
            if let Some(app) = parse_desktop_file(&p, root) {
                apps.push(app);
            }
        }
    }

    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

fn parse_desktop_file(path: &Path, source_root: &Path) -> Option<AppEntry> {
    let content = fs::read_to_string(path).ok()?;
    let mut in_desktop_entry = false;
    let mut name = None;
    let mut local_name = String::new();
    let mut generic_parts: Vec<String> = Vec::new();
    let mut exec = None;
    let mut comment = String::new();
    let mut comment_ko = String::new();
    let mut keyword_parts: Vec<String> = Vec::new();
    let mut icon = String::new();
    let mut startup_wm_class = String::new();
    let mut no_display = false;
    let mut hidden = false;
    let mut terminal = false;
    let mut is_app = true;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_desktop_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_desktop_entry {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "Type" => {
                if val != "Application" {
                    is_app = false;
                }
            }
            "NoDisplay" => no_display = val.eq_ignore_ascii_case("true"),
            "Hidden" => hidden = val.eq_ignore_ascii_case("true"),
            "Terminal" => terminal = val.eq_ignore_ascii_case("true"),
            "Name" if name.is_none() => name = Some(val.to_string()),
            "Name[ko]" | "Name[ko_KR]" if local_name.is_empty() => local_name = val.to_string(),
            "GenericName" | "GenericName[ko]" | "GenericName[ko_KR]" if !val.is_empty() => {
                generic_parts.push(val.to_string());
            }
            "Exec" if exec.is_none() => exec = Some(val.to_string()),
            "Comment" if comment.is_empty() => comment = val.to_string(),
            "Comment[ko]" | "Comment[ko_KR]" if comment_ko.is_empty() => {
                comment_ko = val.to_string();
            }
            "Keywords" | "Keywords[ko]" | "Keywords[ko_KR]" | "Categories" if !val.is_empty() => {
                keyword_parts.push(val.replace(';', " "));
            }
            "StartupWMClass" => startup_wm_class = val.to_string(),
            "Icon" if icon.is_empty() => icon = val.to_string(),
            _ => {}
        }
    }

    if !is_app || no_display || hidden {
        return None;
    }

    let name = name?;
    let exec_raw = exec?;
    if exec_raw.trim().is_empty() {
        return None;
    }

    let (mut exec_argv, mut exec_clean) = match parse_exec(&exec_raw) {
        ExecParse::Argv(argv) => {
            let clean = argv.join(" ");
            (argv, clean)
        }
        ExecParse::Fallback(cmd) => (Vec::new(), cmd),
    };
    if exec_clean.is_empty() {
        return None;
    }

    if !comment_ko.is_empty() && comment_ko != comment {
        keyword_parts.push(comment_ko);
    }
    let generic_name = generic_parts.join(" ");
    let keywords = keyword_parts.join(" ");
    let exec_bin = extract_exec_bin(&exec_clean);

    // XDG Desktop Entry `Terminal=true`: wrap TUI apps (e.g. btop, nvtop) in kitty
    // so they open in a visible terminal instead of exiting immediately with null stdio.
    if terminal && exec_bin != "kitty" {
        if !exec_argv.is_empty() {
            let mut wrapped = Vec::with_capacity(exec_argv.len() + 2);
            wrapped.push("kitty".to_string());
            wrapped.push("-e".to_string());
            wrapped.extend(exec_argv);
            exec_argv = wrapped;
        }
        exec_clean = format!("kitty -e {exec_clean}");
    }
    let id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&name)
        .to_string();

    Some(AppEntry {
        id,
        desktop_file: path.to_path_buf(),
        source_root: source_root.to_path_buf(),
        name,
        local_name,
        generic_name,
        exec: exec_clean,
        exec_argv,
        exec_bin,
        comment,
        keywords,
        icon,
        startup_wm_class,
    })
}

fn extract_exec_bin(exec: &str) -> String {
    for tok in exec.split_whitespace() {
        let cleaned = tok.trim_matches(|c| c == '"' || c == '\'');
        if cleaned.is_empty() || cleaned == "env" || cleaned.contains('=') {
            continue;
        }
        return Path::new(cleaned)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(cleaned)
            .to_string();
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collect_data_dirs_prefers_user_data_then_flatpak_then_usr_share() {
        assert_eq!(
            collect_data_dirs("applications"),
            vec![
                paths::data_home().join("applications"),
                paths::home_dir().join(".local/share/flatpak/exports/share/applications"),
                PathBuf::from("/var/lib/flatpak/exports/share/applications"),
                PathBuf::from("/usr/local/share/applications"),
                PathBuf::from("/usr/share/applications"),
            ]
        );
    }

    #[test]
    fn hidden_override_in_higher_priority_root_shadows_system_entry() {
        let base =
            std::env::temp_dir().join(format!("rice-shell-catalog-test-{}", std::process::id()));
        let user_apps = base.join("user/applications");
        let sys_apps = base.join("sys/applications");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&user_apps).unwrap();
        fs::create_dir_all(&sys_apps).unwrap();

        fs::write(
            sys_apps.join("systemsettings.desktop"),
            "[Desktop Entry]\nType=Application\nName=System Settings\nExec=systemsettings\n",
        )
        .unwrap();
        fs::write(
            sys_apps.join("kitty.desktop"),
            "[Desktop Entry]\nType=Application\nName=kitty\nExec=kitty\n",
        )
        .unwrap();
        fs::write(
            user_apps.join("systemsettings.desktop"),
            "[Desktop Entry]\nHidden=true\n",
        )
        .unwrap();

        let apps = load_desktop_apps_from_roots(&[base.join("user"), base.join("sys")]);
        let ids: Vec<&str> = apps.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, vec!["kitty"]);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn terminal_true_desktop_entry_wraps_exec_in_kitty_and_keeps_exec_bin() {
        let base = std::env::temp_dir().join(format!(
            "rice-shell-catalog-term-test-{}",
            std::process::id()
        ));
        let sys_apps = base.join("sys/applications");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&sys_apps).unwrap();

        fs::write(
            sys_apps.join("btop.desktop"),
            "[Desktop Entry]\nType=Application\nName=btop++\nExec=btop\nTerminal=true\n",
        )
        .unwrap();

        let apps = load_desktop_apps_from_roots(&[base.join("sys")]);
        assert_eq!(apps.len(), 1);
        let btop = &apps[0];
        assert_eq!(btop.exec_bin, "btop");
        assert_eq!(btop.exec_argv, vec!["kitty", "-e", "btop"]);
        assert_eq!(btop.exec, "kitty -e btop");

        let _ = fs::remove_dir_all(&base);
    }
}
