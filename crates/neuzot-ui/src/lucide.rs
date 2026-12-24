//! Embedded Lucide SVG icon registry and HiDPI `resvg` rasterizer.
//!
//! Lucide icons are compiled directly into the binary via `include_str!`
//! so there is zero runtime filesystem dependency. Each icon uses
//! `stroke="currentColor"` and is tinted to the requested RGBA color before
//! rasterization into premultiplied RGBA8 pixels for `GlassRenderer`.

use glyphon::Color;

// Simple line icons share the same stroke, tint and view box as the bundled set.
macro_rules! outline {
    ($body:literal) => {
        Some(concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round" stroke-linecap="round">"#,
            $body,
            "</svg>"
        ))
    };
}

pub fn svg_source(name: &str) -> Option<&'static str> {
    match name {
        "bold" => outline!(r#"<path stroke-width="3" d="M6 4h8a4 4 0 0 1 0 8H6zm0 8h9a4 4 0 0 1 0 8H6z"/>"#),
        "italic" => outline!(r#"<path d="M10 4h10M4 20h10M15 4 9 20"/>"#),
        "strikethrough" => outline!(r#"<path d="M17 6c-1-3-11-4-11 1 0 3 4 4 6 5m6 4c0 5-10 6-12 2M3 12h18"/>"#),
        "square-code" => outline!(r#"<rect x="3" y="3" width="18" height="18" rx="2"/><path d="m10 8-4 4 4 4m4-8 4 4-4 4"/>"#),
        "code" => outline!(r#"<path d="m8 6-6 6 6 6m8-12 6 6-6 6"/>"#),
        "heading" => outline!(r#"<path d="M5 4v16M19 4v16M5 12h14"/>"#),
        "ellipsis" => outline!(r#"<path stroke-width="3.5" d="M5 12h.01M12 12h.01M19 12h.01"/>"#),
        "gift" => outline!(r#"<rect x="3" y="8" width="18" height="4" rx="1"/><path d="M5 12v9h14v-9M12 8v13M12 8C3 9 4 2 7 3c2 0 4 2 5 5Zm0 0c9 1 8-6 5-5-2 0-4 2-5 5Z"/>"#),
        "wallet" => outline!(r#"<path d="M20 8V5H5a2 2 0 0 0 0 4h16v11H5a2 2 0 0 1-2-2V7"/><path d="M21 13h-5v3h5"/>"#),
        "gauge" => outline!(r#"<path d="M4 19a10 10 0 1 1 16 0M12 14l5-6"/><circle cx="12" cy="14" r="1"/>"#),
        "chart-line" => outline!(r#"<path d="M3 3v15a3 3 0 0 0 3 3h15M7 14l4-5 4 3 6-8"/>"#),
        "activity" => outline!(r#"<path d="M2 12h5l3-9 4 18 3-9h5"/>"#),
        "chart-bar" => outline!(r#"<path d="M3 3v15a3 3 0 0 0 3 3h15M7 6h9M7 11h14M7 16h6"/>"#),
        "chart-pie" => outline!(r#"<path d="M10 3a9 9 0 1 0 11 11H10ZM14 2v8h8a10 10 0 0 0-8-8Z"/>"#),
        "history" => outline!(r#"<path d="M3 3v6h6M3 9a9 9 0 1 1 0 6m9-8v5l3 2"/>"#),
        "grid-dots" => outline!(r#"<path stroke-width="3.5" d="M5 5h.01M12 5h.01M19 5h.01M5 12h.01M12 12h.01M19 12h.01M5 19h.01M12 19h.01M19 19h.01"/>"#),
        "git-branch" => outline!(r#"<path d="M6 3v12m3 3a9 9 0 0 0 9-9"/><circle cx="6" cy="18" r="3"/><circle cx="18" cy="6" r="3"/>"#),
        "cpu" => outline!(r#"<rect x="5" y="5" width="14" height="14" rx="2"/><path d="M9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3m14-6h3m-3 6h3M9 9h6v6H9Z"/>"#),
        "home" => outline!(r#"<path d="m3 10 9-7 9 7v10a1 1 0 0 1-1 1h-5v-8H9v8H4a1 1 0 0 1-1-1Z"/>"#),
        "layout-grid" => outline!(r#"<rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/><rect x="14" y="14" width="7" height="7" rx="1"/>"#),
        "list" => outline!(r#"<path d="M8 6h13M8 12h13M8 18h13M3 6h.01M3 12h.01M3 18h.01"/>"#),
        "folder" => outline!(r#"<path d="M2 7V6a2 2 0 0 1 2-2h5l3 3h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2Z"/>"#),
        "file" => outline!(r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8Zm0 0v6h6"/>"#),
        "folder-plus" => outline!(r#"<path d="M2 7V6a2 2 0 0 1 2-2h5l3 3h8a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2ZM9 13h6m-3-3v6"/>"#),
        "file-plus" => outline!(r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8Zm0 0v6h6M9 14h6m-3-3v6"/>"#),
        "link" => outline!(r#"<path d="m9 15 6-6m-3-3 2-2a4.25 4.25 0 0 1 6 6l-3 3m-5 5-2 2a4.25 4.25 0 0 1-6-6l3-3"/>"#),
        "pencil" => outline!(r#"<path d="m3 21 1-5L17 3a2 2 0 0 1 3 0l1 1a2 2 0 0 1 0 3L8 20Zm12-16 4 4"/>"#),
        "refresh-cw" => outline!(r#"<path d="M21 4v6h-6m6 0a9 9 0 0 0-17-2M3 20v-6h6m-6 0a9 9 0 0 0 17 2"/>"#),
        "eye" => outline!(r#"<path d="M2 12C7 2 17 2 22 12 17 22 7 22 2 12Z"/><circle cx="12" cy="12" r="3"/>"#),
        "eye-off" => outline!(r#"<path d="m3 3 18 18M9 5.1A11 11 0 0 1 12 5c4.5 0 8.1 3.3 10 7a16 16 0 0 1-2.7 3.7M6 6.5A16 16 0 0 0 2 12c1.9 3.7 5.5 7 10 7a10 10 0 0 0 5.5-1.6m-7.6-7.5a3 3 0 0 0 4.2 4.2"/>"#),
        "chevron-left" => outline!(r#"<path d="m15 6-6 6 6 6"/>"#),
        "minus" => outline!(r#"<path d="M5 12h14"/>"#),
        "plus" => outline!(r#"<path d="M5 12h14M12 5v14"/>"#),
        "chevron-right" => outline!(r#"<path d="m9 6 6 6-6 6"/>"#),
        "external-link" => outline!(r#"<path d="M14 3h7v7m0-7L11 13m-1-8H5a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-5"/>"#),
        "arrow-up" => Some(include_str!("../assets/icons/lucide/arrow-up.svg")),
        "check" => Some(include_str!("../assets/icons/lucide/check.svg")),
        "chevron-up" => Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 15 6-6 6 6"/></svg>"#,
        ),
        "chevron-down" => Some(include_str!("../assets/icons/lucide/chevron-down.svg")),
        "clipboard-paste" => Some(include_str!("../assets/icons/lucide/clipboard-paste.svg")),
        "clipboard" => Some(include_str!("../assets/icons/lucide/clipboard.svg")),
        "command" => Some(include_str!("../assets/icons/lucide/command.svg")),
        "copy" => Some(include_str!("../assets/icons/lucide/copy.svg")),
        "globe" => Some(include_str!("../assets/icons/lucide/globe.svg")),
        "menu" => Some(include_str!("../assets/icons/lucide/menu.svg")),
        "panel-left" => Some(include_str!("../assets/icons/lucide/panel-left.svg")),
        "panel-right" => Some(include_str!("../assets/icons/lucide/panel-right.svg")),
        "paperclip" => Some(include_str!("../assets/icons/lucide/paperclip.svg")),
        "search" => Some(include_str!("../assets/icons/lucide/search.svg")),
        "sliders-horizontal" => Some(include_str!(
            "../assets/icons/lucide/sliders-horizontal.svg"
        )),
        "sparkles" => Some(include_str!("../assets/icons/lucide/sparkles.svg")),
        "square" => Some(include_str!("../assets/icons/lucide/square.svg")),
        "terminal" => Some(include_str!("../assets/icons/lucide/terminal.svg")),
        "trash" => Some(include_str!("../assets/icons/lucide/trash.svg")),
        "x" => Some(include_str!("../assets/icons/lucide/x.svg")),
        // Inline Lucide 24x24 icons (stroke="currentColor", stroke-width="2")
        "zap" => Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 14a1 1 0 0 1-.78-1.63l9.9-10.2a.5.5 0 0 1 .86.46l-1.92 6.02A1 1 0 0 0 13 10h7a1 1 0 0 1 .78 1.63l-9.9 10.2a.5.5 0 0 1-.86-.46l1.92-6.02A1 1 0 0 0 11 14z"/></svg>"#,
        ),
        "scissors" => Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="6" cy="6" r="3"/><path d="M8.12 8.12 12 12"/><path d="M20 4 8.12 15.88"/><circle cx="6" cy="18" r="3"/><path d="M14.8 14.8 20 20"/></svg>"#,
        ),
        "star" => Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="12 2 15.09 8.26 22 9.27 17 14.14 18.18 21.02 12 17.77 5.82 21.02 7 14.14 2 9.27 8.91 8.26 12 2"/></svg>"#,
        ),
        "layers" => Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="12 2 2 7 12 12 22 7 12 2"/><polyline points="2 17 12 22 22 17"/><polyline points="2 12 12 17 22 12"/></svg>"#,
        ),
        "calendar" => outline!(r#"<rect x="3" y="5" width="18" height="16" rx="2"/><path d="M16 3v4M8 3v4M3 11h18"/>"#),
        "sun" => outline!(r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M2 12h2m16 0h2M4.93 4.93l1.41 1.41m11.32 11.32 1.41 1.41M4.93 19.07l1.41-1.41M17.66 6.34l1.41-1.41"/>"#),
        "moon" => outline!(r#"<path d="M20.9 13.35A9 9 0 0 1 10.65 3.1a9 9 0 1 0 10.25 10.25Z"/>"#),
        "bell" => Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9"/><path d="M10.3 21a1.94 1.94 0 0 0 3.4 0"/></svg>"#,
        ),
        "play" => Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="6 3 20 12 6 21 6 3"/></svg>"#,
        ),
        "pause" => Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="14" y="4" width="4" height="16" rx="1"/><rect x="6" y="4" width="4" height="16" rx="1"/></svg>"#,
        ),
        "skip-back" => Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="19 20 9 12 19 4 19 20"/><line x1="5" x2="5" y1="19" y2="5"/></svg>"#,
        ),
        "skip-forward" => Some(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><polygon points="5 4 15 12 5 20 5 4"/><line x1="19" x2="19" y1="5" y2="19"/></svg>"#,
        ),
        _ => None,
    }
}

#[inline]
pub fn color_to_u32(c: Color) -> u32 {
    let [r, g, b, a] = c.as_rgba();
    ((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | (a as u32)
}

pub fn rasterize_lucide(
    name: &str,
    target_px: u32,
    color_rgba: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    let raw = svg_source(name)?;
    let target_px = target_px.clamp(8, 256);
    let r = ((color_rgba >> 24) & 0xFF) as u8;
    let g = ((color_rgba >> 16) & 0xFF) as u8;
    let b = ((color_rgba >> 8) & 0xFF) as u8;
    let a = (color_rgba & 0xFF) as u8;

    let hex = format!("#{r:02x}{g:02x}{b:02x}");
    let tinted = raw.replace("currentColor", &hex);
    let opt = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_str(&tinted, &opt).ok()?;
    let size = tree.size();
    let scale =
        (target_px as f32 / size.width().max(1.0)).min(target_px as f32 / size.height().max(1.0));
    let tx = (target_px as f32 - size.width() * scale) * 0.5;
    let ty = (target_px as f32 - size.height() * scale) * 0.5;
    let transform = resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(tx, ty);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(target_px, target_px)?;
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    let mut rgba = pixmap.take();
    if a < 255 {
        let af = a as u16;
        for ch in rgba.as_chunks_mut::<4>().0.iter_mut() {
            ch[0] = ((ch[0] as u16 * af + 127) / 255) as u8;
            ch[1] = ((ch[1] as u16 * af + 127) / 255) as u8;
            ch[2] = ((ch[2] as u16 * af + 127) / 255) as u8;
            ch[3] = ((ch[3] as u16 * af + 127) / 255) as u8;
        }
    }
    Some((target_px, target_px, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_embedded_lucide_icons_rasterize_cleanly() {
        const ALL: &[&str] = &[
            "layout-grid",
            "list",
            "folder",
            "arrow-up",
            "check",
            "chevron-down",
            "chevron-up",
            "clipboard-paste",
            "clipboard",
            "command",
            "copy",
            "globe",
            "menu",
            "panel-left",
            "panel-right",
            "paperclip",
            "search",
            "sliders-horizontal",
            "sparkles",
            "square",
            "terminal",
            "trash",
            "x",
            "zap",
            "scissors",
            "star",
            "layers",
            "bell",
            "calendar",
            "sun",
            "moon",
            "play",
            "pause",
            "skip-back",
            "skip-forward",
        ];
        let col = color_to_u32(Color::rgba(0xEB, 0xDB, 0xB2, 0xC0));
        for &name in ALL {
            let (w, h, rgba) = rasterize_lucide(name, 24, col)
                .unwrap_or_else(|| panic!("failed to rasterize lucide icon: {name}"));
            assert_eq!((w, h), (24, 24));
            assert_eq!(rgba.len(), 24 * 24 * 4);
            assert!(
                rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0),
                "lucide icon {name} rendered completely transparent"
            );
        }
        assert!(rasterize_lucide("nonexistent-icon", 24, col).is_none());
    }
}
