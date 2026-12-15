//! Transparent plots for dashboard panels. The caller owns labels, units and
//! sample collection. Reuse the pixmap between updates. Each draw clears it.
//!
//! ```
//! use neuzot_ui::{ThemeTokens, charts::{Pixmap, sparkline}};
//! let mut plot = Pixmap::new(160, 40).unwrap();
//! sparkline::draw(&mut plot, &[30., 16., 75.], ThemeTokens::liquid_glass_dark().accent);
//! ```
pub mod area;
pub mod bar;
pub mod donut;
pub mod heatmap;
pub mod sparkline;
pub mod timeline;

use crate::Color;
pub use tiny_skia::Pixmap;
use tiny_skia::{LineCap, LineJoin, Paint, Path, PathBuilder, Stroke, Transform};

/// One model's non-negative cost or usage, in the caller's legend order.
#[derive(Clone, Copy, Debug)]
pub struct ModelValue {
    pub value: f64,
    pub color: Color,
}

/// Convert a finished plot to the shared glass texture format off the UI thread.
#[cfg(any(feature = "glass-renderer", test))]
pub fn raster(plot: &Pixmap) -> Option<crate::raster::RasterImage> {
    if plot.width() > 2048 || plot.height() > 2048 {
        return None;
    }
    let bytes = plot
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let p = pixel.demultiply();
            [p.red(), p.green(), p.blue(), p.alpha()]
        })
        .collect();
    crate::raster::RasterImage::new(plot.width(), plot.height(), bytes)
}

fn clear(plot: &mut Pixmap) -> (f32, f32) {
    plot.fill(tiny_skia::Color::TRANSPARENT);
    (plot.width() as f32, plot.height() as f32)
}

fn paint(color: Color) -> Paint<'static> {
    let mut p = Paint::default();
    let encode = |v: f32| {
        if v <= 0.0031308 {
            12.92 * v
        } else {
            1.055 * v.powf(1. / 2.4) - 0.055
        }
    };
    p.set_color(
        tiny_skia::Color::from_rgba(encode(color.r), encode(color.g), encode(color.b), color.a)
            .unwrap_or(tiny_skia::Color::TRANSPARENT),
    );
    p
}

fn fill(plot: &mut Pixmap, path: &Path, color: Color) {
    plot.fill_path(
        path,
        &paint(color),
        tiny_skia::FillRule::Winding,
        Transform::identity(),
        None,
    );
}

fn stroke(plot: &mut Pixmap, path: &Path, color: Color, width: f32, line_cap: LineCap) {
    let style = Stroke {
        width,
        line_cap,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    plot.stroke_path(path, &paint(color), &style, Transform::identity(), None);
}

fn block(plot: &mut Pixmap, bounds: [f32; 4], color: Color) {
    let [x, y, w, h] = bounds;
    if w <= 0. || h <= 0. {
        return;
    }
    // Tiny-skia's AA rectangle fast path cannot represent a fractional
    // one-pixel run straddling two columns. Snap both edges after clipping
    // and reserve one pixel for every nonempty interval, even at the right edge.
    let width = plot.width() as f32;
    let height = plot.height() as f32;
    let left = x.round().clamp(0., width - 1.);
    let top = y.round().clamp(0., height - 1.);
    let right = (x + w).round().clamp(left + 1., width);
    let bottom = (y + h).round().clamp(top + 1., height);
    if let Some(rect) = tiny_skia::Rect::from_ltrb(left, top, right, bottom) {
        plot.fill_rect(rect, &paint(color), Transform::identity(), None);
    }
}

fn valid(n: f64) -> bool {
    n.is_finite() && n >= 0.
}

fn series(plot: &mut Pixmap, values: &[f64], color: Color, area: bool) {
    let (w, h) = clear(plot);
    let mut low = if area { 0. } else { f64::INFINITY };
    let mut high = 0f64;
    for &v in values.iter().filter(|v| valid(**v)) {
        low = low.min(v);
        high = high.max(v);
    }
    let weight = 2f32.min(w).min(h);
    let pad = weight * 0.5;
    let point = |i: usize| {
        let x = if values.len() == 1 {
            w / 2.
        } else {
            pad + (w - weight) * (i as f32 / (values.len() - 1) as f32)
        };
        let level = if high > low {
            ((values[i] - low) / (high - low)) as f32
        } else if area {
            0.
        } else {
            0.5
        };
        (x, h - pad - level * (h - weight))
    };
    let mut start = 0;
    while start < values.len() {
        if !valid(values[start]) {
            start += 1;
            continue;
        }
        let mut end = start + 1;
        while end < values.len() && valid(values[end]) {
            end += 1;
        }
        let (x, y) = point(start);
        if end == start + 1 || w <= weight {
            if let Some(dot) = PathBuilder::from_circle(x, y, pad) {
                fill(plot, &dot, color);
            }
        } else {
            let mut path = PathBuilder::new();
            path.move_to(x, y);
            for i in start + 1..end {
                let (px, py) = point(i);
                path.line_to(px, py);
            }
            let area_path = area.then(|| path.clone());
            if let Some(line) = path.finish() {
                if let Some(mut under) = area_path {
                    under.line_to(point(end - 1).0, h - pad);
                    under.line_to(x, h - pad);
                    under.close();
                    if let Some(shape) = under.finish() {
                        fill(
                            plot,
                            &shape,
                            Color {
                                a: color.a * 0.24,
                                ..color
                            },
                        );
                    }
                }
                stroke(plot, &line, color, weight, LineCap::Round);
            }
        }
        start = end;
    }
}

#[cfg(test)]
mod tests;
