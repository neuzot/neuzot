use crate::config::UiLanguage;
use crate::renderer::{TextAlign, TextItem};
use crate::state::{
    DomainState,
    drawer::DrawerWindowState,
    files::{Action, Busy, FilesState, Location, Notice, Row},
    scrollbar::{ScrollBar, ScrollTarget},
};
use crate::ui::{
    ButtonFlags, ButtonStyle, ClickAction::Files, UiFrame, popover::fit_label,
    selection_range_for_display, tabs::TabDrawCtx,
};
use glyphon::Color;
use neuzot_file_system::Kind;
use neuzot_ui::shell::ShellMetrics;

mod preview;
pub(crate) use preview::TextLayout;

// Keep the end of a path and the extension of a long filename visible. These
// abbreviations are only for display. Actions always use the original path.
fn fit_item(label: &str, width: f32, fs: f32) -> String {
    if label.contains('/') {
        let reversed: String = label.chars().rev().collect();
        return fit_label(&reversed, width, fs).chars().rev().collect();
    }
    let short = fit_label(label, width, fs);
    if short.ends_with('…')
        && short != label
        && let Some((stem, extension)) = label.rsplit_once('.')
        && !stem.is_empty()
        && !extension.is_empty()
        && extension.len() <= 10
        && extension.chars().all(|c| c.is_ascii_alphanumeric())
    {
        let room = width - (1 + extension.len()) as f32 * 0.68 * fs;
        // Preserve adjacent revision numbers such as report-01 and report-02.
        if let Some((at, _)) = stem.char_indices().nth_back(2) {
            let (prefix, tail) = stem.split_at(at);
            let tail_w = tail
                .chars()
                .map(|c| if c.is_ascii() { 0.68 } else { 1.05 })
                .sum::<f32>()
                * fs;
            if !tail.chars().any(char::is_control) && room - tail_w >= 2.2 * fs {
                return format!("{}{tail}.{extension}", fit_label(prefix, room - tail_w, fs));
            }
        }
        if room >= fs * 2. {
            return format!("{}.{}", fit_label(stem, room, fs), extension);
        }
    }
    short
}

fn text(
    frame: &mut UiFrame<'_>,
    [x, y, w, h]: [f32; 4],
    label: &str,
    fs: f32,
    color: Color,
    bold: bool,
) {
    if w <= 0.0 {
        return;
    }
    frame.texts.push(TextItem {
        spans: vec![],
        text: fit_item(label, w, fs),
        left: x,
        top: y + (h - fs * 1.25) * 0.5,
        width: w,
        height: (fs * 1.35).min(h),
        font_size: fs,
        color,
        bold,
        align: TextAlign::Left,
        clip_y: Some([y, y + h]),
    });
}

fn button(
    frame: &mut UiFrame<'_>,
    rect: [f32; 4],
    label: &str,
    fs: f32,
    action: Action,
    primary: bool,
) {
    let [x, y, w, h] = rect;
    frame.button_styled(
        if primary {
            ButtonStyle::Primary
        } else {
            ButtonStyle::Secondary
        },
        [x, y, w, h, frame.radius_sm],
        label,
        (fs, frame.theme.text_primary),
        ButtonFlags {
            active: false,
            force_hover: false,
            bold: primary,
        },
        Files(action),
    );
}

fn icon(
    frame: &mut UiFrame<'_>,
    f: &FilesState,
    m: ShellMetrics,
    rect: [f32; 4],
    action: Action,
    glyph: &'static str,
) {
    let active = match action {
        Action::ToggleHidden => f.show_hidden,
        Action::TogglePreview => f.preview.enabled,
        Action::TogglePlayback => f.preview.playing,
        _ => false,
    };
    if active {
        let [x, y, w, h] = rect;
        frame.surface(
            x,
            y,
            w,
            h,
            frame.radius_sm,
            frame.border_w,
            frame.theme.bg_elevated,
            frame.theme.accent,
            0.2,
            0.,
        );
    }
    if f.allowed(action) {
        let color = if active {
            frame.theme.text_accent
        } else {
            frame.theme.text_secondary
        };
        frame.ghost_icon_button(&m, rect, glyph, color, Files(action));
    } else {
        let [x, y, size] = m.icon_bounds(rect);
        let [r, g, b, _] = frame.theme.text_secondary.as_rgba();
        frame.lucide_icon(glyph, Color::rgba(r, g, b, 85), x, y, size);
    }
}

