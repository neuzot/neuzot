//! Activity by day (rows) and local hour (columns 0 through 23).
use super::{Color, Pixmap, block, clear};

/// Missing hours stay transparent. Zero has a faint background.
/// Square-root scaling preserves quieter hours alongside peaks.
pub fn draw(plot: &mut Pixmap, days: &[[Option<u32>; 24]], color: Color) {
    let (w, h) = clear(plot);
    if days.is_empty() {
        return;
    }
    let peak = days
        .iter()
        .flatten()
        .flatten()
        .copied()
        .max()
        .unwrap_or(0)
        .max(1) as f32;
    let dx = w / 24.;
    let dy = h / days.len() as f32;
    let gap = 2f32.min(dx.min(dy) * 0.2);
    for (row, day) in days.iter().enumerate() {
        for (hour, count) in day.iter().enumerate() {
            if let Some(n) = count {
                let a = color.a * (0.1 + 0.9 * (*n as f32 / peak).sqrt());
                block(
                    plot,
                    [
                        hour as f32 * dx + gap / 2.,
                        row as f32 * dy + gap / 2.,
                        dx - gap,
                        dy - gap,
                    ],
                    Color { a, ..color },
                );
            }
        }
    }
}
