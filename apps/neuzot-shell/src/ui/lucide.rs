//! Embedded Lucide SVG icon registry and HiDPI `resvg` rasterizer.
//!
//! All 19 Lucide icons are compiled directly into the binary via `include_str!`
//! so there is zero runtime filesystem dependency. Each icon uses
//! `stroke="currentColor"` and is tinted to the requested RGBA color before
//! rasterization into premultiplied RGBA8 pixels for `GlassRenderer`.

use glyphon::Color;

pub fn svg_source(name: &str) -> Option<&'static str> {
    match name {
        "arrow-up" => Some(include_str!("../../assets/icons/lucide/arrow-up.svg")),
        "check" => Some(include_str!("../../assets/icons/lucide/check.svg")),
        "chevron-down" => Some(include_str!("../../assets/icons/lucide/chevron-down.svg")),
        "clipboard-paste" => Some(include_str!("../../assets/icons/lucide/clipboard-paste.svg")),
        "clipboard" => Some(include_str!("../../assets/icons/lucide/clipboard.svg")),
        "command" => Some(include_str!("../../assets/icons/lucide/command.svg")),
        "copy" => Some(include_str!("../../assets/icons/lucide/copy.svg")),
        "globe" => Some(include_str!("../../assets/icons/lucide/globe.svg")),
        "menu" => Some(include_str!("../../assets/icons/lucide/menu.svg")),
        "panel-left" => Some(include_str!("../../assets/icons/lucide/panel-left.svg")),
        "panel-right" => Some(include_str!("../../assets/icons/lucide/panel-right.svg")),
        "paperclip" => Some(include_str!("../../assets/icons/lucide/paperclip.svg")),
        "search" => Some(include_str!("../../assets/icons/lucide/search.svg")),
        "sliders-horizontal" => Some(include_str!(
            "../../assets/icons/lucide/sliders-horizontal.svg"
        )),
        "sparkles" => Some(include_str!("../../assets/icons/lucide/sparkles.svg")),
        "square" => Some(include_str!("../../assets/icons/lucide/square.svg")),
        "terminal" => Some(include_str!("../../assets/icons/lucide/terminal.svg")),
        "trash" => Some(include_str!("../../assets/icons/lucide/trash.svg")),
        "x" => Some(include_str!("../../assets/icons/lucide/x.svg")),
        _ => None,
    }
}

#[inline]
pub fn color_to_u32(c: Color) -> u32 {
    let [r, g, b, a] = c.as_rgba();
    ((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | (a as u32)
}

pub fn rasterize_lucide(name: &str, target_px: u32, color_rgba: u32) -> Option<(u32, u32, Vec<u8>)> {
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
    let scale = (target_px as f32 / size.width().max(1.0))
        .min(target_px as f32 / size.height().max(1.0));
    let tx = (target_px as f32 - size.width() * scale) * 0.5;
    let ty = (target_px as f32 - size.height() * scale) * 0.5;
    let transform = resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(tx, ty);
    let mut pixmap = resvg::tiny_skia::Pixmap::new(target_px, target_px)?;
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    let mut rgba = pixmap.take();
    if a < 255 {
        let af = a as u16;
        for ch in rgba.chunks_exact_mut(4) {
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
        ];
        let col = color_to_u32(Color::rgba(0xEB, 0xDB, 0xB2, 0xC0));
        for &name in ALL {
            let (w, h, rgba) = rasterize_lucide(name, 24, col)
                .unwrap_or_else(|| panic!("failed to rasterize lucide icon: {name}"));
            assert_eq!((w, h), (24, 24));
            assert_eq!(rgba.len(), 24 * 24 * 4);
            assert!(
                rgba.chunks_exact(4).any(|px| px[3] > 0),
                "lucide icon {name} rendered completely transparent"
            );
        }
        assert!(rasterize_lucide("nonexistent-icon", 24, col).is_none());
    }
}
