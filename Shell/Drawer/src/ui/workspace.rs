use super::{ButtonFlags, ButtonStyle, ClickAction, TextAlign, TextItem, UiFrame};
use super::layout::{Area, Areas};
use crate::comp_ipc::CompState;
use crate::renderer::IconItem;
use crate::state::apps_state::{AppsState, window_app, window_icon};
use crate::state::control_state::ControlState;
use crate::state::drawer::DrawerWindowState;
use ClickAction::*;

#[path = "sidebar_context.rs"]
mod sidebar_context;

// Width is already physical. Apply the output scale exactly once.
pub(super) fn unit(width: f32, scale: f32) -> f32 {
    scale * (1. + (width / scale - 120.) / 220.).clamp(1., 2.1)
}

fn label(f: &mut UiFrame<'_>, [x, y, w, h]: [f32; 4], text: &str, size: f32, strong: bool) {
    aligned_label(f, [x, y, w, h], text, size, strong, TextAlign::Center);
}

fn label_units(c: char) -> usize {
    if c.is_ascii() { 2 } else { 3 }
}

// Use the same conservative budget as aligned_label when choosing a shorter
// variant of a status line. Never truncate a coordinate or a keyboard command.
pub(super) fn label_width(text: &str, size: f32) -> f32 {
    text.chars().map(label_units).sum::<usize>() as f32 * size / 3.
}

pub(super) fn aligned_label(
    f: &mut UiFrame<'_>, [x, y, w, h]: [f32; 4], text: &str, size: f32, strong: bool, align: TextAlign,
) {
    let limit = ((w / size) * 3.).floor().max(1.) as usize;
    let mut line = String::new();
    let mut used = 0;
    for c in text.chars().take_while(|c| !c.is_control()) {
        used += label_units(c);
        if used > limit {
            line.pop();
            line.push('…');
            break;
        }
        line.push(c);
    }
    place_text(f, [x, y, w, h], line, size, strong, align);
}

fn place_text(
    f: &mut UiFrame<'_>, [x, y, w, h]: [f32; 4], text: String, size: f32, strong: bool, align: TextAlign,
) {
    f.texts.push(TextItem {
        text,
        spans: vec![],
        left: x,
        top: y + (h - size * 1.25) * 0.5,
        width: w,
        height: h.min(size * 1.35),
        font_size: size,
        color: if strong {
            f.theme.text_primary
        } else {
            f.theme.text_secondary
        },
        bold: strong,
        align,
        clip_y: None,
    });
}

pub(super) fn button(
    f: &mut UiFrame<'_>,
    area: [f32; 4],
    title: &str,
    action: ClickAction,
    size: f32,
    active: bool,
) {
    let [x, y, w, h] = area;
    f.button_styled(
        ButtonStyle::Ghost,
        [x, y, w, h, f.radius_sm],
        title,
        (
            size,
            if active {
                f.theme.text_accent
            } else {
                f.theme.text_secondary
            },
        ),
        ButtonFlags {
            active,
            bold: active,
            force_hover: false,
        },
        action,
    );
}

// Keep workspace order stable when focus changes. A same-workspace drop
// swaps windows. Cross-workspace drops insert before the target or append.
fn preview(
    state: &CompState,
    hovered: Option<ClickAction>,
    slots: &mut [(usize, u64)],
) -> Option<usize> {
    let (id, _, _) = state.drag?;
    let from = slots.iter().position(|&(_, win)| win == id)?;
    let (workspace, mut to) = match hovered? {
        MapFocus(other) if other != id => {
            let to = slots.iter().position(|&(_, win)| win == other)?;
            if slots[from].0 == slots[to].0 {
                slots.swap(from, to);
                return Some(to);
            }
            (slots[to].0, to)
        }
        Workspace(workspace) => (workspace, slots.partition_point(|&(n, _)| n <= workspace)),
        _ => return None,
    };
    if from < to {
        to -= 1;
        slots[from..=to].rotate_left(1);
    } else {
        slots[to..=from].rotate_right(1);
    }
    slots[to] = (workspace, id);
    Some(to)
}