fn toolbar(frame: &mut UiFrame<'_>, f: &FilesState, ctx: &TabDrawCtx<'_>, lang: UiLanguage) {
    use Action::*;
    let m = ctx.metrics;
    let (x, y, w) = (ctx.body_x, ctx.body_y, ctx.avail_w);
    let h = m.button;
    let segment = ((w - 4. * h - m.gap) / 2.).min(5.5 * m.label);
    let th = frame.theme;
    frame.surface(
        x,
        y,
        segment * 2.,
        h,
        frame.radius_sm,
        frame.border_w,
        th.bg_elevated,
        th.hairline_border,
        0.,
        0.,
    );
    for (i, action) in [Local, Store].into_iter().enumerate() {
        let active = (action == Local) == f.page.local();
        let left = x + segment * i as f32;
        if active {
            frame.surface(
                left,
                y,
                segment,
                h,
                frame.radius_sm,
                frame.border_w,
                th.bg_surface_high,
                th.hairline_border,
                0.25,
                0.,
            );
        }
        frame.button_styled(
            ButtonStyle::Ghost,
            [left, y, segment, h, frame.radius_sm],
            action.label(lang),
            (
                m.label,
                if active {
                    th.text_accent
                } else {
                    th.text_secondary
                },
            ),
            ButtonFlags {
                active,
                force_hover: false,
                bold: active,
            },
            Files(action),
        );
    }
    let right = x + w;
    if f.page.local() {
        for (index, (act, glyph)) in [
            (NewFile, "file-plus"),
            (NewFolder, "folder-plus"),
            (ToggleHidden, "eye-off"),
        ]
        .into_iter()
        .enumerate()
        {
            icon(
                frame,
                f,
                m,
                [right - (4 - index) as f32 * h, y, h, h],
                act,
                glyph,
            );
        }
    } else if f.page.more {
        let bw = (7. * m.label).min(w - 2. * segment - h - m.gap);
        button(
            frame,
            [right - h - bw, y, bw, h],
            More.label(lang),
            m.caption,
            More,
            false,
        );
    }
    icon(frame, f, m, [right - h, y, h, h], Refresh, "refresh-cw");
    let top = y + h + m.gap;
    let mut start = x;
    if f.page.local() {
        icon(frame, f, m, [start, top, h, h], Home, "home");
        start += h;
    }
    if f.page.local() || f.page.location != Location::Spaces {
        icon(frame, f, m, [start, top, h, h], Up, "arrow-up");
        start += h + m.tight;
    } else {
        let [ix, iy, size] = m.icon_bounds([start, top, h, h]);
        frame.lucide_icon("layers", th.text_accent, ix, iy, size);
        start += h + m.tight;
    }
    let count = format!(
        "{}{}",
        f.page.filtered.len(),
        if f.page.more { "+" } else { "" }
    );
    let cw = (count.len() as f32 * 0.7 + 1.) * m.caption;
    let title = f.location_name(lang);
    let count_x = right - h - m.tight - cw;
    let remaining = count_x - start;
    text(
        frame,
        [start, top, remaining, h],
        &title,
        m.body,
        th.text_primary,
        true,
    );
    text(
        frame,
        [count_x, top, cw, h],
        &count,
        m.caption,
        th.text_secondary,
        false,
    );
    icon(frame, f, m, [right - h, top, h, h], TogglePreview, "eye");
}

