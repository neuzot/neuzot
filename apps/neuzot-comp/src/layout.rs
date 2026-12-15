use smithay::utils::{Logical, Point, Rectangle, Size};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusDirection {
    Left,
    Right,
    Up,
    Down,
}

impl FocusDirection {
    pub fn from_arg(s: &str) -> Option<Self> {
        match s {
            "left" | "l" => Some(Self::Left),
            "right" | "r" => Some(Self::Right),
            "up" | "u" => Some(Self::Up),
            "down" | "d" => Some(Self::Down),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutMode {
    Floating,
    CenterTile,
    Tile,
    Scroller,
}

impl LayoutMode {
    pub fn next(self) -> Self {
        match self {
            Self::CenterTile => Self::Tile,
            Self::Tile => Self::Scroller,
            Self::Scroller => Self::Floating,
            Self::Floating => Self::CenterTile,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Floating => "floating",
            Self::CenterTile => "center_tile",
            Self::Tile => "tile",
            Self::Scroller => "scroller",
        }
    }

    pub fn from_arg(s: &str) -> Option<Self> {
        match s {
            "floating" => Some(Self::Floating),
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

/// Computes logical rectangles, starting at the first column for a fresh scroller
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

    if mode == LayoutMode::Scroller {
        return compute_scroller(area, cfg, (0..count).map(|_| (None, false)), &mut 0);
    }

    // Reserve a pixel per slot before spending space on gaps. If a stack
    // cannot fit, distribute windows across the remaining columns instead.
    let w = area.size.w.max(1);
    let h = area.size.h.max(1);
    let n = i32::try_from(count).unwrap_or(i32::MAX);
    let (cols, rows) = match (mode, n) {
        (_, 1) => (1, 1),

        (LayoutMode::CenterTile, 3..) => (3, n / 2),
        _ => (2, n - 1),
    };
    if cols > w || rows > h {
        let columns = w.min(n);
        let rows = 1 + (n - 1) / columns;
        let mut rects = Vec::with_capacity(count);
        for i in 0..n {
            let row = (i / columns).min(h - 1);
            let col = i % columns;
            let row_cols = columns.min(n - (i / columns) * columns);
            let split =
                |i: i32, total: i32, slots: i32| ((i as i64 * total as i64) / slots as i64) as i32;
            let x = split(col, w, row_cols);
            let y = split(row, h, rows.min(h));
            rects.push(Rectangle::new(
                area.loc + Point::from((x, y)),
                Size::from((
                    split(col + 1, w, row_cols) - x,
                    split(row + 1, h, rows.min(h)) - y,
                )),
            ));
        }
        return rects;
    }
    let outer = cfg.gap_outer.clamp(0, ((w - cols) / 2).min((h - rows) / 2));
    let usable_x = area.loc.x + outer;
    let usable_y = area.loc.y + outer;
    let usable_w = w - outer * 2;
    let usable_h = h - outer * 2;
    let max_gap = |span, slots| {
        if slots > 1 {
            (span - slots) / (slots - 1)
        } else {
            i32::MAX
        }
    };
    let cfg = LayoutConfig {
        gap_inner: cfg
            .gap_inner
            .clamp(0, max_gap(usable_w, cols).min(max_gap(usable_h, rows))),
        ..cfg
    };

    if count == 1 {
        return vec![Rectangle::new(
            Point::from((usable_x, usable_y)),
            Size::from((usable_w, usable_h)),
        )];
    }

    match mode {
        LayoutMode::Floating | LayoutMode::Tile => compute_tile(usable_x, usable_y, usable_w, usable_h, count, cfg),
        LayoutMode::CenterTile => {
            if count == 2 {
                compute_tile(usable_x, usable_y, usable_w, usable_h, count, cfg)
            } else {
                compute_center_tile(usable_x, usable_y, usable_w, usable_h, count, cfg)
            }
        }
        LayoutMode::Scroller => unreachable!("scroller uses workspace viewport"),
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
    area: Rectangle<i32, Logical>,
    cfg: LayoutConfig,
    columns: impl Iterator<Item = (Option<i32>, bool)>,
    offset: &mut i32,
) -> Vec<Rectangle<i32, Logical>> {
    let w = area.size.w.max(1);
    let h = area.size.h.max(1);
    let outer = cfg.gap_outer.clamp(0, (w.min(h) - 1) / 2);
    let viewport = w - 2 * outer;
    let gap = cfg.gap_inner.clamp(0, viewport / 2);
    let default_width = ((viewport - gap) as f32 * cfg.master_ratio).round() as i32;
    let mut right = 0;
    let mut rects = Vec::new();
    for (width, focused) in columns {
        let width = width.unwrap_or(default_width).clamp(1, viewport);
        let left = if rects.is_empty() { 0 } else { right + gap };
        right = left + width;
        // Keep the viewport still while the whole focused column is visible.
        if focused {
            *offset = (*offset).clamp(right - viewport, left);
        }
        rects.push(Rectangle::new(
            (left, area.loc.y + outer).into(),
            (width, h - 2 * outer).into(),
        ));
    }
    *offset = (*offset).clamp(0, (right - viewport).max(0));
    for rect in &mut rects {
        rect.loc.x += area.loc.x + outer - *offset;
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

/// Per-window layout flags used by [`compute_workspace_layout`].
#[derive(Debug, Clone, Copy, Default)]
pub struct WindowLayoutSpec {
    pub scroll_width: Option<i32>,
    pub floating: bool,
    pub fullscreen: bool,
    pub maximized: bool,
    pub floating_geo: Option<Rectangle<i32, Logical>>,
}

/// Computes a centered default floating geometry inside `area` (60% width/height, min 400x300).
pub fn default_floating_geometry(area: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
    let w = ((area.size.w as f32 * 0.6).round() as i32)
        .max(400)
        .min(area.size.w.max(1));
    let h = ((area.size.h as f32 * 0.6).round() as i32)
        .max(300)
        .min(area.size.h.max(1));
    let x = area.loc.x + (area.size.w - w) / 2;
    let y = area.loc.y + (area.size.h - h) / 2;
    Rectangle::new(Point::from((x, y)), Size::from((w, h)))
}

type Rect = Rectangle<i32, Logical>;

pub fn fit_float(mut rect: Rect, area: Rect) -> Rect {
    rect.size.w = rect.size.w.clamp(1, area.size.w.max(1));
    rect.size.h = rect.size.h.clamp(1, area.size.h.max(1));
    rect.loc.x = rect.loc.x.clamp(area.loc.x, area.loc.x + area.size.w - rect.size.w);
    rect.loc.y = rect.loc.y.clamp(area.loc.y, area.loc.y + area.size.h - rect.size.h);
    rect
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Snap { Left, Right, Maximize }

impl Snap {
    pub fn at(area: Rect, p: Point<f64, Logical>) -> Option<Self> {
        let x = p.x - f64::from(area.loc.x);
        let y = p.y - f64::from(area.loc.y);
        if x < 12.0 { Some(Self::Left) }
        else if x >= f64::from(area.size.w) - 12.0 { Some(Self::Right) }
        else if y < 12.0 { Some(Self::Maximize) }
        else { None }
    }

    pub fn rect(self, mut area: Rect) -> Rect {
        let half = area.size.w / 2;
        match self {
            Self::Left => area.size.w = half.max(1),
            Self::Right => { area.loc.x += half; area.size.w -= half; }
            Self::Maximize => {}
        }
        area
    }
}

/// Computes target rectangles for all windows on a workspace:
/// - Maximized windows use the panel-adjusted area.
/// - Fullscreen windows occupy `output_rect`.
/// - Floating windows keep their `floating_geo` (or [`default_floating_geometry`]) and are excluded
///   from tiled layout calculation.
/// - Tiled windows are laid out inside `area` via [`compute_layout_in_area`].
pub fn compute_workspace_layout(
    mode: LayoutMode,
    area: Rectangle<i32, Logical>,
    output_rect: Rectangle<i32, Logical>,
    specs: &[WindowLayoutSpec],
    focused: Option<usize>,
    offset: &mut i32,
    cfg: LayoutConfig,
) -> Vec<Rectangle<i32, Logical>> {
    let tiled_indices: Vec<usize> = specs
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.floating && !s.fullscreen && !s.maximized)
        .map(|(i, _)| i)
        .collect();

    let tiled_rects = if mode == LayoutMode::Scroller {
        compute_scroller(
            area,
            cfg,
            tiled_indices
                .iter()
                .map(|&i| (specs[i].scroll_width, focused == Some(i))),
            offset,
        )
    } else {
        compute_layout_in_area(mode, area, tiled_indices.len(), cfg)
    };
    let mut out = vec![Rectangle::default(); specs.len()];

    for (&idx, rect) in tiled_indices.iter().zip(tiled_rects) {
        out[idx] = rect;
    }

    for (idx, spec) in specs.iter().enumerate() {
        if spec.fullscreen {
            out[idx] = output_rect;
        } else if spec.maximized {
            out[idx] = area;
        } else if spec.floating {
            let rect = spec.floating_geo.unwrap_or_else(|| default_floating_geometry(area));
            out[idx] = fit_float(rect, area);
        }
    }

    out
}

/// Finds the nearest spatial neighbor of `rects[current]` in `dir` based on window centers.
pub fn find_spatial_neighbor(
    rects: &[Rectangle<i32, Logical>],
    current: usize,
    dir: FocusDirection,
) -> Option<usize> {
    let cur = *rects.get(current)?;
    let cur_cx = cur.loc.x as f64 + cur.size.w as f64 / 2.0;
    let cur_cy = cur.loc.y as f64 + cur.size.h as f64 / 2.0;

    let mut best: Option<(usize, f64)> = None;
    for (idx, rect) in rects.iter().enumerate() {
        if idx == current {
            continue;
        }
        let cx = rect.loc.x as f64 + rect.size.w as f64 / 2.0;
        let cy = rect.loc.y as f64 + rect.size.h as f64 / 2.0;
        let dx = cx - cur_cx;
        let dy = cy - cur_cy;

        let (primary, cross) = match dir {
            FocusDirection::Left if dx < -1.0 => (-dx, dy.abs()),
            FocusDirection::Right if dx > 1.0 => (dx, dy.abs()),
            FocusDirection::Up if dy < -1.0 => (-dy, dx.abs()),
            FocusDirection::Down if dy > 1.0 => (dy, dx.abs()),
            _ => continue,
        };

        // Prefer windows closely aligned along the requested axis.
        let score = primary + cross * 2.0;
        if best.is_none_or(|(_, best_score)| score < best_score) {
            best = Some((idx, score));
        }
    }

    best.map(|(idx, _)| idx)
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
    fn scroller_tracks_focus_and_preserves_column_widths() {
        let area = Rectangle::new((20, 30).into(), (1000, 600).into());
        let mut specs = [WindowLayoutSpec::default(); 4];
        specs[1].floating = true;
        specs[2].scroll_width = Some(300);
        let mut offset = 0;
        let mut layout = |n, focus| {
            compute_workspace_layout(
                LayoutMode::Scroller,
                area,
                area,
                &specs[..n],
                Some(focus),
                &mut offset,
                LayoutConfig::default(),
            )
        };
        let first = layout(1, 0)[0];
        let end = layout(4, 3);
        assert_eq!(end[0].size, first.size);
        assert!(end[0].loc.x < area.loc.x);
        assert_eq!(end[3].loc.x + end[3].size.w, 1012);
        assert_eq!(end[2].size.w, 300);
        assert_eq!(end[2].loc.x + 308, end[3].loc.x);
        assert_eq!(layout(4, 2), end);
        assert_eq!(layout(4, 1), end);
        assert_eq!(layout(4, 0)[0], first);
        layout(4, 3);
        assert_eq!(layout(1, 0)[0], first);
    }

    #[test]
    fn scroller_clamps_oversized_columns_and_gaps_to_tiny_viewport() {
        let area = Rectangle::new((10, 20).into(), (3, 1).into());
        let cfg = LayoutConfig {
            gap_inner: i32::MAX,
            gap_outer: i32::MAX,
            ..Default::default()
        };
        let mut offset = 0;
        let rects = compute_scroller(
            area,
            cfg,
            [(None, false), (Some(900), true)].into_iter(),
            &mut offset,
        );
        assert_eq!(rects[1], area);
        assert!(!rects[0].overlaps(rects[1]));
        assert_eq!(
            compute_layout_in_area(LayoutMode::Scroller, area, 2, cfg)[0].loc,
            area.loc
        );
    }

    #[test]
    fn tiny_zones_keep_every_window_visible() {
        for mode in [LayoutMode::Tile, LayoutMode::CenterTile] {
            for size in [(1, 1), (1, 12), (12, 1), (4, 3), (16, 10), (30, 50)] {
                for count in 1..=12 {
                    let bounds = Size::from(size);
                    let cfg = LayoutConfig {
                        gap_inner: i32::MAX,
                        gap_outer: i32::MAX,
                        ..Default::default()
                    };
                    let rects = compute_layout(mode, bounds, count, cfg);
                    assert_eq!(rects.len(), count);
                    if count <= (size.0 * size.1) as usize {
                        assert_contained_and_disjoint(&rects, bounds);
                    } else {
                        assert!(rects
                            .iter()
                            .all(|r| Rectangle::from_size(bounds).contains_rect(*r)));
                    }
                }
            }
        }
    }

    #[test]
    fn snap_tracks_compact_expanded_and_left_dock() {
        for (x, w) in [(0, 4760), (0, 3720), (1400, 3720), (120, 681)] {
            let area = Rect::new((x, 0).into(), (w, 2160).into());
            let right = Snap::at(area, ((x + w - 1) as f64, 420.).into()).unwrap().rect(area);
            assert_eq!(right.loc.x + right.size.w, x + w);
            assert_eq!(Snap::Left.rect(area).size.w + right.size.w, w);
            assert_eq!(Snap::at(area, ((x + 100) as f64, 0.).into()), Some(Snap::Maximize));
            assert!(area.contains_rect(fit_float(Rect::new((-80, 99).into(), (5000, 2600).into()), area)));
        }
    }

    #[test]
    fn floating_window_returns_after_output_shrinks() {
        let output = Rectangle::from_size(Size::from((800, 600)));
        let zone = Rectangle::new((0, 24).into(), (800, 576).into());
        let spec = WindowLayoutSpec {
            scroll_width: None,
            floating: true,
            fullscreen: false,
            maximized: false,
            floating_geo: Some(Rectangle::new((1000, 200).into(), (900, 500).into())),
        };
        let rects = compute_workspace_layout(
            LayoutMode::Tile,
            zone,
            output,
            &[spec],
            None,
            &mut 0,
            LayoutConfig::default(),
        );
        assert!(zone.contains_rect(rects[0]));
    }

    #[test]
    fn maximize_respects_panels_and_restores_float_after_fullscreen() {
        let output = Rectangle::from_size(Size::from((1280, 720)));
        let zone = Rectangle::new((40, 24).into(), (1240, 696).into());
        let saved = Rectangle::new((140, 90).into(), (640, 360).into());
        let mut spec = WindowLayoutSpec {
            scroll_width: None,
            floating: true,
            fullscreen: true,
            maximized: true,
            floating_geo: Some(saved),
        };
        let layout = |win| {
            compute_workspace_layout(
                LayoutMode::Tile,
                zone,
                output,
                &[win],
                None,
                &mut 0,
                LayoutConfig::default(),
            )[0]
        };
        assert_eq!(layout(spec), output);
        spec.fullscreen = false;
        assert_eq!(layout(spec), zone);
        spec.maximized = false;
        assert_eq!(layout(spec), saved);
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
    fn bounded_modes_stay_disjoint_for_one_to_six_windows() {
        let size = Size::from((1920, 1080));
        let cfg = LayoutConfig::default();
        for mode in [LayoutMode::CenterTile, LayoutMode::Tile] {
            for count in 1..=6 {
                let rects = compute_layout(mode, size, count, cfg);
                assert_eq!(rects.len(), count);
                assert_contained_and_disjoint(&rects, size);
            }
        }
    }

    #[test]
    fn floating_and_fullscreen_windows_excluded_from_tiling() {
        let output = Rectangle::from_size(Size::from((1920, 1080)));
        let area = Rectangle::new(Point::from((0, 32)), Size::from((1920, 1048)));
        let custom_float = Rectangle::new(Point::from((200, 150)), Size::from((640, 480)));
        let cfg = LayoutConfig::default();

        let specs = vec![
            WindowLayoutSpec::default(), // tiled #0
            WindowLayoutSpec {
                scroll_width: None,
                floating: true,
                fullscreen: false,
                maximized: false,
                floating_geo: Some(custom_float),
            },
            WindowLayoutSpec {
                scroll_width: None,
                floating: false,
                fullscreen: true,
                maximized: false,
                floating_geo: None,
            },
            WindowLayoutSpec::default(), // tiled #1
        ];

        let rects =
            compute_workspace_layout(LayoutMode::Tile, area, output, &specs, None, &mut 0, cfg);
        assert_eq!(rects.len(), 4);
        assert_eq!(rects[1], custom_float);
        assert_eq!(rects[2], output);

        // The two tiled windows should match a 2-window tiled layout in `area`.
        let expected_tiled = compute_layout_in_area(LayoutMode::Tile, area, 2, cfg);
        assert_eq!(rects[0], expected_tiled[0]);
        assert_eq!(rects[3], expected_tiled[1]);
    }

    #[test]
    fn spatial_neighbor_finds_expected_windows() {
        let rects = vec![
            Rectangle::new(Point::from((0, 0)), Size::from((500, 500))), // 0: top-left
            Rectangle::new(Point::from((510, 0)), Size::from((500, 245))), // 1: top-right
            Rectangle::new(Point::from((510, 255)), Size::from((500, 245))), // 2: bottom-right
        ];

        assert_eq!(
            find_spatial_neighbor(&rects, 0, FocusDirection::Right),
            Some(1)
        );
        assert_eq!(find_spatial_neighbor(&rects, 0, FocusDirection::Left), None);
        assert_eq!(
            find_spatial_neighbor(&rects, 1, FocusDirection::Down),
            Some(2)
        );
        assert_eq!(
            find_spatial_neighbor(&rects, 2, FocusDirection::Up),
            Some(1)
        );
        assert_eq!(
            find_spatial_neighbor(&rects, 2, FocusDirection::Left),
            Some(0)
        );
    }
}
