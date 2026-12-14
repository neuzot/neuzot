//! Keyboard resize in logical pixels. Keep tiled windows tiled and never
//! resize a window behind a modal, a lock surface or a focused drawer.
use super::{MIN_WINDOW_H, MIN_WINDOW_W, NeuzotCompState};
use crate::layout::{LayoutMode, fit_float};
use smithay::utils::{Logical, Rectangle};
use std::collections::BTreeMap;

type Rect = Rectangle<i32, Logical>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResizeAxis {
    Width,
    Height,
}

// The first tile is the master. In center-tile mode both side columns
// share the remaining width equally. Exclude gaps from the calculation.
fn resized_ratio(widths: &[i32], primary: bool, delta: i32) -> Option<f32> {
    let &[master, ref sides @ ..] = widths else {
        return None;
    };
    if sides.is_empty() {
        return None;
    }
    let total: i32 = widths.iter().sum();
    let columns = sides.len() as i32;
    // A narrow output may start below the normal minimum. Stop at
    // the current split rather than reversing the requested direction.
    let lo = MIN_WINDOW_W
        .max((total as f32 * 0.25).round() as i32)
        .min(master);
    let hi = (total - MIN_WINDOW_W * columns)
        .min((total as f32 * 0.8).round() as i32)
        .max(master);
    let diff = if primary { delta } else { -delta * columns };
    let next = (master + diff).clamp(lo, hi);
    (next != master).then_some(next as f32 / total as f32)
}

// Change a single shared boundary. Store weights relative to the mean so a
// new row starts at its normal size, even after output or workarea changes.
fn resized_rows(mut heights: Vec<i32>, row: usize, delta: i32) -> Option<Vec<f64>> {
    if heights.len() < 2 {
        return None;
    }
    let other = if row + 1 < heights.len() {
        row + 1
    } else {
        row - 1
    };
    let min = MIN_WINDOW_H.min(heights[row]).min(heights[other]);
    let change = delta.clamp(min - heights[row], heights[other] - min);
    if change == 0 {
        return None;
    }
    heights[row] += change;
    heights[other] -= change;
    let mean = f64::from(heights.iter().sum::<i32>()) / heights.len() as f64;
    Some(heights.into_iter().map(|h| f64::from(h) / mean).collect())
}

// Scale cumulative boundaries, reserving one pixel for each remaining row.
// Reuse the layout's original gaps, including on very small outputs.
pub(super) fn fit_rows<'a>(rows: impl Iterator<Item = (f64, &'a mut Rect)>) {
    let mut columns = BTreeMap::<_, Vec<_>>::new();
    for (weight, rect) in rows {
        columns.entry(rect.loc.x).or_default().push((weight, rect));
    }
    for mut column in columns.into_values() {
        if column.len() < 2 || column.iter().all(|(w, _)| *w == 1.0) {
            continue;
        }
        column.sort_by_key(|(_, rect)| rect.loc.y);
        let total: i32 = column.iter().map(|(_, r)| r.size.h).sum();
        let sum: f64 = column.iter().map(|(w, _)| *w).sum();
        let mut left = column.len() as i32;
        let (mut old, mut new, mut fraction) = (0, 0, 0.);
        for (weight, rect) in column {
            left -= 1;
            fraction += weight;
            let end = (f64::from(total) * fraction / sum).round() as i32;
            let end = end.clamp(new + 1, total - left);
            rect.loc.y += new - old;
            old += rect.size.h;
            rect.size.h = end - new;
            new = end;
        }
    }
}

