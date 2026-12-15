//! Common search field and compact view selector for apps and file sources.
use super::text;
use crate::{
    renderer::{TextAlign, TextItem},
    state::{DomainState, apps_state::AppsViewMode, drawer::DrawerWindowState, files::Action},
    ui::{ClickAction, UiFrame, selection_range_for_display, tabs::TabDrawCtx},
};
use neuzot_ui::shell::ShellMetrics;

pub(crate) fn height(m: ShellMetrics, show_search: bool) -> f32 {
    if show_search { m.field } else { m.button }
}

/// Return the left edge so the search field and settings label share the same gutter.
pub(crate) fn view_switch(
    frame: &mut UiFrame<'_>,
    m: ShellMetrics,
    [right, center]: [f32; 2],
    mode: AppsViewMode,
    position: f32,
) -> f32 {
    let s = frame.scale;
    let side = (m.button / s).round().clamp(24., ShellMetrics::BUTTON) * s;
    let w = side * AppsViewMode::ALL.len() as f32;
    let x = right - w;
    let y = (center - side * 0.5).round();
    let th = frame.theme;
    frame.surface(
        x,
        y,
        w,
        side,
        frame.radius_sm,
        frame.border_w,
        th.bg_elevated,
        th.hairline_border,
        0.,
        0.,
    );
    let inset = 2. * s;
    let size = side - 2. * inset;
    let selected = [
        x + side * position.clamp(0., 2.) + inset,
        y + inset,
        size,
        size,
    ];
    frame.menu_highlight(
        selected,
        ClickAction::AppsSetViewMode(mode),
        true,
        false,
        1.,
    );
    for (i, target) in AppsViewMode::ALL.into_iter().enumerate() {
        let left = x + side * i as f32;
        let action = ClickAction::AppsSetViewMode(target);
        let color = if target == mode {
            th.text_accent
        } else {
            frame.menu_highlight(
                [left + inset, y + inset, size, size],
                action,
                false,
                false,
                1.,
            );
            if frame.is_hovered(action) {
                th.text_primary
            } else {
                th.text_secondary
            }
        };
        let glyphs = ShellMetrics {
            icon: m.icon.min(16. * s),
            ..m
        };
        let [ix, iy, icon] = glyphs.icon_bounds([left, y, side, side]);
        frame.lucide_icon(target.icon(), color, ix, iy, icon);
        frame.hitbox_px(left, y, side, side, action);
    }
    x
}

pub(crate) fn draw(domain: &mut DomainState, ctx: &mut TabDrawCtx<'_>, app_count: Option<usize>) {
    let lang = domain.theme.ui_config.language;
    let drawer = &mut domain.drawer;
    let files = &mut domain.files;
    let th = &domain.theme.theme;
    let m = ctx.metrics;
    let mut frame =
        UiFrame::new(ctx.s, th, drawer.hovered_action).with_hover_t(drawer.anim_hover_t);
    let (x, y) = (ctx.body_x, ctx.body_y);
    let h = height(m, files.show_search);
    let left = view_switch(
        &mut frame,
        m,
        [x + ctx.avail_w, y + h / 2.],
        domain.apps.view_mode,
        drawer.anim_apps_view_t,
    );
    let w = left - x - m.gap;
    if files.show_search {
        let (input, label, action) = if app_count.is_some() {
            (
                &domain.apps.input,
                lang.pick("앱 검색", "Search apps"),
                ClickAction::AppsClearSearch,
            )
        } else {
            (
                &files.page.input,
                files.input_label(lang),
                ClickAction::Files(Action::Clear),
            )
        };
        // Leave room for the leading clear target and a multi-digit result count.
        let label = if w < m.body * 14. {
            lang.pick(label, "Search")
        } else {
            label
        };
        files.input_scroll = field(
            &mut frame,
            drawer,
            ctx,
            [y, w],
            Field {
                input,
                label,
                clear: Some(action),
                app_count,
                enabled: true,
            },
        );
    } else {
        drawer.active_input_box = None;
        files.input_scroll = 0.;
        let title = if let Some(total) = app_count {
            format!("{}  {total}", lang.pick("앱", "Apps"))
        } else {
            lang.pick("파일", "Files").to_owned()
        };
        text(
            &mut frame,
            [x, y, w, h],
            &title,
            m.label,
            th.text_primary,
            true,
        );
    }
    ctx.capsules.append(&mut frame.capsules);
    ctx.icons.append(&mut frame.icons);
    ctx.texts.append(&mut frame.texts);
    ctx.hitboxes.append(&mut frame.hitboxes);
}

