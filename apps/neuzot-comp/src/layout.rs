use smithay::utils::{Logical, Point, Rectangle, Size};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutMode {
    CenterTile,
    Tile,
    Scroller,
}

impl LayoutMode {
    pub fn next(self) -> Self {
        match self {
            Self::CenterTile => Self::Tile,
            Self::Tile => Self::Scroller,
            Self::Scroller => Self::CenterTile,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::CenterTile => "center_tile",
            Self::Tile => "tile",
            Self::Scroller => "scroller",
        }
    }

    pub fn from_arg(s: &str) -> Option<Self> {
        match s {
            "center_tile" | "ct" => Some(Self::CenterTile),
            "tile" => Some(Self::Tile),
            "scroller" => Some(Self::Scroller),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct LayoutConfig {
    pub gap_inner: i32,
    pub gap_outer: i32,
    pub master_ratio: f32,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            gap_inner: 8,
            gap_outer: 8,
            master_ratio: 0.52,
        }
    }
}

/// Computes non-overlapping logical rectangles for `count` windows inside `area`
/// (typically the output's `non_exclusive_zone` after accounting for layer-shell panels).
pub fn compute_layout_in_area(
    mode: LayoutMode,
    area: Rectangle<i32, Logical>,
    count: usize,
    cfg: LayoutConfig,
) -> Vec<Rectangle<i32, Logical>> {
    if count == 0 {
        return Vec::new();
    }

    let usable_x = area.loc.x + cfg.gap_outer;
    let usable_y = area.loc.y + cfg.gap_outer;
    let usable_w = (area.size.w - cfg.gap_outer * 2).max(1);
    let usable_h = (area.size.h - cfg.gap_outer * 2).max(1);

    if count == 1 {
        return vec![Rectangle::new(
            Point::from((usable_x, usable_y)),
            Size::from((usable_w, usable_h)),
        )];
    }

    match mode {
        LayoutMode::Tile => compute_tile(usable_x, usable_y, usable_w, usable_h, count, cfg),
        LayoutMode::CenterTile => {
            if count == 2 {
                compute_tile(usable_x, usable_y, usable_w, usable_h, count, cfg)
            } else {
                compute_center_tile(usable_x, usable_y, usable_w, usable_h, count, cfg)
            }
        }
        LayoutMode::Scroller => compute_scroller(usable_x, usable_y, usable_w, usable_h, count, cfg),
    }
}

/// Convenience wrapper for full output starting at `(0, 0)`.
#[cfg(test)]
pub fn compute_layout(
    mode: LayoutMode,
    output_size: Size<i32, Logical>,
    count: usize,
    cfg: LayoutConfig,
) -> Vec<Rectangle<i32, Logical>> {
    compute_layout_in_area(mode, Rectangle::from_size(output_size), count, cfg)
}

fn compute_tile(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    count: usize,
    cfg: LayoutConfig,
) -> Vec<Rectangle<i32, Logical>> {
    let inner = cfg.gap_inner;
    let master_w = (((w - inner) as f32) * cfg.master_ratio).round() as i32;
    let master_w = master_w.clamp(1, (w - inner - 1).max(1));
    let stack_w = (w - inner - master_w).max(1);

    let mut rects = Vec::with_capacity(count);
    rects.push(Rectangle::new(
        Point::from((x, y)),
        Size::from((master_w, h)),
    ));

    let stack_count = count - 1;
    let stack_x = x + master_w + inner;
    rects.extend(vertical_stack(stack_x, y, stack_w, h, stack_count, inner));
    rects
}

fn compute_center_tile(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    count: usize,
    cfg: LayoutConfig,
) -> Vec<Rectangle<i32, Logical>> {
    let inner = cfg.gap_inner;
    let total_avail = (w - inner * 2).max(3);
    let center_w = ((total_avail as f32) * cfg.master_ratio).round() as i32;
    let center_w = center_w.clamp(1, (total_avail - 2).max(1));
    let side_total = (total_avail - center_w).max(2);
    let left_w = side_total / 2;
    let right_w = (side_total - left_w).max(1);

    let left_x = x;
    let center_x = left_x + left_w + inner;
    let right_x = center_x + center_w + inner;

    // Distribute non-master windows alternately: odd -> left, even -> right.
    let mut left_indices = Vec::new();
    let mut right_indices = Vec::new();
    for idx in 1..count {
        if idx % 2 == 1 {
            left_indices.push(idx);
        } else {
            right_indices.push(idx);
        }
    }

    let mut rects = vec![Rectangle::default(); count];
    rects[0] = Rectangle::new(Point::from((center_x, y)), Size::from((center_w, h)));

    for (slot, &idx) in vertical_stack(left_x, y, left_w, h, left_indices.len(), inner)
        .into_iter()
        .zip(&left_indices)
    {
        rects[idx] = slot;
    }

    for (slot, &idx) in vertical_stack(right_x, y, right_w, h, right_indices.len(), inner)
        .into_iter()
        .zip(&right_indices)
    {
        rects[idx] = slot;
    }

    rects
}

fn compute_scroller(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    count: usize,
    cfg: LayoutConfig,
) -> Vec<Rectangle<i32, Logical>> {
    let inner = cfg.gap_inner;
    let n = count as i32;
    let total_gaps = inner * (n - 1);
    let base_w = ((w - total_gaps) / n).max(1);
    let rem = (w - total_gaps - base_w * n).max(0);

    let mut rects = Vec::with_capacity(count);
    let mut cur_x = x;
    for i in 0..count {
        let col_w = base_w + if (i as i32) < rem { 1 } else { 0 };
        rects.push(Rectangle::new(
            Point::from((cur_x, y)),
            Size::from((col_w, h)),
        ));
        cur_x += col_w + inner;
    }
    rects
}

fn vertical_stack(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    count: usize,
    inner: i32,
) -> Vec<Rectangle<i32, Logical>> {
    if count == 0 {
        return Vec::new();
    }
    let n = count as i32;
    let total_gaps = inner * (n - 1);
    let base_h = ((h - total_gaps) / n).max(1);
    let rem = (h - total_gaps - base_h * n).max(0);

    let mut rects = Vec::with_capacity(count);
    let mut cur_y = y;
    for i in 0..count {
        let row_h = base_h + if (i as i32) < rem { 1 } else { 0 };
        rects.push(Rectangle::new(
            Point::from((x, cur_y)),
            Size::from((w, row_h)),
        ));
        cur_y += row_h + inner;
    }
    rects
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_contained_and_disjoint(
        rects: &[Rectangle<i32, Logical>],
        bounds: Size<i32, Logical>,
    ) {
        for r in rects {
            assert!(r.loc.x >= 0 && r.loc.y >= 0, "negative origin: {r:?}");
            assert!(r.size.w > 0 && r.size.h > 0, "non-positive size: {r:?}");
            assert!(
                r.loc.x + r.size.w <= bounds.w && r.loc.y + r.size.h <= bounds.h,
                "out of bounds: {r:?} in {bounds:?}"
            );
        }
        for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                assert!(
                    !rects[i].overlaps(rects[j]),
                    "overlap between {i} ({:?}) and {j} ({:?})",
                    rects[i],
                    rects[j]
                );
            }
        }
    }

    #[test]
    fn empty_and_single_window() {
        let size = Size::from((1600, 900));
        let cfg = LayoutConfig::default();

        assert!(compute_layout(LayoutMode::CenterTile, size, 0, cfg).is_empty());

        let single = compute_layout(LayoutMode::CenterTile, size, 1, cfg);
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].loc, Point::from((8, 8)));
        assert_eq!(single[0].size, Size::from((1584, 884)));
    }

    #[test]
    fn center_tile_three_columns_places_master_in_middle() {
        let size = Size::from((1600, 900));
        let cfg = LayoutConfig::default();
        let rects = compute_layout(LayoutMode::CenterTile, size, 3, cfg);

        assert_eq!(rects.len(), 3);
        assert_contained_and_disjoint(&rects, size);
        // Window 1 is left, Window 0 is center master, Window 2 is right.
        assert!(rects[1].loc.x < rects[0].loc.x);
        assert!(rects[0].loc.x < rects[2].loc.x);
        assert!(rects[0].size.w > rects[1].size.w);
        assert!(rects[0].size.w > rects[2].size.w);
    }

    #[test]
    fn all_modes_stay_disjoint_for_one_to_six_windows() {
        let size = Size::from((1920, 1080));
        let cfg = LayoutConfig::default();
        for mode in [LayoutMode::CenterTile, LayoutMode::Tile, LayoutMode::Scroller] {
            for count in 1..=6 {
                let rects = compute_layout(mode, size, count, cfg);
                assert_eq!(rects.len(), count);
                assert_contained_and_disjoint(&rects, size);
            }
        }
    }
}
