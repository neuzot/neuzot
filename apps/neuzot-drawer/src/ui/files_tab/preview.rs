//! A folder keeps its parent selected while its visible children handle file actions.
use super::{icon, row_background, text};
use crate::{
    config::UiLanguage,
    renderer::{IconItem, TextAlign, TextItem},
    services::file_preview::{Content, TextKind},
    state::{
        file_preview::Column,
        files::{Action, FilesState, Row},
        scrollbar::{ScrollBar, ScrollTarget},
    },
    ui::{ButtonFlags, ButtonStyle, ClickAction::Files, UiFrame, tabs::TabDrawCtx},
};
use neuzot_ui::shell::ShellMetrics;

mod document;
pub(crate) use document::TextLayout;

pub(super) struct Split {
    pub list: [f32; 4],
    pane: [f32; 4],
    divider: [f32; 4],
}

pub(super) fn split(
    [x, y, w, h]: [f32; 4],
    m: ShellMetrics,
    s: f32,
    folder: bool,
) -> Option<Split> {
    let gap = 2. * m.gap;
    let min_pane_h = m.button + m.tight + 1.25 * m.body;
    if h < min_pane_h.max(m.field) {
        return None;
    }
    // Reserve a readable filename, both row icons and the list scrollbar.
    // The widest preview toolbar combines PDF page and zoom controls.
    let min_list = 2. * m.field + 8. * m.body + 15. * s;
    let max_list = w - gap - 4. * m.button - 10. * m.caption - m.gap;
    let folder_width = m.field + m.button + 6. * m.label + 15. * s;
    let width = if w >= 520. * s && max_list >= folder_width {
        Some(((w - gap) * 0.43).clamp(min_list.min(max_list), max_list))
    } else if folder && w >= 2. * folder_width + gap {
        Some(((w - gap) * 0.43).max(folder_width))
    } else {
        None
    };
    if let Some(width) = width {
        return Some(Split {
            list: [x, y, width, h],
            pane: [x + width + gap, y, w - width - gap, h],
            divider: [x + width + m.gap, y, s, h],
        });
    }
    let max_rows = ((h - gap - min_pane_h) / m.field).floor();
    if max_rows < 1. {
        return None;
    }
    let rows = ((h - gap) * 0.44 / m.field).round().clamp(1., max_rows);
    let height = rows * m.field;
    Some(Split {
        list: [x, y, w, height],
        pane: [x, y + height + gap, w, h - height - gap],
        divider: [x, y + height + m.gap, w, s],
    })
}

fn title(
    frame: &mut UiFrame<'_>,
    [x, y, w, h]: [f32; 4],
    m: ShellMetrics,
    name: &str,
    detail: &str,
) {
    let detail_w = if detail.is_empty() {
        0.
    } else {
        let units: f32 = detail
            .chars()
            .map(|ch| if ch.is_ascii() { 0.68 } else { 1.05 })
            .sum();
        let width = (units + 1.1) * m.caption;
        if width + 2. * m.label + m.tight > w {
            0.
        } else {
            width
        }
    };
    let th = frame.theme;
    if detail_w > 0. {
        text(
            frame,
            [x + w - detail_w, y, detail_w, h],
            detail,
            m.caption,
            th.text_secondary,
            false,
        );
    }
    let room = w - detail_w - m.tight;
    if room >= m.label * 2. {
        text(frame, [x, y, room, h], name, m.label, th.text_primary, true);
    }
}

fn zoom_controls(
    frame: &mut UiFrame<'_>,
    f: &FilesState,
    m: ShellMetrics,
    [x, y, w, h]: [f32; 4],
    lang: UiLanguage,
    pages: Option<u32>,
) -> f32 {
    use Action::*;
    let fit_w = 3.8 * m.caption;
    let mut left = x + w - 2. * h - fit_w;
    icon(frame, f, m, [left, y, h, h], ZoomOut, "minus");
    icon(frame, f, m, [x + w - h, y, h, h], ZoomIn, "plus");
    let label = if f.preview.zoom == 1. {
        lang.pick("맞춤", "Fit").to_owned()
    } else {
        format!("{:.0}%", f.preview.zoom * 100.)
    };
    frame.button_styled(
        ButtonStyle::Ghost,
        [left + h, y, fit_w, h, frame.radius_sm],
        &label,
        (m.caption, frame.theme.text_secondary),
        ButtonFlags {
            active: false,
            force_hover: false,
            bold: false,
        },
        Files(ZoomFit),
    );
    if let Some(pages) = pages {
        // Base the slot on total page digits so Next stays under the pointer
        // when transitioning from e.g. page 9 to 10.
        let digits = pages.to_string().len() as f32;
        let full = (2. * digits + 1.) * 0.68 * m.caption + m.gap;
        let counter = full.min(left - x - 2. * h - m.tight).max(0.);
        left -= m.tight + 2. * h + counter;
        let label = if counter >= full {
            format!("{}/{pages}", f.preview.page)
        } else {
            f.preview.page.to_string()
        };
        icon(frame, f, m, [left, y, h, h], PreviousPage, "chevron-left");
        icon(
            frame,
            f,
            m,
            [left + h + counter, y, h, h],
            NextPage,
            "chevron-right",
        );
        frame.texts.push(TextItem {
            text: label,
            spans: Vec::new(),
            left: left + h,
            top: y + (h - 1.25 * m.caption) * 0.5,
            width: counter,
            height: h,
            font_size: m.caption,
            color: frame.theme.text_secondary,
            bold: false,
            align: TextAlign::Center,
            clip_y: Some([y, y + h]),
        });
    }
    left - x
}

