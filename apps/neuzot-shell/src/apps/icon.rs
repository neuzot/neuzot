use std::path::{Path, PathBuf};

use super::catalog::collect_data_dirs;

pub fn resolve_icon_path(icon_name: &str, icon_theme: &str) -> Option<PathBuf> {
    let icon_name = icon_name.trim();
    if icon_name.is_empty() {
        return None;
    }

    let direct = Path::new(icon_name);
    if direct.is_absolute() && direct.is_file() {
        return Some(direct.to_path_buf());
    }

    let mut themes: Vec<String> = Vec::new();
    let mut push_theme = |t: &str| {
        if !t.is_empty() && !themes.iter().any(|x| x == t) {
            themes.push(t.to_string());
        }
    };
    push_theme(icon_theme);
    if let Some(base) = icon_theme.strip_suffix("-dark") {
        push_theme(base);
    }
    push_theme("breeze-dark");
    push_theme("breeze");
    push_theme("Adwaita");
    push_theme("hicolor");

    let icon_roots = collect_data_dirs("icons");

    let sizes = [
        "scalable", "48x48", "64x64", "32x32", "128x128", "256x256", "512x512", "24x24", "16x16",
    ];
    let categories = [
        "apps",
        "categories",
        "places",
        "devices",
        "actions",
        "mimetypes",
        "status",
    ];
    let exts = ["svg", "png"];

    for theme in &themes {
        for root in &icon_roots {
            let theme_dir = root.join(theme);
            if !theme_dir.is_dir() {
                continue;
            }
            for size in &sizes {
                for cat in &categories {
                    let dir = theme_dir.join(size).join(cat);
                    if !dir.is_dir() {
                        continue;
                    }
                    for ext in &exts {
                        let candidate = dir.join(format!("{icon_name}.{ext}"));
                        if candidate.is_file() {
                            return Some(candidate);
                        }
                    }
                }
            }
        }
    }

    let pixmaps = Path::new("/usr/share/pixmaps");
    for ext in &exts {
        let candidate = pixmaps.join(format!("{icon_name}.{ext}"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let exact_pixmap = pixmaps.join(icon_name);
    if exact_pixmap.is_file() {
        return Some(exact_pixmap);
    }

    None
}