impl NeuzotCompState {
    pub(crate) fn resize_focused(&mut self, axis: ResizeAxis, delta: i32) -> bool {
        if self.locked
            || self.overview
            || self.active_grab.is_some()
            || !self.has_client_keyboard_focus()
        {
            return false;
        }
        let ws = self.active_ws;
        let Some(index) = self.focused_idx[ws] else {
            return false;
        };
        let area = self.non_exclusive_zone();
        let stack = &mut self.workspaces[ws];
        let entry = &mut stack[index];
        if entry.fullscreen || entry.maximized {
            return false;
        }
        let original = entry.last_geo;
        let mut rect = original;
        if entry.floating {
            match axis {
                ResizeAxis::Width => {
                    rect.size.w = (rect.size.w + delta).max(MIN_WINDOW_W.min(rect.size.w))
                }
                ResizeAxis::Height => {
                    rect.size.h = (rect.size.h + delta).max(MIN_WINDOW_H.min(rect.size.h))
                }
            }
            let fitted = fit_float(rect, area);
            if fitted == original {
                return false;
            }
            entry.floating_geo = Some(fitted);
            entry.snap = None;
        } else if self.layout_mode == LayoutMode::Scroller {
            if axis == ResizeAxis::Height {
                return false;
            }
            let margin = self
                .layout_config
                .gap_outer
                .clamp(0, (area.size.w.min(area.size.h).max(1) - 1) / 2);
            let max_width = (area.size.w - margin * 2).max(1);
            let width = (rect.size.w + delta)
                .clamp(MIN_WINDOW_W.min(rect.size.w).min(max_width), max_width);
            if width == rect.size.w {
                return false;
            }
            entry.scroll_width = Some(width);
        } else {
            let tiles = stack
                .iter()
                .enumerate()
                .filter(|(_, e)| !e.floating && !e.fullscreen && !e.maximized);
            match axis {
                ResizeAxis::Width => {
                    let mut columns = vec![];
                    for (_, tile) in tiles {
                        if !columns.iter().any(|(x, _)| *x == tile.last_geo.loc.x) {
                            columns.push((tile.last_geo.loc.x, tile.last_geo.size.w));
                        }
                    }
                    let widths: Vec<_> = columns.iter().map(|(_, w)| *w).collect();
                    let Some(ratio) = resized_ratio(&widths, columns[0].0 == rect.loc.x, delta)
                    else {
                        return false;
                    };
                    self.column_ratios[ws] = Some(ratio);
                }
                ResizeAxis::Height => {
                    let rows: Vec<_> = tiles
                        .filter(|(_, tile)| tile.last_geo.loc.x == rect.loc.x)
                        .map(|(i, tile)| (i, tile.last_geo.size.h))
                        .collect();
                    let Some(current) = rows.iter().position(|(i, _)| *i == index) else {
                        return false;
                    };
                    let heights = rows.iter().map(|(_, h)| *h).collect();
                    let Some(weights) = resized_rows(heights, current, delta) else {
                        return false;
                    };
                    for ((i, _), weight) in rows.into_iter().zip(weights) {
                        stack[i].row_weight = weight;
                    }
                }
            }
        }
        self.retile();
        self.workspaces[ws][index].last_geo.size != original.size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_changes_the_focused_column_without_destroying_the_split() {
        assert_eq!(resized_ratio(&[1000], true, -40), None);
        assert_eq!(resized_ratio(&[312, 144, 144], true, 40), None);
        assert_eq!(resized_ratio(&[312, 144, 144], false, -40), None);
        assert_eq!(resized_ratio(&[130, 130], true, -40), None);
        for total in 3..=1200 {
            let main = (total * 52 / 100).max(1);
            let side = (total - main) / 2;
            let widths = [main, side, total - main - side];
            for primary in [false, true] {
                for step in [-40, 40] {
                    if let Some(ratio) = resized_ratio(&widths, primary, step) {
                        let diff = (ratio * total as f32).round() as i32 - main;
                        assert_eq!(
                            diff.signum(),
                            if primary {
                                step.signum()
                            } else {
                                -step.signum()
                            }
                        );
                    }
                }
            }
        }
        assert_eq!(resized_ratio(&[500, 500], true, -40), Some(0.46));
        assert_eq!(resized_ratio(&[500, 500], false, 40), Some(0.46));
        assert_eq!(resized_ratio(&[500, 250, 250], false, 40), Some(0.42));
        assert_eq!(resized_ratio(&[500, 250, 250], true, 4096), Some(0.68));
    }

    #[test]
    fn adjusting_last_row_preserves_gaps_height_and_other_columns() {
        assert_eq!(resized_rows(vec![100], 0, 40), None);
        let weights = resized_rows(vec![200, 200, 200], 2, 50).unwrap();
        let mut rects = [0, 210, 420].map(|y| Rect::new((0, y).into(), (240, 200).into()));
        let mut other = Rect::new((250, 0).into(), (300, 620).into());
        fit_rows(
            weights
                .iter()
                .copied()
                .zip(&mut rects)
                .chain([(1.0, &mut other)]),
        );
        assert_eq!(
            rects.map(|r| (r.loc.y, r.size.h)),
            [(0, 200), (210, 150), (370, 250)]
        );
        assert_eq!(other.size.h, 620);
        let mut small = [0, 2, 4].map(|y| Rect::new((0, y).into(), (3, 1).into()));
        fit_rows(weights.into_iter().zip(&mut small));
        assert_eq!(small.map(|r| (r.loc.y, r.size.h)), [(0, 1), (2, 1), (4, 1)]);
    }
}