fn header(
    frame: &mut UiFrame<'_>,
    f: &FilesState,
    m: ShellMetrics,
    rect: [f32; 4],
    lang: UiLanguage,
) {
    let p = &f.preview;
    let [x, y, mut w, h] = rect;
    let detail = match p.content.as_ref() {
        Some(Content::Pdf { pages, .. }) => {
            w = zoom_controls(frame, f, m, rect, lang, Some(*pages));
            ""
        }
        Some(Content::Image(_)) => {
            w = zoom_controls(frame, f, m, rect, lang, None);
            ""
        }
        Some(Content::Video(_)) => {
            w -= h;
            icon(
                frame,
                f,
                m,
                [x + w, y, h, h],
                Action::TogglePlayback,
                if p.playing { "pause" } else { "play" },
            );
            if let Some(message) = p.message(lang) {
                text(
                    frame,
                    [x, y, w, h],
                    message,
                    m.caption,
                    frame.theme.text_danger,
                    false,
                );
                return;
            }
            lang.pick("음소거", "Muted")
        }
        Some(Content::Text {
            truncated: true, ..
        }) => lang.pick("일부만 표시", "Excerpt"),
        Some(Content::Text { kind, .. }) => match kind {
            TextKind::Markdown => "Markdown",
            TextKind::Plain => lang.pick("텍스트", "Text"),
            TextKind::Code => lang.pick("코드", "Code"),
        },
        None => "",
    };
    let name = f.page.current().map(|row| row.name());
    title(
        frame,
        [x, y, w, h],
        m,
        name.as_deref().unwrap_or(Action::TogglePreview.label(lang)),
        detail,
    );
}

fn message(
    frame: &mut UiFrame<'_>,
    ctx: &mut TabDrawCtx<'_>,
    [x, y, w, h]: [f32; 4],
    value: &str,
    failed: bool,
) {
    let fs = ctx.metrics.label;
    let width = w - 2. * ctx.metrics.gap;
    let lines = ctx.measurer.measure_wrapped_line_count(value, width, fs);
    let height = (lines as f32 * fs * 1.25).min(h);
    frame.texts.push(TextItem {
        text: value.to_owned(),
        spans: Vec::new(),
        left: x + ctx.metrics.gap,
        top: y + (h - height) * 0.5,
        width,
        height,
        font_size: fs,
        color: if failed {
            frame.theme.text_danger
        } else {
            frame.theme.text_secondary
        },
        bold: false,
        align: TextAlign::Center,
        clip_y: Some([y, y + h]),
    });
}

