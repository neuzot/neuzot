//! Throughput over equally spaced time intervals.
use super::{Color, Pixmap, series};

/// Redraw the current rolling window, filling to zero. Negative and
/// non-finite rates leave gaps rather than implying zero throughput.
pub fn draw(plot: &mut Pixmap, rates: &[f64], color: Color) {
    series(plot, rates, color, true);
}
