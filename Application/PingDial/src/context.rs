use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use tiny_skia::Pixmap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppCategory {
    Drawer,
    Browser,
    FileManager,
    Desktop,
    General,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowContext {
    pub window_id: Option<u64>,
    pub app_id: String,
    pub category: AppCategory,
}

impl WindowContext {
    pub fn supports_dial(&self) -> bool {
        self.category == AppCategory::Drawer
            || (self.category == AppCategory::Browser && self.window_id.is_some())
    }
}

pub fn classify_app(app_id: &str) -> AppCategory {
    let id = app_id.trim().to_ascii_lowercase();
    if id.is_empty() {
        return AppCategory::Desktop;
    }

    if neuzot_proto::browser::is_browser(&id) {
        return AppCategory::Browser;
    }

    const FILE_MANAGERS: &[&str] = &["nautilus", "dolphin", "thunar", "nemo", "pcmanfm", "yazi"];
    if FILE_MANAGERS.iter().any(|f| id == *f || id.contains(f)) {
        return AppCategory::FileManager;
    }

    AppCategory::General
}

pub fn format_display_name(app_id: &str, category: AppCategory, lang: neuzot_ui::UiLanguage) -> String {
    if category == AppCategory::Drawer {
        return lang.pick("드로어", "Drawer").into();
    }
    if category == AppCategory::Desktop {
        return lang.pick("바탕화면", "Desktop").into();
    }
    let id = app_id.trim().to_ascii_lowercase();
    match id.as_str() {
        "code" | "code-oss" | "visual-studio-code" => "VS Code".to_string(),
        "firefox" => "Firefox".to_string(),
        "chrome" | "google-chrome" | "chromium" => "Chrome".to_string(),
        "brave" | "brave-browser" => "Brave".to_string(),
        "zen" | "zen-browser" => "Zen".to_string(),
        "kitty" => "Kitty".to_string(),
        "org.gnome.nautilus" | "nautilus" => "Files".to_string(),
        _ => {
            if app_id.trim().is_empty() {
                lang.pick("일반 앱", "App").into()
            } else {
                // Fallback: return the raw app_id (often already human-ish)
                app_id.trim().to_string()
            }
        }
    }
}

pub struct IconCache {
    map: HashMap<String, Option<Pixmap>>,
}

impl IconCache {
    pub fn new() -> Self {
        Self {
            map: HashMap::new(),
        }
    }

    pub fn get_or_load(&mut self, app_id: &str) -> Option<&Pixmap> {
        let key = app_id.trim().to_ascii_lowercase();
        if !self.map.contains_key(&key) {
            let icon = load_icon_for_app_id(&key);
            self.map.insert(key.clone(), icon);
        }
        self.map.get(&key).and_then(|o| o.as_ref())
    }
}

impl Default for IconCache {
    fn default() -> Self {
        Self::new()
    }
}

fn load_icon_for_app_id(app_id: &str) -> Option<Pixmap> {
    if app_id.is_empty() {
        return None;
    }
    let icon_name = resolve_icon_name(app_id)?;
    resolve_icon_path(&icon_name).and_then(|p| decode_icon(&p, 28))
}

fn resolve_icon_name(app_id: &str) -> Option<String> {
    // If the app_id itself is a path to an icon file, accept it.
    let as_path = PathBuf::from(app_id);
    if as_path.is_file() {
        return Some(app_id.to_string());
    }

    let desktop_dirs = desktop_search_dirs();
    let candidates = desktop_id_candidates(app_id);

    for dir in desktop_dirs {
        for name in &candidates {
            let path = dir.join(name);
            if let Some(icon) = parse_icon_from_desktop(&path) {
                return Some(icon);
            }
        }
    }
    // Fallback: use app_id as icon name directly.
    Some(app_id.to_string())
}

fn desktop_id_candidates(app_id: &str) -> Vec<String> {
    let mut out = Vec::new();
    let base = app_id.trim();
    if base.is_empty() {
        return out;
    }
    out.push(format!("{base}.desktop"));
    // Some apps use capitalized or different forms; also try lowercased.
    let lower = base.to_ascii_lowercase();
    if lower != base {
        out.push(format!("{lower}.desktop"));
    }
    // Try last segment after '.' (e.g. org.mozilla.firefox -> firefox.desktop)
    if let Some(last) = base.rsplit('.').next()
        && !last.is_empty()
        && last != base
    {
        out.push(format!("{last}.desktop"));
        let last_lower = last.to_ascii_lowercase();
        if last_lower != last {
            out.push(format!("{last_lower}.desktop"));
        }
    }
    out.sort();
    out.dedup();
    out
}

fn desktop_search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        dirs.push(home.join(".local/share/applications"));
        dirs.push(home.join(".local/share/flatpak/exports/share/applications"));
    }
    dirs.push(PathBuf::from("/usr/share/applications"));
    dirs.push(PathBuf::from("/usr/local/share/applications"));
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
    dirs
}

