//! Model usage shares, clockwise from twelve o'clock.
use super::{LineCap, ModelValue, PathBuilder, Pixmap, clear, stroke, valid};
use std::f64::consts::TAU;

/// Normalize positive weights without overflowing their sum.
pub fn draw(plot: &mut Pixmap, usage: &[ModelValue]) {
    let (w, h) = clear(plot);
    let max = usage
        .iter()
        .map(|m| m.value)
        .filter(|v| valid(*v))
        .fold(0., f64::max);
    if max == 0. {
        return;
    }
    let positive = usage.iter().filter(|m| valid(m.value) && m.value > 0.);
    let total = positive.clone().map(|m| m.value / max).sum::<f64>();
    let thickness = w.min(h) * 0.15;
    let radius = (w.min(h) - thickness) * 0.5;
    let mut angle = 0.;
    for m in positive {
        let sweep = TAU * (m.value / max) / total;
        let steps = (sweep * (radius as f64).sqrt()).ceil().max(1.) as usize;
        let mut path = PathBuilder::new();
        for i in 0..=steps {
            let (s, c) = (angle + sweep * i as f64 / steps as f64).sin_cos();
            let x = w * 0.5 + radius * s as f32;
            let y = h * 0.5 - radius * c as f32;
            if i == 0 {
                path.move_to(x, y);
            } else {
                path.line_to(x, y);
            }
        }
        if sweep == TAU {
            path.close();
        }
        if let Some(arc) = path.finish() {
            stroke(plot, &arc, m.color, thickness, LineCap::Butt);
        }
        angle += sweep;
    }
}
