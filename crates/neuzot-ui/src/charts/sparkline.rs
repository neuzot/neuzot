//! Token counts, oldest first. Missing samples break the line.
use super::{Color, Pixmap, series};

/// Fit the observed range. Constant series sit on the center line.
pub fn draw(plot: &mut Pixmap, tokens: &[f64], color: Color) {
    series(plot, tokens, color, false);
}
