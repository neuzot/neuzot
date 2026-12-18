//! Mermaid stays outside the Wayland event loop. Run the renderer in a
//! short-lived instance of this binary so even a pathological layout or a
//! native stack overflow cannot bring down the user's editor.
use crate::renderer::RasterImage;
use mermaid_rs_renderer as mermaid;
use neuzot_formats::Diagnostic;
use resvg::{tiny_skia, usvg};
use std::io::{Read, Write};
use std::process::{Command, Stdio};

pub(crate) const ARG: &str = "--memo-render-mermaid";
const INPUT: usize = 16 * 1024;
const MAX_SIDE: u32 = 1536;
const MAX_PIXELS: u32 = 1_200_000;

fn unavailable() -> Diagnostic {
    Diagnostic::new(0, "Mermaid layout failed or exceeded limits")
}

pub(crate) fn render(text: &str, light: bool) -> Result<RasterImage, Diagnostic> {
    if text.len() > INPUT || text.lines().nth(256).is_some() {
        return Err(Diagnostic::new(0, "Mermaid diagram too large"));
    }
    let mut child = Command::new(std::env::current_exe().map_err(|_| unavailable())?)
        .args([ARG, if light { "light" } else { "dark" }])
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| unavailable())?;
    let input = child.stdin.take().unwrap().write_all(text.as_bytes());
    let output = child.wait_with_output().map_err(|_| unavailable())?;
    if input.is_err() || !output.status.success() || output.stdout.len() < 8 {
        return Err(unavailable());
    }
    let mut bytes = output.stdout;
    let width = u32::from_le_bytes(bytes[..4].try_into().unwrap());
    let height = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    bytes.drain(..8);
    if width == 0 {
        return Err(Diagnostic::new(
            (height as usize).min(text.len()),
            String::from_utf8_lossy(&bytes),
        ));
    }
    RasterImage::new(width, height, bytes).ok_or_else(unavailable)
}

pub(crate) fn child(light: bool) -> std::io::Result<()> {
    // Only the helper process changes its own limits. stdin contains data,
    // never flags, paths or executable instructions.
    unsafe {
        libc::alarm(5);
        for (resource, limit) in [
            (libc::RLIMIT_CORE, 0),
            (libc::RLIMIT_CPU, 3),
            (libc::RLIMIT_AS, 1024 * 1024 * 1024),
        ] {
            if libc::setrlimit(
                resource,
                &libc::rlimit {
                    rlim_cur: limit,
                    rlim_max: limit,
                },
            ) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
        }
    }
    let mut text = String::new();
    std::io::stdin()
        .take(INPUT as u64 + 1)
        .read_to_string(&mut text)?;
    let (width, height, bytes) = match rasterize(&text, light) {
        Ok(pixels) => pixels,
        Err(e) => (0, e.offset as u32, e.message.into_bytes()),
    };
    let mut out = std::io::stdout().lock();
    out.write_all(&width.to_le_bytes())?;
    out.write_all(&height.to_le_bytes())?;
    out.write_all(&bytes)
}

fn rasterize(text: &str, light: bool) -> Result<(u32, u32, Vec<u8>), Diagnostic> {
    if text.len() > INPUT || text.lines().nth(256).is_some() {
        return Err(unavailable());
    }
    if let Some((at, _)) = text.match_indices("%%{").next() {
        return Err(Diagnostic::new(at, "Mermaid directives are disabled"));
    }
    let parsed = mermaid::parse_mermaid_strict(text).map_err(|error| {
        use mermaid::ParseError::*;
        let (line, problem) = match error {
            UnknownParticipant { line, .. } => (line, "Unknown participant"),
            UnclosedSubgraph { opened_at } => (opened_at, "Missing end"),
            InvalidDirective { line, .. } => (line, "Invalid Mermaid directive"),
            UnexpectedToken { line, .. } => (line, "Invalid Mermaid syntax"),
            _ => (1, "Unsupported Mermaid diagram"),
        };
        Diagnostic::new(
            text.split_inclusive('\n')
                .take(line.saturating_sub(1) as usize)
                .map(str::len)
                .sum(),
            problem,
        )
    })?;
    if parsed.graph.nodes.len() > 128 || parsed.graph.edges.len() > 192 {
        return Err(unavailable());
    }
    let mut theme = if light {
        mermaid::Theme::modern()
    } else {
        mermaid::Theme::dark()
    };
    theme.font_family = "Noto Sans CJK KR, Noto Sans, sans-serif".into();
    let config = mermaid::LayoutConfig::default();
    let layout = mermaid::compute_layout(&parsed.graph, &theme, &config);
    let svg = mermaid::render_svg(&layout, &theme, &config);
    if svg.len() > 4 * 1024 * 1024 {
        return Err(unavailable());
    }
    let mut opt = usvg::Options::default();
    opt.image_href_resolver.resolve_string = Box::new(|_, _| None);
    opt.image_href_resolver.resolve_data = Box::new(|_, _, _| None);
    opt.fontdb_mut().load_system_fonts();
    let tree = usvg::Tree::from_str(&svg, &opt).map_err(|_| unavailable())?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let scale = 2.0f32
        .min(MAX_SIDE as f32 / w.max(h))
        .min((MAX_PIXELS as f32 / (w * h)).sqrt());
    let width = ((w * scale) as u32).clamp(1, MAX_SIDE);
    let height = ((h * scale) as u32).clamp(1, MAX_SIDE.min(MAX_PIXELS / width));
    let mut pixels = tiny_skia::Pixmap::new(width, height).ok_or_else(unavailable)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixels.as_mut(),
    );
    let mut data = Vec::with_capacity(pixels.data().len());
    for pixel in pixels.pixels() {
        let p = pixel.demultiply();
        data.extend_from_slice(&[p.red(), p.green(), p.blue(), p.alpha()]);
    }
    Ok((pixels.width(), pixels.height(), data))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_directives_or_huge_graphs() {
        assert!(rasterize("%%{init: {}}%%\ngraph LR\n A-->B", false).is_err());
        assert!(rasterize(&"flowchart LR\n".repeat(300), true).is_err());
        assert!(rasterize("flowchart LR\nsubgraph open\nA-->B", false).is_err());
    }
}