// Each workspace starts at column zero. Only add vacant workspaces to
// fill the initial square, so nine windows on one workspace still fit.
fn bands(slots: &[(usize, u64)], active: usize, moving: bool) -> Vec<(usize, usize)> {
    let mut lines = [0usize; neuzot_proto::command::WORKSPACE_COUNT];
    for &(workspace, _) in slots {
        if let Some(n) = workspace.checked_sub(1).and_then(|i| lines.get_mut(i)) {
            *n += 1;
        }
    }
    for (i, n) in lines.iter_mut().enumerate() {
        *n = n
            .div_ceil(MarkerGrid::COLS)
            .max(usize::from(moving || i + 1 == active));
    }
    let mut missing = MarkerGrid::COLS.saturating_sub(lines.iter().sum());
    for n in &mut lines {
        if *n == 0 && missing > 0 {
            *n = 1;
            missing -= 1;
        }
    }
    lines
        .into_iter()
        .enumerate()
        .filter_map(|(i, n)| (n > 0).then_some((i + 1, n)))
        .collect()
}

// Three columns, with the same center-to-center distance in both directions.
// Center a smaller grid on short screens instead of stretching the cells.
struct MarkerGrid {
    x: f32,
    y: f32,
    pitch: f32,
    rows: usize,
}

impl MarkerGrid {
    const COLS: usize = 3;
    const INSET: f32 = 0.125;

    fn new(x: f32, y: f32, width: f32, max_height: f32, rows: usize) -> Self {
        let rows = rows.max(Self::COLS);
        let across = Self::COLS as f32 + 2. * Self::INSET;
        let pitch = (width / across).min(max_height / (rows as f32 + 2. * Self::INSET));
        Self {
            x: x + (width - pitch * across) * 0.5,
            y,
            pitch,
            rows,
        }
    }

    fn bounds(&self) -> [f32; 4] {
        [
            self.x,
            self.y,
            (Self::COLS as f32 + 2. * Self::INSET) * self.pitch,
            (self.rows as f32 + 2. * Self::INSET) * self.pitch,
        ]
    }

    fn cell(&self, index: usize) -> [f32; 4] {
        let col = (index % Self::COLS) as f32;
        let row = (index / Self::COLS) as f32;
        [
            self.x + (col + Self::INSET) * self.pitch,
            self.y + (row + Self::INSET) * self.pitch,
            self.pitch,
            self.pitch,
        ]
    }
}

