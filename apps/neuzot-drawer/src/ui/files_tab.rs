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
    tabs::TabDrawCtx,
};
use glyphon::Color;
use neuzot_file_system::Kind;
use neuzot_ui::shell::ShellMetrics;

pub(super) mod header;
mod preview;
pub(crate) use preview::TextLayout;

// Keep the end of a path and the extension of a long filename visible. These
// abbreviations are only for display. Actions always use the original path.
pub(super) fn fit_item(label: &str, width: f32, fs: f32) -> String {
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

fn toolbar(frame: &mut UiFrame<'_>, f: &FilesState, ctx: &TabDrawCtx<'_>, y: f32, lang: UiLanguage) {
    use Action::*;
    let m = ctx.metrics;
    let (x, w) = (ctx.body_x, ctx.avail_w);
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

fn row_background(
    frame: &mut UiFrame<'_>,
    m: ShellMetrics,
    [x, y, w, h]: [f32; 4],
    selected: bool,
    active: bool,
    hover: f32,
) {
    let th = frame.theme;
    if selected || hover > 0. {
        frame.surface(
            x,
            y,
            w,
            h,
            frame.radius_sm,
            0.,
            if selected && active {
                th.bg_surface_high
            } else {
                th.bg_elevated
            },
            th.hairline_border,
            if selected { 0.22 } else { 0. },
            hover,
        );
    }
    if selected && active {
        frame.surface(
            x,
            y + m.gap,
            m.focus_line,
            h - 2. * m.gap,
            frame.scale,
            0.,
            th.accent,
            th.accent,
            0.,
            0.,
        );
    }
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
        let selected = pos == page.selected;
        let active = f.preview.columns.active().is_none();
        let hover = frame.hover_factor(select, false);
        row_background(frame, m, [x, y, width, row_h], selected, active, hover);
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
        let title_w = width - leading - if folder { trailing } else { m.tight } - info;
        text(
            frame,
            [x + leading, y, title_w, row_h],
            &row.name(),
            name_size,
            if selected && active {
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
        if folder {
            let [ix, iy, size] = m.icon_bounds([x + width - trailing, y, trailing, row_h]);
            frame.lucide_icon("chevron-right", th.text_secondary, ix, iy, size);
        }
        if f.busy.is_none() {
            frame.hitbox_px(x, y, width, row_h, select);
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
        Some(Files(act)) if !matches!(act, Select(_) | SelectPreview(..) | Activate(_)) => {
            Some(act)
        }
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
    } else if let Some(row) = f.target() {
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
    // Reserve the same slots even when the current row cannot be attached.
    let icons = match f.page.location {
        Location::Local(_) => 4.,
        Location::Objects(_) => 2.,
        Location::Spaces => 0.,
    };
    let ideal_attach = if icons > 0. { 7.4 * m.caption } else { 0. };
    let open_w = (w - m.gap - icons * h - ideal_attach).clamp(3.6 * m.label, 6. * m.label);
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
    if icons == 0. {
        return;
    }
    let available = w - open_w - m.gap;
    let attach_w = ideal_attach.min(available - icons * 24. * ctx.s);
    let slot = ((available - attach_w) / icons).min(3.6 * m.label);
    let start = x + open_w + m.gap;
    let copy = if copied { "check" } else { "copy" };
    icon(frame, f, m, [start, y, slot, h], CopyPath, copy);
    icon(frame, f, m, [start + slot, y, slot, h], Terminal, "terminal");
    let left = start + 2. * slot;
    let fs = m.label.min(attach_w / 6.3);
    if f.allowed(Attach) {
        button(frame, [left, y, attach_w, h], Attach.label(lang), fs, Attach, false);
    } else {
        let [r, g, b, _] = th.text_secondary.as_rgba();
        frame.texts.push(TextItem {
            spans: vec![],
            text: Attach.label(lang).into(),
            left,
            top: y + (h - fs * 1.25) * 0.5,
            width: attach_w,
            height: (fs * 1.35).min(h),
            font_size: fs,
            color: Color::rgba(r, g, b, 85),
            bold: false,
            align: TextAlign::Center,
            clip_y: None,
        });
    }
    if f.page.local() {
        icon(frame, f, m, [left + attach_w, y, slot, h], Rename, "pencil");
        icon(frame, f, m, [x + w - slot, y, slot, h], Trash, "trash");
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
        f.input_scroll = header::field(frame, drawer, ctx, [x, top, w], header::Field {
            input: &f.name,
            label: f.input_label(lang),
            clear: None,
            app_count: None,
            enabled: f.busy != Some(Busy::Changing),
        });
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
    domain.drawer.active_input_box = None;
    if domain.files.editing.is_none() {
        domain.files.sync_filter(ctx.ime_preedit);
        header::draw(domain, ctx, None);
    }
    let drawer = &mut domain.drawer;
    let f = &mut domain.files;
    let mut frame = UiFrame::new(ctx.s, &domain.theme.theme, drawer.hovered_action)
        .with_hover_t(drawer.anim_hover_t);
    f.preview.bounds = [0.; 4];
    f.preview.viewport = [0.; 4];
    let m = ctx.metrics;
    if let Some(action) = f.editing {
        edit(&mut frame, drawer, f, ctx, lang, action);
    } else {
        let y = ctx.body_y + header::height(m, ctx.avail_w, f.show_search) + m.gap;
        toolbar(&mut frame, f, ctx, y, lang);
        let top = y + 2. * (m.button + m.gap);
        let bottom = ctx.body_y + ctx.body_h - 2. * m.button - m.tight;
        let area = [ctx.body_x, top, ctx.avail_w, bottom - top];
        if f.preview.enabled
            && let Some(split) = preview::split(
                area,
                m,
                ctx.s,
                f.page.current().and_then(Row::folder_path).is_some(),
            )
        {
            list(&mut frame, f, ctx, split.list, lang);
            preview::draw(&mut frame, f, ctx, lang, split);
        } else {
            for col in f.preview.columns.panes_mut() {
                col.bounds = [0.; 4];
            }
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
