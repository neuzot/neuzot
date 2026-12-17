//! Keep the content source distinct from the grid/list layout of the app launcher.
use super::text;
use crate::{
    config::UiLanguage,
    renderer::{TextAlign, TextItem},
    state::{DomainState, apps_state::AppsViewMode, drawer::DrawerWindowState, files::Action},
    ui::{ButtonFlags, ButtonStyle, ClickAction, UiFrame, selection_range_for_display, tabs::TabDrawCtx},
};
use neuzot_ui::shell::ShellMetrics;

// Reserve both layout buttons even in Files so the field and source targets stay put.
fn controls_width(m: ShellMetrics) -> f32 {
    8.4 * m.label + m.gap + 2. * m.button
}

pub(crate) fn height(m: ShellMetrics, width: f32, show_search: bool) -> f32 {
    if !show_search {
        m.button
    } else if width >= controls_width(m) + m.gap + 12. * m.body {
        m.field
    } else {
        m.button + m.gap + m.field
    }
}

pub(crate) fn view_switch(
    frame: &mut UiFrame<'_>,
    m: ShellMetrics,
    [x, y, w, h]: [f32; 4],
    lang: UiLanguage,
    mode: AppsViewMode,
    position: f32,
) {
    let th = frame.theme;
    let side = h.min(m.button);
    let segment = (4.2 * m.label).min((w - 2. * side - m.gap) * 0.5);
    let files = mode == AppsViewMode::Files;
    let radius = frame.radius_sm;
    frame.surface(
        x, y, 2. * segment, h, radius, frame.border_w,
        th.bg_elevated, th.hairline_border, 0., 0.,
    );
    for (left, label, action, active) in [
        (x, lang.pick("앱", "Apps"), ClickAction::ShowApps, !files),
        (x + segment, lang.pick("파일", "Files"), ClickAction::AppsSetViewMode(AppsViewMode::Files), files),
    ] {
        frame.menu_highlight([left, y, segment, h], action, active, false, 1.);
        frame.button_styled(
            ButtonStyle::Ghost,
            [left, y, segment, h, radius],
            label,
            (m.label.min(segment / 3.), if active { th.text_accent } else { th.text_secondary }),
            ButtonFlags { active, bold: active, force_hover: false },
            action,
        );
    }
    if files {
        return;
    }

    let layout_x = x + w - 2. * side;
    frame.surface(
        layout_x, y, 2. * side, h, radius, frame.border_w,
        th.bg_elevated, th.hairline_border, 0., 0.,
    );
    frame.menu_highlight(
        [layout_x + side * position.clamp(0., 1.), y, side, h],
        ClickAction::AppsSetViewMode(mode), true, false, 1.,
    );
    for (i, target) in [AppsViewMode::Grid, AppsViewMode::List].into_iter().enumerate() {
        let left = layout_x + side * i as f32;
        let action = ClickAction::AppsSetViewMode(target);
        let rect = [left, y, side, h];
        let color = if target == mode {
            th.text_accent
        } else {
            frame.menu_highlight(rect, action, false, false, 1.);
            if frame.is_hovered(action) { th.text_primary } else { th.text_secondary }
        };
        let [ix, iy, icon] = m.icon_bounds(rect);
        frame.lucide_icon(target.icon(), color, ix, iy, icon);
        frame.hitbox_px(left, y, side, h, action);
    }
}

pub(crate) fn draw(domain: &mut DomainState, ctx: &mut TabDrawCtx<'_>, app_count: Option<usize>) {
    let lang = domain.theme.ui_config.language;
    let drawer = &mut domain.drawer;
    let files = &mut domain.files;
    let th = &domain.theme.theme;
    let m = ctx.metrics;
    let mut frame =
        UiFrame::new(ctx.s, th, drawer.hovered_action).with_hover_t(drawer.anim_hover_t);
    let (x, y, w) = (ctx.body_x, ctx.body_y, ctx.avail_w);
    let h = height(m, w, files.show_search);
    let inline = files.show_search && h == m.field;
    let controls_w = if inline { controls_width(m) } else { w };
    let top = if inline { y + (m.field - m.button) * 0.5 } else { y };
    view_switch(
        &mut frame,
        m,
        [x, top, controls_w, m.button],
        lang,
        domain.apps.view_mode,
        drawer.anim_apps_view_t,
    );
    if files.show_search {
        let offset = if inline { controls_w + m.gap } else { 0. };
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
        // Keep compact headers short and leave room for the result count.
        let label = if !inline || w - offset < 14. * m.body {
            lang.pick(label, "Search")
        } else {
            label
        };
        files.input_scroll = field(
            &mut frame,
            drawer,
            ctx,
            [x + offset, y + h - m.field, w - offset],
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
        if let Some(total) = app_count {
            let room = w - controls_width(m) - m.gap;
            if room >= m.caption * 3. {
                text(
                    &mut frame,
                    [x + 8.4 * m.label + m.gap, y, room, h],
                    &total.to_string(),
                    m.caption,
                    th.text_secondary,
                    false,
                );
            }
        }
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
    [x, y, w]: [f32; 3],
    Field {
        input,
        label,
        clear,
        app_count,
        enabled,
    }: Field<'_>,
) -> f32 {
    let m = ctx.metrics;
    let h = m.field;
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