fn field(
    frame: &mut UiFrame<'_>,
    drawer: &mut DrawerWindowState,
    f: &mut FilesState,
    ctx: &mut TabDrawCtx<'_>,
    y: f32,
    lang: UiLanguage,
) {
    let m = ctx.metrics;
    let (x, w, h) = (ctx.body_x, ctx.avail_w, m.field);
    let th = frame.theme;
    let Some(input) = f.input() else {
        return;
    };
    let (value, cursor) = rice_input::format_input_text(&input.text, input.cursor, ctx.ime_preedit);
    let empty = value.is_empty();
    let editing = f.editing.is_some();
    let focused = ctx.focused && f.busy != Some(Busy::Changing);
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
    let left = x + if editing { m.gap } else { h };
    let width = w - (left - x) - m.gap;
    let fs = m.body;
    let line = fs * 1.25;
    let top = y + (h - line) / 2.;
    if !editing {
        if empty {
            let [ix, iy, size] = m.icon_bounds([x, y, h, h]);
            frame.lucide_icon("search", th.text_secondary, ix, iy, size);
        } else {
            frame.ghost_icon_button(
                &m,
                [x, y, h, h],
                "x",
                th.text_secondary,
                Files(Action::Clear),
            );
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
    f.input_scroll = scroll;
    frame.texts.push(TextItem {
        spans: vec![],
        text: if empty {
            f.input_label(lang).to_string()
        } else {
            value
        },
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
}

fn size_label(bytes: u64) -> String {
    let mut value = bytes as f64;
    for suffix in ["B", "KB", "MB", "GB", "TB"] {
        if value < 1000. || suffix == "TB" {
            return if suffix == "B" || value >= 10. {
                format!("{value:.0} {suffix}")
            } else {
                format!("{value:.1} {suffix}")
            };
        }
        value /= 1000.;
    }
    unreachable!()
}

fn list(
    frame: &mut UiFrame<'_>,
    f: &mut FilesState,
    ctx: &TabDrawCtx<'_>,
    [x, top, w, height]: [f32; 4],
    lang: UiLanguage,
) {
    let m = ctx.metrics;
    let th = frame.theme;
    if height < m.field {
        return;
    }
    let row_h = m.field;
    let page = &mut f.page;
    page.set_capacity((height / row_h).floor() as usize);
    let max = page.filtered.len().saturating_sub(page.capacity);
    let width = if max > 0 { w - 15. * ctx.s } else { w };
    // A split list is narrower than the column used to derive ShellMetrics.
    // Keep the whole row clickable and give the filename the space formerly
    // occupied by padding around the two icons.
    let split = w < ctx.avail_w;
    let leading = if split {
        m.icon + m.gap + m.tight
    } else {
        row_h
    };
    let trailing = if split { m.button } else { row_h };
    let name_size = if split && width < 16. * m.body {
        m.label
    } else {
        m.body
    };
    if page.filtered.is_empty() {
        if let Some(error) = page.load_error
            && f.busy.is_none()
        {
            text(
                frame,
                [x, top, w, row_h],
                error.text(lang),
                m.caption,
                th.text_danger,
                false,
            );
            if height >= row_h + m.button {
                button(
                    frame,
                    [x, top + row_h, 8. * m.label, m.button],
                    Action::Retry.label(lang),
                    m.label,
                    Action::Retry,
                    false,
                );
            }
            return;
        }
        let message = f.empty_label(lang);
        text(
            frame,
            [x + m.gap, top, w - 2. * m.gap, row_h],
            message,
            m.label,
            th.text_secondary,
            false,
        );
        return;
    }
    for (pos, &index) in page
        .filtered
        .iter()
        .enumerate()
        .skip(page.scroll)
        .take(page.capacity)
    {
        let row = &page.rows[index];
        let y = top + (pos - page.scroll) as f32 * row_h;
        let select = Files(Action::Select(index));
        let open = Files(Action::Activate(index));
        let selected = pos == page.selected;
        let hover = frame
            .hover_factor(select, false)
            .max(frame.hover_factor(open, false));
        if selected || hover > 0. {
            frame.surface(
                x,
                y,
                width,
                row_h,
                frame.radius_sm,
                0.,
                if selected {
                    th.bg_surface_high
                } else {
                    th.bg_elevated
                },
                th.hairline_border,
                if selected { 0.22 } else { 0. },
                hover,
            );
        }
        if selected {
            frame.surface(
                x,
                y + m.gap,
                m.focus_line,
                row_h - 2. * m.gap,
                ctx.s,
                0.,
                th.accent,
                th.accent,
                0.,
                0.,
            );
        }
        let (glyph, folder, detail) = match row {
            Row::Local(e) => {
                let folder = e.kind() == Kind::Folder;
                let glyph = if e.is_link() {
                    "link"
                } else if folder {
                    "folder"
                } else {
                    "file"
                };
                (glyph, folder, e.size().map(size_label).unwrap_or_default())
            }
            Row::Space(s) => ("layers", true, s.intent.clone()),
            Row::Object(o) => ("file", false, o.mime_type.clone()),
        };
        let [ix, iy, size] = m.icon_bounds([x, y, leading, row_h]);
        frame.lucide_icon(
            glyph,
            if folder {
                th.text_accent
            } else {
                th.text_secondary
            },
            ix,
            iy,
            size,
        );
        let info = if width > m.body * 22. && !detail.is_empty() {
            (width * 0.28).min(12. * m.caption)
        } else {
            0.
        };
        let title_w = width - leading - trailing - info;
        text(
            frame,
            [x + leading, y, title_w, row_h],
            &row.name(),
            name_size,
            if selected {
                th.text_accent
            } else {
                th.text_primary
            },
            selected,
        );
        if info > 0. {
            text(
                frame,
                [x + leading + title_w, y, info, row_h],
                &detail,
                m.caption,
                th.text_secondary,
                false,
            );
        }
        if f.busy.is_none() {
            frame.hitbox_px(x, y, width - trailing, row_h, select);
            if row.can_open() {
                frame.ghost_icon_button(
                    &m,
                    [x + width - trailing, y, trailing, row_h],
                    if folder {
                        "chevron-right"
                    } else {
                        "external-link"
                    },
                    th.text_secondary,
                    open,
                );
            }
        }
    }
    frame.scroll_indicator(
        x + w,
        top,
        height,
        ScrollBar::new(ScrollTarget::Files, max, page.capacity, page.scroll),
    );
}

fn footer(frame: &mut UiFrame<'_>, f: &FilesState, ctx: &TabDrawCtx<'_>, lang: UiLanguage) {
    use Action::*;
    let copied = f.notice == Some(Notice::Copied);
    let m = ctx.metrics;
    let (x, w, h) = (ctx.body_x, ctx.avail_w, m.button);
    let y = ctx.body_y + ctx.body_h - h;
    let th = frame.theme;
    if f.page.load_error.is_some() && f.busy.is_none() {
        return;
    }
    let hover = match frame.hovered {
        Some(Files(act)) if !matches!(act, Select(_) | Activate(_)) => Some(act),
        _ => None,
    };
    let (hint, color) = if let Some(status) = f.status(lang) {
        (
            status.to_string(),
            if f.notice
                .is_some_and(|n| !matches!(n, Notice::Trashed | Notice::Copied))
            {
                th.text_danger
            } else {
                th.text_accent
            },
        )
    } else if let Some(act) = hover {
        (
            format!(
                "{}   {}",
                f.action_name(act, lang).unwrap_or_default(),
                f.shortcut(act)
            ),
            th.text_secondary,
        )
    } else if let Some(row) = f.page.current() {
        let hint = match row {
            Row::Local(e) if e.is_link() => {
                format!("{} · {}", lang.pick("링크", "Link"), row.name())
            }
            Row::Local(e) => e.size().map_or_else(
                || row.name().into_owned(),
                |size| format!("{} · {}", size_label(size), row.name()),
            ),
            Row::Object(o) => o.backing_path.clone(),
            Row::Space(s) if !s.intent.is_empty() => s.intent.clone(),
            Row::Space(s) => s.name.clone(),
        };
        (hint, th.text_secondary)
    } else {
        (String::new(), th.text_secondary)
    };
    text(frame, [x, y - h, w, h], &hint, m.caption, color, false);
    frame.surface(
        x,
        y - h,
        w,
        ctx.s,
        0.,
        0.,
        th.hairline_border,
        [0.; 4],
        0.,
        0.,
    );
    let actions = [
        (CopyPath, if copied { "check" } else { "copy" }),
        (Terminal, "terminal"),
        (Attach, "paperclip"),
        (Rename, "pencil"),
        (Trash, "trash"),
    ];
    let count = match f.page.location {
        Location::Local(_) => 5,
        Location::Objects(_) => 3,
        Location::Spaces => 0,
    };
    let open_w = (w - h * count as f32 - m.gap).clamp(3.6 * m.label, 6. * m.label);
    if f.allowed(Open) {
        button(
            frame,
            [x, y, open_w, h],
            Open.label(lang),
            m.label,
            Open,
            true,
        );
    }
    if count == 0 {
        return;
    }
    let slot = ((w - open_w - m.gap) / count as f32).min(3.6 * m.label);
    let start = x + open_w + m.gap;
    for (i, &(act, glyph)) in actions.iter().take(count).enumerate() {
        let left = if act == Trash {
            x + w - slot
        } else {
            start + i as f32 * slot
        };
        icon(frame, f, m, [left, y, slot, h], act, glyph);
    }
}

fn edit(
    frame: &mut UiFrame<'_>,
    drawer: &mut DrawerWindowState,
    f: &mut FilesState,
    ctx: &mut TabDrawCtx<'_>,
    lang: UiLanguage,
    action: Action,
) {
    let m = ctx.metrics;
    let (x, y, w, h) = (ctx.body_x, ctx.body_y, ctx.avail_w, m.button);
    let th = frame.theme;
    let trash = action == Action::Trash;
    text(
        frame,
        [x, y, w, h],
        action.label(lang),
        m.heading,
        th.text_primary,
        true,
    );
    let detail = f.edit_detail(action, lang);
    text(
        frame,
        [x, y + h, w, h],
        &detail,
        m.label,
        th.text_secondary,
        false,
    );
    let top = y + 2. * h + m.gap;
    if trash {
        text(
            frame,
            [x, top, w, m.field],
            f.trash_question(lang),
            m.label,
            th.text_primary,
            false,
        );
    } else {
        field(frame, drawer, f, ctx, top, lang);
    }
    let status_y = top + m.field;
    if let Some(message) = f.status(lang) {
        text(
            frame,
            [x, status_y, w, h],
            message,
            m.caption,
            th.text_danger,
            false,
        );
    }
    if !f.allowed(Action::Confirm) {
        return;
    }
    let bw = ((w - m.gap) / 2.).min(8. * m.label);
    let controls_y = status_y + h + m.gap;
    button(
        frame,
        [x + w - 2. * bw - m.gap, controls_y, bw, h],
        Action::Cancel.label(lang),
        m.label,
        Action::Cancel,
        false,
    );
    let confirm = match action {
        Action::Rename => action.label(lang),
        Action::Trash => lang.pick("옮기기", "Trash"),
        _ => lang.pick("만들기", "Create"),
    };
    if trash {
        frame.button_styled(
            ButtonStyle::Subtle,
            [x + w - bw, controls_y, bw, h, frame.radius_sm],
            confirm,
            (m.label, th.text_danger),
            ButtonFlags {
                active: false,
                force_hover: false,
                bold: true,
            },
            Files(Action::Confirm),
        );
    } else {
        button(
            frame,
            [x + w - bw, controls_y, bw, h],
            confirm,
            m.label,
            Action::Confirm,
            true,
        );
    }
}

pub(crate) fn draw_files_tab(domain: &mut DomainState, ctx: &mut TabDrawCtx<'_>) {
    let lang = domain.theme.ui_config.language;
    let drawer = &mut domain.drawer;
    let f = &mut domain.files;
    let mut frame = UiFrame::new(ctx.s, &domain.theme.theme, drawer.hovered_action)
        .with_hover_t(drawer.anim_hover_t);
    drawer.active_input_box = None;
    f.preview.bounds = [0.; 4];
    f.preview.viewport = [0.; 4];
    let m = ctx.metrics;
    if let Some(action) = f.editing {
        edit(&mut frame, drawer, f, ctx, lang, action);
    } else {
        f.page.sync_filter(ctx.ime_preedit, f.show_hidden);
        toolbar(&mut frame, f, ctx, lang);
        let y = ctx.body_y + 2. * (m.button + m.gap);
        field(&mut frame, drawer, f, ctx, y, lang);
        let top = y + m.field + m.gap;
        let bottom = ctx.body_y + ctx.body_h - 2. * m.button - m.tight;
        let area = [ctx.body_x, top, ctx.avail_w, bottom - top];
        if f.preview.enabled
            && let Some(split) = preview::split(area, m, ctx.s)
        {
            list(&mut frame, f, ctx, split.list, lang);
            preview::draw(&mut frame, f, ctx, lang, split);
        } else {
            list(&mut frame, f, ctx, area, lang);
        }
        footer(&mut frame, f, ctx, lang);
    }
    ctx.capsules.append(&mut frame.capsules);
    ctx.icons.append(&mut frame.icons);
    ctx.texts.append(&mut frame.texts);
    ctx.hitboxes.append(&mut frame.hitboxes);
}

#[test]
fn long_labels_keep_the_extension_or_final_directory() {
    let label = fit_item("여행 일정과 준비물 · 버스 및 열차 예약 내역.md", 115., 13.);
    assert!(
        label.starts_with('여') && label.ends_with("내역.md"),
        "{label}"
    );
    let path = fit_item("~/documents/reports/2026/taken.txt", 165., 13.);
    assert!(
        path.starts_with('…') && path.ends_with("/taken.txt"),
        "{path}"
    );
    assert_eq!(fit_item("new folder", 180., 13.), "new folder");
    assert_ne!(
        fit_item("report-00.csv", 140., 16.),
        fit_item("report-01.csv", 140., 16.)
    );
}