fn column(
    frame: &mut UiFrame<'_>,
    ctx: &mut TabDrawCtx<'_>,
    col: &mut Column,
    rect: [f32; 4],
    lang: UiLanguage,
    active: bool,
    back: bool,
) {
    let [x, y, w, h] = rect;
    let m = ctx.metrics;
    let th = frame.theme;
    let leading = if back { m.button } else { 0. };
    if back {
        frame.ghost_icon_button(
            &m,
            [x, y, m.button, m.button],
            "chevron-left",
            th.text_secondary,
            Files(Action::ColumnParent(col.id)),
        );
    }
    let n = col.rows.len();
    let suffix = if col.truncated { "+" } else { "" };
    let detail = match lang {
        _ if w - leading < 12. * m.label => format!("{n}{suffix}"),
        UiLanguage::Ko => format!("항목 {n}{suffix}개"),
        UiLanguage::En if n == 1 && !col.truncated => "1 item".to_owned(),
        UiLanguage::En => format!("{n}{suffix} items"),
    };
    let path = col.directory.path();
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    title(
        frame,
        [x + leading, y, w - leading, m.button],
        m,
        &name,
        &detail,
    );
    let inset = m.button + m.tight;
    let body = [x, y + inset, w, h - inset];
    let row = m.button.min(body[3]);
    col.layout(rect.map(|v| v / ctx.s), (body[3] / row).floor() as usize);
    if col.rows.is_empty() {
        message(
            frame,
            ctx,
            body,
            lang.pick("빈 폴더", "Empty folder"),
            false,
        );
        return;
    }
    let gutter = if col.max_scroll() > 0 {
        15. * frame.scale
    } else {
        0.
    };
    let width = w - gutter;
    let icon_w = (m.icon + m.gap + m.tight).min(row);
    for (index, entry) in col
        .rows
        .iter()
        .enumerate()
        .skip(col.scroll)
        .take(col.visible)
    {
        let top = body[1] + (index - col.scroll) as f32 * row;
        let action = Files(Action::SelectPreview(col.id, index));
        let selected = col.selected == Some(index);
        let hover = frame.hover_factor(action, false);
        row_background(frame, m, [x, top, width, row], selected, active, hover);
        frame.hitbox_px(x, top, width, row, action);
        let dir = entry.folder_path().is_some();
        let glyph = match entry {
            Row::Local(e) if e.is_link() => "link",
            _ if dir => "folder",
            _ => "file",
        };
        let [ix, iy, size] = m.icon_bounds([x, top, icon_w, row]);
        frame.lucide_icon(
            glyph,
            if dir {
                th.text_accent
            } else {
                th.text_secondary
            },
            ix,
            iy,
            size,
        );
        if dir {
            let [ix, iy, size] = m.icon_bounds([x + width - icon_w, top, icon_w, row]);
            frame.lucide_icon("chevron-right", th.text_secondary, ix, iy, size);
        }
        let end = if dir { icon_w } else { m.tight };
        text(
            frame,
            [x + icon_w, top, width - icon_w - end, row],
            &entry.name(),
            if width < 16. * m.body {
                m.label
            } else {
                m.body
            },
            if selected && active {
                th.text_accent
            } else {
                th.text_primary
            },
            selected,
        );
    }
    frame.scroll_indicator(
        x + w,
        body[1],
        body[3],
        ScrollBar::new(
            ScrollTarget::FileColumn(col.id),
            col.max_scroll(),
            col.visible,
            col.scroll,
        ),
    );
}

fn columns(
    frame: &mut UiFrame<'_>,
    f: &mut FilesState,
    ctx: &mut TabDrawCtx<'_>,
    lang: UiLanguage,
    [x, y, w, h]: [f32; 4],
) {
    let m = ctx.metrics;
    let gap = 2. * m.gap;
    let min_width = 2. * (m.icon + m.gap + m.tight) + 4. * m.label + 15. * ctx.s;
    let max_across = ((w + gap) / (min_width + gap)).floor() as usize;
    let active = f.preview.columns.active().map(|(col, _)| col.id);
    let panes = f.preview.columns.panes_mut();
    let stacked = max_across < 2 && panes.len() > 1 && h >= 2. * (2. * m.button + m.tight) + gap;
    let count = if stacked {
        2
    } else {
        max_across.max(2).min(panes.len())
    };
    let start = panes.len() - count;
    let stride = (if stacked { h } else { w } + gap) / count as f32;
    for (i, col) in panes.iter_mut().enumerate() {
        if i < start {
            col.bounds = [0.; 4];
            continue;
        }
        let offset = stride * (i - start) as f32;
        let (rect, line) = if stacked {
            (
                [x, y + offset, w, stride - gap],
                [x, y + offset - m.gap, w, ctx.s],
            )
        } else {
            (
                [x + offset, y, stride - gap, h],
                [x + offset - m.gap, y, ctx.s, h],
            )
        };
        if i != start {
            let [lx, ly, lw, lh] = line;
            frame.surface(
                lx,
                ly,
                lw,
                lh,
                0.,
                0.,
                frame.theme.hairline_border,
                [0.; 4],
                0.,
                0.,
            );
        }
        column(
            frame,
            ctx,
            col,
            rect,
            lang,
            active == Some(col.id),
            i == start && start > 0,
        );
    }
}

