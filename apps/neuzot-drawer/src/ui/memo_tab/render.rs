use super::layout::{Block, Layout};
use crate::config::UiLanguage;
use crate::renderer::{IconItem, TextAlign, TextItem};
use crate::state::memo::{Action, MemoState, Mode};
use crate::state::scrollbar::{ScrollBar, ScrollTarget};
use crate::ui::tabs::TabDrawCtx;
use crate::ui::{ClickAction, UiFrame};

fn clip([x, y, w, h]: [f32; 4], top: f32, bottom: f32) -> Option<[f32; 4]> {
    let end = (y + h).min(bottom);
    let start = y.max(top);
    (end > start && w > 0.).then_some([x, start, w, end - start])
}

pub(super) fn editor(
    memo: &mut MemoState,
    frame: &mut UiFrame<'_>,
    ctx: &mut TabDrawCtx<'_>,
    [x, y, w, h]: [f32; 4],
    lang: UiLanguage,
    dragging: bool,
) {
    let fs = ctx.metrics.body;
    let pre = if memo.editing() { ctx.ime_preedit } else { "" };
    Layout::update(memo, frame.theme, ctx.measurer, w, fs, pre, dragging);
    let layout = &memo.layout;
    let (cursor, len) = (memo.editor.cursor, memo.editor.text.len());
    let [cx, cy, line] = layout.caret(cursor);
    let max = (layout.height - h).max(0.);
    let mut scroll = memo.input_scroll.clamp(0., max);
    if memo.prefs.mode == Mode::Edit && memo.manual_scroll_at != Some((cursor, len, pre.len())) {
        scroll = scroll.max(cy + line - h).min(cy).clamp(0., max);
    }
    memo.input_scroll = scroll;
    memo.input_scroll_max = max;
    let bottom = y + h;
    let origin = y - scroll;
    let th = frame.theme;
    let s = ctx.s;
    let rect = |frame: &mut UiFrame<'_>,
                [l, t, width, height]: [f32; 4],
                color: [f32; 4],
                border: bool| {
        if let Some([l, t, width, height]) = clip([x + l, origin + t, width, height], y, bottom) {
            frame.surface(
                l,
                t,
                width,
                height,
                0.,
                if border { s } else { 0. },
                color,
                th.hairline_border,
                0.,
                0.,
            );
        }
    };
    let caption =
        |frame: &mut UiFrame<'_>, [l, t, width, height]: [f32; 4], text: String, strong: bool| {
            if t + origin + height <= y || t + origin >= bottom {
                return;
            }
            let size = ctx.metrics.caption;
            frame.texts.push(TextItem {
                text,
                spans: vec![],
                left: x + l,
                top: origin + t + (height - size * 1.25) * 0.5,
                width,
                height,
                font_size: size,
                color: if strong {
                    th.text_accent
                } else {
                    th.text_secondary
                },
                bold: strong,
                align: if strong {
                    TextAlign::Left
                } else {
                    TextAlign::Right
                },
                clip_y: Some([y, bottom]),
            });
        };
    for block in &layout.blocks {
        match *block {
            Block::Quote([l, t, _, height]) => {
                rect(frame, [l, t, 2. * s, height], th.accent, false)
            }
            Block::Code(bounds) => rect(frame, bounds, th.bg_surface_high, false),
            Block::Number(bounds, num) => {
                if bounds[1] + origin + bounds[3] > y && bounds[1] + origin < bottom {
                    caption(frame, bounds, num.to_string(), false);
                }
            }
            Block::Header(bounds, ref language) => {
                rect(frame, bounds, th.bg_surface_high, false);
                let [l, t, width, height] = bounds;
                rect(frame, [l, t, 2. * s, height], th.accent, false);
                caption(
                    frame,
                    [l + fs * 0.65, t, width - fs, height],
                    language.clone(),
                    true,
                );
            }
            Block::Branch(bounds) => rect(frame, bounds, th.bg_surface_high, false),
            Block::Toggle([l, t, width, height], id) => {
                let area = [x + l, origin + t, width, height];
                if let Some([left, top, w, h]) = clip(area, y, bottom) {
                    let folded = memo.analysis.folded.contains(&id);
                    let action = ClickAction::Memo(Action::Fold(id));
                    let size = (fs * 1.04).min(width).min(h);
                    let color = if frame.is_hovered(action) || folded {
                        th.text_accent
                    } else {
                        th.text_secondary
                    };
                    frame.lucide_icon(
                        if folded {
                            "chevron-right"
                        } else {
                            "chevron-down"
                        },
                        color,
                        left + s,
                        top + (h - size) * 0.5,
                        size,
                    );
                    frame.hitbox_px(left, top, w, h, action);
                    if folded && matches!(id, crate::state::memo::analysis::Fold::Lines(_)) {
                        rect(
                            frame,
                            [l + width, t + height - s, (w * 0.6).min(fs), s],
                            th.accent,
                            false,
                        );
                    }
                }
            }
            Block::Diagram([l, t, width, height], ref image, _) => {
                if let Some(icon) =
                    IconItem::plot(image, [x + l, origin + t, width, height]).clip_y(y, bottom)
                {
                    frame.icons.push(icon);
                }
            }
            Block::Rule([l, t, width, height]) => rect(
                frame,
                [l, t + height / 2., width, s],
                th.hairline_border,
                false,
            ),
            Block::Table(bounds, head) => rect(
                frame,
                bounds,
                if head { th.bg_surface_high } else { [0.; 4] },
                true,
            ),
        }
    }
    memo.images.begin_frame();
    for picture in &layout.pictures {
        let [l, t, width, height] = picture.rect;
        let area = [x + l, origin + t, width, height];
        if clip(area, y, bottom).is_none() {
            continue;
        }
        if let Some(image) = memo.images.visible(&picture.path)
            && let Some(icon) = IconItem::plot(image, area).clip_y(y, bottom)
        {
            frame.icons.push(icon);
        } else {
            rect(frame, picture.rect, th.bg_surface_high, false);
        }
    }
    let selection = memo
        .editor
        .selection_range()
        .filter(|_| memo.prefs.mode == Mode::Edit);
    for cell in &layout.cells {
        if cell.item.top + origin >= bottom {
            break;
        }
        if cell.item.top + cell.item.height + origin <= y {
            continue;
        }
        let height = cell.line_height();
        let selected = |g: &super::layout::Glyph| {
            selection.is_some_and(|(a, b)| g.source.start < b && g.source.end > a)
        };
        for group in cell
            .glyphs
            .chunk_by(|a, b| a.y == b.y && a.decor == b.decor && selected(a) == selected(b))
        {
            let first = &group[0];
            let t = first.y;
            let l = first.x;
            let width = group.iter().map(|g| g.x + g.w).fold(l, f32::max) - l;
            let bounds = [l, t, width, height];
            let decor = first.decor;
            if decor.code {
                rect(frame, bounds, th.bg_surface_high, false);
            }
            if selected(first) {
                rect(frame, bounds, ctx.sel_bg_col, false);
            }
            if decor.strike {
                rect(
                    frame,
                    [l, t + height * 0.55, width, 1.25 * s],
                    th.accent,
                    false,
                );
            }
            if decor.preedit || matches!(decor.action, Some(Action::Link(_))) {
                rect(frame, [l, t + height - s, width, s], th.accent, false);
            }
            if let Some(action) = decor.action
                && let Some([l, t, width, height]) =
                    clip([x + l, origin + t, width, height], y, bottom)
            {
                if let Some(done) = decor.checkbox {
                    let side = (height * 0.74).min(width);
                    let left = l + (width - side) / 2.;
                    let top = t + (height - side) / 2.;
                    let stroke = if done { th.success } else { th.accent };
                    frame.surface(left, top, side, side, 3. * s, s, [0.; 4], stroke, 0., 0.);
                    if done {
                        frame.lucide_icon("check", th.text_success, left, top, side);
                    }
                }
                frame.hitbox_px(l, t, width, height, ClickAction::Memo(action));
            }
        }
        if !cell.item.text.is_empty() {
            let mut item = cell.item.clone();
            item.left += x;
            item.top += origin;
            item.clip_y = Some([y, bottom]);
            frame.texts.push(item);
        }
    }
    if let Some(problem) = memo.analysis.issue() {
        let [dx, dy, lh] = layout.caret(problem.offset);
        rect(
            frame,
            [dx.min((w - fs).max(0.)), dy + lh - 2. * s, fs, 2. * s],
            th.danger,
            false,
        );
    }
    if memo.editing() {
        if len == 0 && pre.is_empty() {
            frame.texts.push(TextItem {
                text: lang.pick("메모 작성", "Write a memo").to_owned(),
                spans: vec![],
                left: x,
                top: y,
                width: w,
                height: line,
                font_size: fs,
                color: th.text_secondary,
                bold: false,
                align: TextAlign::Left,
                clip_y: Some([y, bottom]),
            });
        }
        let caret_x = cx.clamp(0., (w - s).max(0.));
        *ctx.desired_ime_rect = Some([x + caret_x, (origin + cy).clamp(y, bottom), 2. * s, line]);
        if ctx.focused && (ctx.cursor_vis || !pre.is_empty()) {
            rect(
                frame,
                [caret_x, cy + fs * 0.08, 1.5 * s, line - fs * 0.08],
                ctx.cursor_bar_col,
                false,
            );
        }
    }
    frame.scroll_indicator(
        ctx.body_x + ctx.avail_w,
        y,
        h,
        ScrollBar::new(
            ScrollTarget::MemoEditor {
                preedit_len: pre.len(),
            },
            max.ceil() as usize,
            h as usize,
            scroll.round() as usize,
        ),
    );
}