fn marker(
    f: &mut UiFrame<'_>,
    [cx, cy, d]: [f32; 3],
    hover: f32,
    focused: bool,
    moving: bool,
    has_icon: bool,
) {
    let accent = f.theme.accent;
    if focused || moving || hover > 0. {
        // A transparent center lets the workspace tint show through the focus ring.
        // Wider borders trigger floating-panel shadows in the glass shader.
        let stroke = if focused || moving {
            f.border_w.min(1.25).min(d * 0.2)
        } else {
            0.
        };
        let mut fill = accent;
        fill[3] = if moving { 0.16 } else { 0.065 * hover };
        let r = d * 0.5;
        f.surface(cx - r, cy - r, d, d, r, stroke, fill, accent, 0., 0.);
    }
    if !has_icon {
        let r = d * 0.19;
        let mut ink = accent;
        ink[3] = 0.72;
        f.surface(cx - r, cy - r, 2. * r, 2. * r, r, 0., ink, [0.; 4], 0., 0.);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    f: &mut UiFrame<'_>,
    areas_px: &mut Areas,
    state: &CompState,
    control: &ControlState,
    apps: &mut AppsState,
    drawer: &DrawerWindowState,
    metrics: neuzot_ui::shell::ShellMetrics,
    lang: crate::config::UiLanguage,
    [x, y, w, h]: [f32; 4],
) {
    let s = unit(drawer.sidebar_width() as f32 * f.scale, f.scale);
    let th = f.theme;
    let gap = metrics.tight * s / f.scale;
    let small = 12. * s;
    let intent = matches!(
        f.hovered,
        Some(MapFocus(_) | Workspace(_) | MoveHere(..) | BeginMove(_))
    ) || state.moving.is_some()
        || state.drag.is_some();
    let stacked = drawer.compact && w < 128. * s;
    let row = (32. * s).min(h * 0.16);
    let head = if stacked { row * 2. } else { row };
    let button_w = 28. * s;
    let open_w = if drawer.compact { (w - button_w).min(56. * s) } else { 0. };
    let space = if stacked { w } else { w - open_w - button_w };
    areas_px.push((Area::Clock, [x, y, space, row]));
    let clock = &control.sidebar_time;
    let date = &control.sidebar_date;
    let (time_w, text_unit) = if space >= 99. * s && !date.is_empty() {
        let u = s.min(space / 123.);
        let width = 65. * u;
        label(f, [x + width, y, space - width, row], date, 9.25 * u, false);
        (width, u)
    } else {
        (space, s)
    };
    label(f, [x, y, time_w, row], clock, (time_w / 3.4).min(19. * text_unit), true);
    let by = y + head - row;
    let icon = if th.is_light > 0.5 { "moon" } else { "sun" };
    f.ghost_icon_button(
        &metrics,
        [x + w - open_w - button_w, by, button_w, row],
        icon,
        th.text_secondary,
        ToggleLightDark,
    );
    if drawer.compact {
        let open = if open_w < 50. * s {
            lang.pick("열기", "Open")
        } else if matches!(drawer.side, crate::state::drawer::DrawerSide::Right) {
            lang.pick("« 열기", "« Open")
        } else {
            lang.pick("열기 »", "Open »")
        };
        f.menu_button(
            [x + w - open_w, by, open_w, row],
            ToggleCompact,
            open,
            12. * s,
            false,
        );
    }
    let top = y + head + gap;
    let mut slots: Vec<_> = state
        .windows
        .iter()
        .map(|win| (win.workspace, win.id))
        .collect();
    slots.sort_by_key(|&(workspace, _)| workspace);
    // Keep room for both pages even on a short output with many windows.
    let detail_h = if !state.windows.is_empty() || state.move_failed { 28. * s } else { 0. };
    let available = h - head - 3. * gap - detail_h;
    let context_h = (248. * f.scale).min(available * 0.7);
    let max_grid = ((h - head - 2. * gap) * 0.55).min(available - context_h).max(s);
    let grid_for = |bands: &[(usize, usize)]| {
        MarkerGrid::new(
            x,
            top,
            w,
            max_grid,
            bands.iter().map(|(_, n)| n).sum(),
        )
    };
    let mut groups = bands(&slots, state.active_workspace, state.moving.is_some());
    let mut grid = grid_for(&groups);
    // Targets always use the committed order, even if a preview wraps a row.
    let mut first = 0;
    for &(workspace, lines) in &groups {
        let [_, upper, _, pitch] = grid.cell(first);
        let row = state.moving.map_or(Workspace(workspace), |id| MoveHere(id, workspace));
        f.hitbox_px(grid.x, upper, grid.bounds()[2], lines as f32 * pitch, row);
        if state.moving.is_none() {
            for (j, &(_, id)) in slots.iter().filter(|v| v.0 == workspace).enumerate() {
                let [left, upper, width, height] = grid.cell(first + j);
                f.hitbox_px(left, upper, width, height, MapFocus(id));
            }
        }
        first += lines * MarkerGrid::COLS;
    }
    let dropped = preview(state, f.hovered, &mut slots).map(|i| slots[i]);
    if dropped.is_some() {
        groups = bands(&slots, state.active_workspace, false);
        grid = grid_for(&groups);
    }
    areas_px.push((Area::WorkspaceMinimap, grid.bounds()));
    let [gx, gy, gw, gh] = grid.bounds();
    let mut outline = th.hairline_border;
    outline[3] *= 0.5;
    let mut fill = th.accent;
    fill[3] = if intent { 0.032 } else { 0.014 };
    f.surface(
        gx,
        gy,
        gw,
        gh,
        (10. * s).min(gw * 0.15),
        f.border_w.min(1.25),
        fill,
        outline,
        0.,
        0.,
    );
    let mut first = 0;
    for (workspace, lines) in groups {
        let [_, upper, _, pitch] = grid.cell(first);
        let row_h = lines as f32 * pitch;
        let row = state.moving.map_or(Workspace(workspace), |id| MoveHere(id, workspace));
        let target = dropped.is_some_and(|v| v.0 == workspace) || f.is_hovered(row);
        let active = workspace == state.active_workspace;
        let pad = (pitch * 0.04).min(2. * s);
        if active || target {
            fill[3] = if target { 0.10 } else { 0.048 };
            f.surface(
                gx + pad,
                upper + pad,
                gw - 2. * pad,
                row_h - 2. * pad,
                pitch * 0.17,
                0.,
                fill,
                [0.; 4],
                0.,
                0.,
            );
        }
        let mut windows = slots.iter().filter(|v| v.0 == workspace);
        for i in first..first + lines * MarkerGrid::COLS {
            let [left, upper, pitch, _] = grid.cell(i);
            let cx = left + pitch * 0.5;
            let cy = upper + pitch * 0.5;
            let Some(&(_, id)) = windows.next() else {
                let radius = (pitch * 0.041).max(f.scale).min(pitch * 0.13);
                let mut ink = th.accent;
                ink[3] = if target { 0.58 } else { 0.34 };
                f.surface(
                    cx - radius,
                    cy - radius,
                    2. * radius,
                    2. * radius,
                    radius,
                    0.,
                    ink,
                    [0.; 4],
                    0.,
                    0.,
                );
                continue;
            };
            let Some(win) = state.windows.iter().find(|v| v.id == id) else {
                continue;
            };
            let d = pitch * 0.81;
            let app = window_app(&apps.all_apps, &win.app_id);
            let icon = if d >= 12. * f.scale {
                window_icon(&mut apps.icon_path_cache, app, &win.app_id, &th.icon_theme)
            } else {
                None
            };
            let alert = control
                .snapshot
                .notifications
                .iter()
                .any(|note| note.matches_app(&win.app_id, app));
            // The preview moves the dragged window to the destination. Never tint
            // the displaced window just because its old hitbox is under the pointer.
            let moving = state.moving == Some(id) || state.drag.is_some_and(|v| v.0 == id);
            let hover = if state.drag.is_none() {
                f.hover_factor(MapFocus(id), false)
            } else {
                0.
            };
            marker(f, [cx, cy, d], hover, win.is_focused, moving, icon.is_some());
            if let Some(path) = icon {
                let size = (d * 0.48).max(14. * f.scale).min(d * 0.65);
                f.icons.push(IconItem::from_file(
                    path,
                    cx - size * 0.5,
                    cy - size * 0.5,
                    size,
                ));
            }
            if alert {
                let bx = cx + d * 0.37;
                let by = cy - d * 0.37;
                let mut edge = th.bg_base;
                edge[3] = 1.0;
                let radius = (d * 0.085).max(2. * f.scale).min(d * 0.12);
                for (r, tint) in [(radius * 1.36, edge), (radius, th.danger)] {
                    f.surface(bx - r, by - r, 2. * r, 2. * r, r, 0., tint, [0.; 4], 0., 0.);
                }
            }
        }
        first += lines * MarkerGrid::COLS;
    }
    let at = top + gh;
    let line = 28. * s;
    let focus = state.windows.iter().find(|v| v.is_focused);
    let hover = state
        .windows
        .iter()
        .find(|v| f.hovered == Some(MapFocus(v.id)));
    let detail = if state.move_failed {
        Some(lang.pick("이동 실패", "Move failed"))
    } else if state.moving.is_some() {
        Some(lang.pick("위치 선택", "Choose a slot"))
    } else if intent {
        let dragged = state
            .drag
            .and_then(|(id, _, _)| state.windows.iter().find(|v| v.id == id));
        dragged.or(hover).or(focus).map(|v| {
            if v.title.is_empty() {
                v.app_id.as_str()
            } else {
                v.title.as_str()
            }
        })
    } else {
        None
    };
    if let Some(detail) = detail
        && at + line <= y + h
    {
        let movable =
            focus.filter(|win| state.drag.is_none() && hover.is_none_or(|v| v.id == win.id));
        let end = if movable.is_some() {
            line.min(w * 0.36)
        } else {
            0.
        };
        areas_px.push((Area::WindowDetail, [x, at, w - end, line]));
        label(f, [x, at, w - end, line], detail, small, false);
        if let Some(win) = movable {
            let action = BeginMove(win.id);
            button(
                f,
                [x + w - end, at, end, line],
                if state.moving.is_some() { "×" } else { "↕" },
                action,
                16. * s,
                state.moving.is_some(),
            );
        }
    }
    // Reserve one compact line next to occupied workspaces so playback controls
    // never slide out from under the pointer when the minimap loses hover.
    let next = at + detail_h + 2. * gap;
    sidebar_context::draw(f, areas_px, control, [x, next, w, y + h - next], s, lang);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::comp_ipc::OpenWindow;

    #[test]
    fn square_grid_wraps_within_each_workspace() {
        let slots: Vec<_> = (1..=10).map(|id| (1, id)).collect();
        assert_eq!(bands(&slots[..9], 1, false), [(1, 3)]);
        assert_eq!(bands(&slots, 1, false), [(1, 4)]);
        assert_eq!(bands(&[(1, 1), (2, 2)], 1, false), [(1, 1), (2, 1), (3, 1)]);
        assert_eq!(
            bands(&[(1, 1), (1, 2), (1, 3), (1, 4), (3, 5)], 1, false),
            [(1, 2), (3, 1)]
        );
        for scale in [1., 2.] {
            let g = MarkerGrid::new(0., 0., 325. * scale, 700. * scale, 3);
            assert_eq!(g.bounds()[2], g.bounds()[3]);
            assert_eq!(g.cell(1)[0] - g.cell(0)[0], g.cell(3)[1] - g.cell(0)[1]);
            assert_eq!(g.cell(3)[0], g.cell(0)[0]);
            let tall = MarkerGrid::new(0., 0., 325. * scale, 700. * scale, 4);
            assert_eq!(tall.bounds()[3], g.bounds()[3] + g.pitch);
        }
    }

    #[test]
    fn preview_matches_compositor_insertion_swap_and_append() {
        let state = CompState {
            windows: [(1, 1), (2, 1), (3, 2)]
                .into_iter()
                .map(|(id, workspace)| OpenWindow {
                    id,
                    workspace,
                    ..Default::default()
                })
                .collect(),
            drag: Some((3, 0., 0.)),
            ..Default::default()
        };
        let mut slots = [(1, 1), (1, 2), (2, 3)];
        assert_eq!(preview(&state, Some(MapFocus(2)), &mut slots), Some(1));
        assert_eq!(slots, [(1, 1), (1, 3), (1, 2)]);
        let state = CompState {
            drag: Some((1, 0., 0.)),
            ..state
        };
        assert_eq!(preview(&state, Some(MapFocus(2)), &mut slots), Some(2));
        assert_eq!(slots, [(1, 2), (1, 3), (1, 1)]);
        assert_eq!(preview(&state, Some(Workspace(2)), &mut slots), Some(2));
        assert_eq!(slots, [(1, 2), (1, 3), (2, 1)]);
        assert_eq!(preview(&state, Some(MapFocus(999)), &mut slots), None);
    }
}