fn parse_icon_from_desktop(path: &Path) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    let mut in_desktop_entry = false;
    for line in content.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_desktop_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_desktop_entry {
            continue;
        }
        if let Some(rest) = line.strip_prefix("Icon=") {
            let value = rest.trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn resolve_icon_path(icon_name: &str) -> Option<PathBuf> {
    let p = PathBuf::from(icon_name);
    if p.is_absolute() && p.is_file() {
        return Some(p);
    }

    // Try common icon theme locations for PNG/SVG.
    let mut search_roots: Vec<PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        search_roots.push(home.join(".icons"));
        search_roots.push(home.join(".local/share/icons"));
    }
    search_roots.push(PathBuf::from("/usr/share/icons"));
    search_roots.push(PathBuf::from("/usr/share/pixmaps"));

    // Prefer hicolor and Adwaita; fall back to any theme by walking.
    let themes = ["hicolor", "Adwaita", "breeze", "Papirus"];
    let sizes = ["48x48", "64x64", "32x32", "128x128", "scalable"];
    let exts = ["png", "svg"];

    for root in &search_roots {
        // Direct pixmaps match
        if root.ends_with("pixmaps") {
            for ext in &exts {
                let cand = root.join(format!("{icon_name}.{ext}"));
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
        for theme in &themes {
            for size in &sizes {
                for ext in &exts {
                    let sub = if *size == "scalable" {
                        format!("{theme}/scalable/apps/{icon_name}.{ext}")
                    } else {
                        format!("{theme}/{size}/apps/{icon_name}.{ext}")
                    };
                    let cand = root.join(sub);
                    if cand.is_file() {
                        return Some(cand);
                    }
                }
            }
        }
    }

    // Shallow fallback: walk /usr/share/pixmaps and /usr/share/icons/hicolor/*/apps
    for root in &search_roots {
        if let Some(found) = shallow_find_icon(root, icon_name) {
            return Some(found);
        }
    }

    None
}

fn shallow_find_icon(root: &Path, icon_name: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file()
            && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            && stem == icon_name
            && let Some(ext) = path.extension().and_then(|s| s.to_str())
            && (ext == "png" || ext == "svg")
        {
            return Some(path);
        }
    }
    None
}

fn decode_icon(path: &Path, size: u32) -> Option<Pixmap> {
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
    match ext.to_ascii_lowercase().as_str() {
        "svg" => decode_svg(path, size),
        "png" => decode_png(path, size),
        _ => None,
    }
}

fn decode_svg(path: &Path, size: u32) -> Option<Pixmap> {
    let data = fs::read(path).ok()?;
    let opt = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(&data, &opt).ok()?;
    let mut pixmap = Pixmap::new(size, size)?;
    let rtree = resvg::tiny_skia::Pixmap::new(size, size)?;
    // Render with resvg into a resvg pixmap, then copy into tiny_skia pixmap.
    // resvg re-exports tiny_skia; to avoid type mismatch, render via resvg's own pixmap.
    let mut rpix = rtree;
    let svg_size = tree.size();
    let sx = size as f32 / svg_size.width();
    let sy = size as f32 / svg_size.height();
    let scale = sx.min(sy);
    let tx = (size as f32 - svg_size.width() * scale) / 2.0;
    let ty = (size as f32 - svg_size.height() * scale) / 2.0;
    let transform = resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(tx, ty);
    resvg::render(&tree, transform, &mut rpix.as_mut());
    // Copy pixels over (same underlying format: premultiplied RGBA).
    pixmap.data_mut().copy_from_slice(rpix.data());
    Some(pixmap)
}

fn decode_png(path: &Path, size: u32) -> Option<Pixmap> {
    let file = fs::File::open(path).ok()?;
    let decoder = png::Decoder::new(std::io::BufReader::new(file));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let bytes = &buf[..info.buffer_size()];

    let mut src = Pixmap::new(info.width, info.height)?;
    match info.color_type {
        png::ColorType::Rgba => {
            src.data_mut().copy_from_slice(bytes);
        }
        png::ColorType::Rgb => {
            for (i, chunk) in bytes.as_chunks::<3>().0.iter().enumerate() {
                let off = i * 4;
                src.data_mut()[off] = chunk[0];
                src.data_mut()[off + 1] = chunk[1];
                src.data_mut()[off + 2] = chunk[2];
                src.data_mut()[off + 3] = 255;
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for (i, chunk) in bytes.as_chunks::<2>().0.iter().enumerate() {
                let off = i * 4;
                src.data_mut()[off] = chunk[0];
                src.data_mut()[off + 1] = chunk[0];
                src.data_mut()[off + 2] = chunk[0];
                src.data_mut()[off + 3] = chunk[1];
            }
        }
        png::ColorType::Grayscale => {
            for (i, &g) in bytes.iter().enumerate() {
                let off = i * 4;
                src.data_mut()[off] = g;
                src.data_mut()[off + 1] = g;
                src.data_mut()[off + 2] = g;
                src.data_mut()[off + 3] = 255;
            }
        }
        _ => return None,
    }
    // Premultiply alpha for tiny-skia.
    let demoted = src.clone();
    let mut premul = Pixmap::new(info.width, info.height)?;
    for (dst, src_px) in premul.pixels_mut().iter_mut().zip(demoted.pixels().iter()) {
        *dst = *src_px;
    }
    // tiny-skia expects premultiplied; png gives straight alpha. Convert.
    let mut straight = premul;
    for px in straight.pixels_mut() {
        let a = px.alpha() as u16;
        if a == 0 {
            *px = tiny_skia::PremultipliedColorU8::TRANSPARENT;
        } else if a < 255 {
            let r = ((px.red() as u16 * a) / 255) as u8;
            let g = ((px.green() as u16 * a) / 255) as u8;
            let b = ((px.blue() as u16 * a) / 255) as u8;
            *px = tiny_skia::PremultipliedColorU8::from_rgba(r, g, b, a as u8)?;
        }
    }

    // Scale to target size.
    let mut out = Pixmap::new(size, size)?;
    let sx = size as f32 / info.width as f32;
    let sy = size as f32 / info.height as f32;
    let scale = sx.min(sy);
    let tx = (size as f32 - info.width as f32 * scale) / 2.0;
    let ty = (size as f32 - info.height as f32 * scale) / 2.0;
    let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(tx, ty);
    let paint = tiny_skia::PixmapPaint {
        quality: tiny_skia::FilterQuality::Bilinear,
        ..Default::default()
    };
    out.draw_pixmap(0, 0, straight.as_ref(), &paint, transform, None);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_browser_apps() {
        assert_eq!(classify_app("firefox"), AppCategory::Browser);
        assert_eq!(classify_app("Google-chrome"), AppCategory::Browser);
        assert_eq!(classify_app("org.chromium.Chromium"), AppCategory::Browser);
        assert_eq!(classify_app("zen-browser"), AppCategory::Browser);
    }

    #[test]
    fn classify_file_managers() {
        assert_eq!(classify_app("org.gnome.Nautilus"), AppCategory::FileManager);
        assert_eq!(classify_app("dolphin"), AppCategory::FileManager);
        assert_eq!(classify_app("thunar"), AppCategory::FileManager);
    }

    #[test]
    fn classify_desktop_and_general() {
        assert_eq!(classify_app(""), AppCategory::Desktop);
        assert_eq!(classify_app("   "), AppCategory::Desktop);
        assert_eq!(classify_app("kitty"), AppCategory::General);
        assert_eq!(classify_app("code"), AppCategory::General);
    }

    #[test]
    fn format_display_names() {
        use neuzot_ui::UiLanguage;
        assert_eq!(super::format_display_name("", AppCategory::Desktop, UiLanguage::En), "Desktop");
        assert_eq!(super::format_display_name("", AppCategory::Drawer, UiLanguage::En), "Drawer");
        let format_display_name = |id: &str, category| super::format_display_name(id, category, UiLanguage::Ko);
        assert_eq!(format_display_name("", AppCategory::Desktop), "바탕화면");
        assert_eq!(format_display_name("code", AppCategory::General), "VS Code");
        assert_eq!(
            format_display_name("firefox", AppCategory::Browser),
            "Firefox"
        );
        assert_eq!(
            format_display_name("google-chrome", AppCategory::Browser),
            "Chrome"
        );
        assert_eq!(format_display_name("brave", AppCategory::Browser), "Brave");
        assert_eq!(format_display_name("zen", AppCategory::Browser), "Zen");
        assert_eq!(format_display_name("kitty", AppCategory::General), "Kitty");
        assert_eq!(
            format_display_name("something-else", AppCategory::General),
            "something-else"
        );
    }
}
