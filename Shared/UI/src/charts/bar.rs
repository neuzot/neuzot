//! Horizontal model costs in legend order, largest cost at full width.
use super::{ModelValue, Pixmap, block, clear, valid};

/// Keep a row for each unavailable or zero cost.
pub fn draw(plot: &mut Pixmap, costs: &[ModelValue]) {
    let (w, h) = clear(plot);
    let max = costs
        .iter()
        .map(|m| m.value)
        .filter(|v| valid(*v))
        .fold(0., f64::max);
    if max == 0. {
        return;
    }
    let row = h / costs.len() as f32;
    for (i, m) in costs.iter().enumerate() {
        if valid(m.value) && m.value > 0. {
            block(
                plot,
                [
                    0.,
                    (i as f32 + 0.16) * row,
                    w * (m.value / max) as f32,
                    row * 0.68,
                ],
                m.color,
            );
        }
    }
}
