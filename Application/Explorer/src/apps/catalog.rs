use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::paths;

use super::launch::{ExecParse, parse_exec};
use super::model::AppEntry;

/// Use the same ordered roots for directory notifications and desktop IDs.
pub fn collect_data_roots() -> Vec<PathBuf> {
    let mut roots = vec![
        paths::data_home(),
        paths::home_dir().join(".local/share/flatpak/exports/share"),
        PathBuf::from("/var/lib/flatpak/exports/share"),
    ];
    let dirs = std::env::var_os("XDG_DATA_DIRS").filter(|dirs| !dirs.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    for dir in std::env::split_paths(&dirs) {
        if dir.is_absolute() && !roots.contains(&dir) {
            roots.push(dir);
        }
    }
    roots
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
            if let Some(app) = parse_desktop_file(&p) {
                apps.push(app);
            }
        }
    }

    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

fn parse_desktop_file(path: &Path) -> Option<AppEntry> {
    let content = fs::read_to_string(path).ok()?;
    // A malformed entry must not make the entire D-Bus string array invalid.
    if content.contains('\0') { return None; }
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
    let exec_bin = extract_exec_bin(&exec_argv);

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

// Preserve token boundaries: re-splitting a joined command can turn part of
// a quoted environment value into a public alias. Never parse fallback text.
fn extract_exec_bin(argv: &[String]) -> String {
    let Some((first, args)) = argv.split_first() else { return String::new() };
    let program = if Path::new(first).file_name().is_some_and(|name| name == "env") {
        // Only recognize simple env assignments. Do not guess which option
        // arguments are values when the wrapper uses more complex syntax.
        args.iter().find(|arg| arg.starts_with('-') || !arg.contains('=')).unwrap_or(first)
    } else {
        first
    };
    if program.starts_with('-') || program.contains('=') { return String::new(); }
    Path::new(program).file_name().and_then(|name| name.to_str()).unwrap_or_default().into()
}
