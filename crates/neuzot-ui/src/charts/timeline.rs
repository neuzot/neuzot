//! Agent runs on parallel lanes, in caller-defined time units.
use super::{Color, Pixmap, block, clear};
use std::ops::Range;

#[derive(Clone, Copy, Debug)]
pub struct Run {
    pub lane: usize,
    pub start: u64,
    /// An ongoing run continues to the window's right edge.
    pub end: Option<u64>,
    pub color: Color,
}

/// Clip runs to a half-open window. Later runs overlay earlier ones.
pub fn draw(plot: &mut Pixmap, window: Range<u64>, lanes: usize, runs: &[Run]) {
    let (w, h) = clear(plot);
    if window.is_empty() || lanes == 0 {
        return;
    }
    let row = h / lanes as f32;
    let span = (window.end - window.start) as f64;
    let scale = |delta: u64| w * (delta as f64 / span) as f32;
    for run in runs {
        let start = run.start.max(window.start);
        let end = run.end.unwrap_or(window.end).min(window.end);
        if run.lane >= lanes || start >= end {
            continue;
        }
        block(
            plot,
            [
                scale(start - window.start),
                (run.lane as f32 + 0.15) * row,
                scale(end - start),
                row * 0.7,
            ],
            run.color,
        );
    }
}
