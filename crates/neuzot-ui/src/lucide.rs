//! Embedded Lucide SVG icon registry and HiDPI `resvg` rasterizer.
//!
//! Lucide icons are compiled directly into the binary via `include_str!`
//! so there is zero runtime filesystem dependency. Each icon uses
//! `stroke="currentColor"` and is tinted to the requested RGBA color before
//! rasterization into premultiplied RGBA8 pixels for `GlassRenderer`.

use glyphon::Color;

pub fn svg_source(name: &str) -> Option<&'static str> {
    match name {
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