pub(super) struct Field<'a> {
    pub input: &'a rice_input::InputBuffer,
    pub label: &'a str,
    pub clear: Option<ClickAction>,
    pub app_count: Option<usize>,
    pub enabled: bool,
}

pub(super) fn field(
    frame: &mut UiFrame<'_>,
    drawer: &mut DrawerWindowState,
    ctx: &mut TabDrawCtx<'_>,
    [y, w]: [f32; 2],
    Field {
        input,
        label,
        clear,
        app_count,
        enabled,
    }: Field<'_>,
) -> f32 {
    let m = ctx.metrics;
    let (x, h) = (ctx.body_x, m.field);
    let th = frame.theme;
    let (value, cursor) = rice_input::format_input_text(&input.text, input.cursor, ctx.ime_preedit);
    let empty = value.is_empty();
    let focused = ctx.focused && enabled;
    frame.surface(
        x,
        y,
        w,
        h,
        frame.radius_sm,
        frame.border_w,
        th.bg_elevated,
        if focused {
            th.accent
        } else {
            th.hairline_border
        },
        0.,
        0.,
    );
    let slot = h.min(ShellMetrics::FIELD * ctx.s);
    let left = x + if clear.is_some() { slot } else { m.gap };
    let fs = m.body;
    let mut width = w - (left - x) - m.gap;
    if let Some(total) = app_count {
        let value = total.to_string();
        // Avoid moving the query when filtering crosses a digit boundary.
        let count_w = (value.len().max(3) as f32 * 0.72 + 0.5) * m.caption;
        if width >= count_w + m.tight + 3.8 * fs {
            width -= count_w + m.tight;
            text(
                frame,
                [x + w - m.gap - count_w, y, count_w, h],
                &value,
                m.caption,
                th.text_secondary,
                false,
            );
        }
    }
    let width = width.max(ctx.s);
    let line = fs * 1.25;
    let top = y + (h - line) / 2.;
    if let Some(action) = clear {
        if empty {
            let [ix, iy, size] = m.icon_bounds([x, y, slot, h]);
            frame.lucide_icon("search", th.text_secondary, ix, iy, size);
        } else {
            frame.ghost_icon_button(&m, [x, y, slot, h], "x", th.text_secondary, action);
        }
    }
    let (cx, scroll) = if empty {
        (0., 0.)
    } else {
        ctx.measurer
            .measure_cursor_offset(&value, cursor, width, 100_000., fs)
    };
    if focused && (ctx.cursor_vis || !ctx.ime_preedit.is_empty()) {
        frame.surface(
            left + cx,
            top,
            m.focus_line,
            line,
            ctx.s,
            0.,
            ctx.cursor_bar_col,
            ctx.cursor_bar_col,
            0.,
            0.,
        );
    }
    if let Some((from, to)) = selection_range_for_display(input, ctx.ime_preedit) {
        for [rx, ry, rw, rh] in ctx
            .measurer
            .measure_selection_range_rects(&value, width, 100_000., fs, from, to)
        {
            let high = (ry - scroll).max(0.);
            let low = (ry + rh - scroll).min(line);
            if low > high {
                frame.surface(
                    left + rx,
                    top + high,
                    rw,
                    low - high,
                    ctx.s,
                    0.,
                    ctx.sel_bg_col,
                    ctx.sel_bg_col,
                    0.,
                    0.,
                );
            }
        }
    }
    drawer.active_input_box = Some((left, top, width, line, fs));
    *ctx.desired_ime_rect = Some([left + cx, top, m.focus_line, line]);
    frame.texts.push(TextItem {
        spans: vec![],
        text: if empty { label.to_string() } else { value },
        left,
        top: top - scroll,
        width,
        height: 100_000.,
        font_size: fs,
        color: if empty {
            th.text_secondary
        } else {
            th.text_primary
        },
        bold: false,
        align: TextAlign::Left,
        clip_y: Some([top, top + line]),
    });
    scroll
}