pub(super) fn draw(
    frame: &mut UiFrame<'_>,
    f: &mut FilesState,
    ctx: &mut TabDrawCtx<'_>,
    lang: UiLanguage,
    split: Split,
) {
    let m = ctx.metrics;
    let [dx, dy, dw, dh] = split.divider;
    frame.surface(
        dx,
        dy,
        dw,
        dh,
        0.,
        0.,
        frame.theme.hairline_border,
        [0.; 4],
        0.,
        0.,
    );
    let [x, y, w, h] = split.pane;
    f.preview.bounds = split.pane.map(|v| v / ctx.s);
    if !f.preview.columns.panes().is_empty() {
        columns(frame, f, ctx, lang, split.pane);
        return;
    }
    header(frame, f, m, [x, y, w, m.button], lang);
    let p = &mut f.preview;
    let inset = m.button + m.tight;
    let body = [x, y + inset, w, h - inset];
    let (visible, max) = match p.content.as_ref() {
        None => {
            if let Some(value) = p.message(lang) {
                message(frame, ctx, body, value, p.failed());
            }
            (1, 0)
        }
        Some(Content::Image(image) | Content::Pdf { image, .. } | Content::Video(image)) => {
            p.viewport = body.map(|v| v / ctx.s);
            frame
                .icons
                .push(IconItem::raster(image, body, p.zoom, p.pan));
            (1, 0)
        }
        Some(Content::Text {
            text: value, kind, ..
        }) => {
            if value.trim().is_empty() {
                message(frame, ctx, body, lang.pick("빈 파일", "Empty file"), false);
                (1, 0)
            } else {
                let extension = f
                    .page
                    .current()
                    .and_then(|row| row.path())
                    .and_then(|path| path.extension())
                    .and_then(|e| e.to_str())
                    .unwrap_or("");
                let doc = document::Document {
                    raw: value,
                    kind: *kind,
                    extension,
                    lang,
                };
                p.layout.draw(frame, ctx, body, p.scroll, doc)
            }
        }
    };
    let p = &mut f.preview;
    p.max_scroll = max;
    p.visible = visible;
    p.scroll = p.scroll.min(max);
    frame.scroll_indicator(
        x + w,
        body[1],
        body[3],
        ScrollBar::new(ScrollTarget::FilePreview, max, visible, p.scroll),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        renderer::RasterImage,
        theme::{Theme, ThemeMode},
    };
    use neuzot_ui::shell::ShellLayout;

    #[test]
    fn split_and_pdf_controls_fit_after_sidebar_font_and_device_scaling() {
        let mut files = FilesState::new("/test".into());
        files.preview.enabled = true;
        files.preview.page = 100;
        files.preview.content = Some(Content::Pdf {
            image: RasterImage::new(1, 1, vec![255; 4]).unwrap(),
            pages: 1000,
        });
        for lang in [UiLanguage::Ko, UiLanguage::En] {
            for width in [320, 360, 400, 440, 480, 600, 900, 1040, 1400] {
                for scale in [1, 2] {
                    for sidebar in [false, true] {
                        for font in [13., 32.] {
                            let shell =
                                ShellLayout::new([width, 800], scale, sidebar, font, 14., false);
                            let r = shell.content;
                            let s = shell.scale;
                            let m = shell.metrics;
                            let area = [r.x, 240. * s, r.width, 420. * s];
                            let split = split(area, m, s, false).unwrap();
                            let [x, y, w, h] = split.pane;
                            let [lx, ly, lw, lh] = split.list;
                            assert!(lx + lw <= x || ly + lh <= y);
                            assert!(lh >= m.field && h >= m.button + m.body);
                            assert!(x + w <= r.x + r.width + 0.1 && y + h <= 660. * s + 0.1);
                            if width <= 480 {
                                assert_eq!(x, lx);
                            } else if width >= 1040 {
                                assert_eq!(y, ly);
                            }
                            let theme = Theme::from_mode(ThemeMode::Dark);
                            let mut frame = UiFrame::new(s, &theme, None);
                            header(&mut frame, &files, m, [x, y, w, m.button], lang);
                            assert_eq!(frame.hitboxes.len(), 5);
                            for (index, a) in frame.hitboxes.iter().enumerate() {
                                assert!(
                                    a.x * s >= x - 0.1 && (a.x + a.w) * s <= x + w + 0.1,
                                    "{width} {scale} {a:?}"
                                );
                                assert!(a.w >= 24. && a.h >= 24.);
                                for b in &frame.hitboxes[..index] {
                                    assert!(
                                        a.x + a.w <= b.x + 0.1 || b.x + b.w <= a.x + 0.1,
                                        "{a:?} {b:?}"
                                    );
                                }
                            }
                            for t in &frame.texts {
                                assert!(t.left >= x - 0.1 && t.left + t.width <= x + w + 0.1);
                            }
                        }
                    }
                }
            }
        }
    }
}
