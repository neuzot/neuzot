mod controls;
mod layout;
mod projection;
mod render;
mod syntax;
#[cfg(test)]
mod tests;
pub(crate) use controls::{diagnostic, label};
pub(crate) use layout::Layout;

use super::tabs::TabDrawCtx;
use super::workspace::aligned_label;
use super::{ButtonFlags, ButtonStyle, ClickAction, UiFrame, selection_range_for_display};
use crate::config::UiLanguage;
use crate::renderer::{TextAlign, TextItem};
use crate::state::DomainState;
use crate::state::memo::{MemoState, MemoStatus, MemoView};
use crate::state::scrollbar::{ScrollBar, ScrollTarget};

pub(crate) fn title(title: &str, lang: UiLanguage) -> &str {
    if title.is_empty() {
        lang.pick("제목 없음", "Untitled")
    } else {
        title
    }
}

pub(crate) fn status(memo: &MemoState, lang: UiLanguage) -> Option<&'static str> {
    Some(match (memo.status, memo.view) {
        (MemoStatus::Error, _) if memo.is_dirty() => lang.pick("저장 실패", "Save failed"),
        (MemoStatus::Error, _) => lang.pick("메모를 읽을 수 없음", "Could not read memos"),
        _ if memo.is_dirty() => lang.pick("저장 대기 중", "Unsaved changes"),
        (MemoStatus::RecoveredCopy, _) => {
            lang.pick("변경 내용을 사본에 저장함", "Changes saved in a copy")
        }
        (MemoStatus::Saved, MemoView::Editor) => lang.pick("저장됨", "Saved"),
        _ => return None,
    })
}

pub(crate) fn draw(d: &mut DomainState, ctx: &mut TabDrawCtx<'_>) {
    let lang = d.theme.ui_config.language;
    let memo = &mut d.memo;
    let mut frame = UiFrame::new(ctx.s, &d.theme.theme, d.drawer.hovered_action)
        .with_hover_t(d.drawer.anim_hover_t);
    let m = ctx.metrics;
    let x = ctx.body_x;
    let y = ctx.body_y;
    let w = ctx.avail_w;
    let in_list = memo.view == MemoView::List;
    let command_w = (m.label * 6.2).min(w * 0.36);
    let (action, caption, command_x) = if in_list {
        (
            ClickAction::MemoNew,
            lang.pick("새 메모", "New memo"),
            x + w - command_w,
        )
    } else {
        (
            ClickAction::MemoList,
            lang.pick("메모 목록", "Memo list"),
            x,
        )
    };
    let small = !in_list && w < 320. * ctx.s;
    let command_w = if small {
        m.field.min(w * 0.17)
    } else {
        command_w
    };
    if small {
        frame.ghost_icon_button(
            &m,
            [command_x, y, command_w, m.field],
            "chevron-left",
            frame.theme.text_primary,
            action,
        );
    } else {
        frame.button_styled(
            if in_list {
                ButtonStyle::Primary
            } else {
                ButtonStyle::Secondary
            },
            [command_x, y, command_w, m.field, frame.radius_sm],
            caption,
            (m.label, frame.theme.text_primary),
            ButtonFlags {
                active: false,
                force_hover: false,
                bold: in_list,
            },
            action,
        );
    }
    let footer_y = y + ctx.body_h - m.button;
    let mut body_end = if in_list {
        y + ctx.body_h
    } else {
        footer_y - m.gap
    };
    if let Some(message) = status(memo, lang) {
        let failed = memo.status == MemoStatus::Error;
        let retry_w = if failed {
            (m.label * 5.0).min(w * 0.35)
        } else {
            0.0
        };

        aligned_label(
            &mut frame,
            [x, footer_y, w - retry_w - m.gap, m.button],
            message,
            m.caption,
            failed,
            TextAlign::Left,
        );
        if failed {
            frame.button_styled(
                ButtonStyle::Secondary,
                [
                    x + w - retry_w,
                    footer_y,
                    retry_w,
                    m.button,
                    frame.radius_sm,
                ],
                lang.pick("다시 시도", "Retry"),
                (m.label, frame.theme.text_primary),
                ButtonFlags {
                    active: false,
                    force_hover: false,
                    bold: true,
                },
                ClickAction::MemoRetry,
            );
        }
        body_end = footer_y - m.gap;
    }
    if !in_list {
        body_end = controls::footer(memo, &mut frame, ctx, lang, footer_y);
    }
    let below = y + m.field + m.gap;
    let area = if in_list {
        [x, y, w - command_w - m.gap, m.field]
    } else {
        [x, below, w, (body_end - below).max(1.)]
    };
    let [left, top, width, height] = area;
    let border = if ctx.focused && (in_list || memo.prefs.mode == crate::state::memo::Mode::Edit) {
        frame.theme.accent
    } else {
        frame.theme.hairline_border
    };
    frame.surface(
        left,
        top,
        width,
        height,
        frame.radius_sm,
        frame.border_w,
        frame.theme.bg_elevated,
        border,
        0.,
        0.,
    );
    let line_h = m.body * 1.25;
    let pad = m.gap;
    let input_y = if in_list {
        top + (height - line_h) * 0.5
    } else {
        top + pad
    };
    let input_w = (width - pad * 2. - if in_list { 0. } else { 12. * ctx.s }).max(1.);
    let input_h = if in_list {
        line_h
    } else {
        (height - 2. * pad).max(1.)
    };
    let input = [left + pad, input_y, input_w, input_h];
    d.drawer.active_input_box = Some((input[0], input[1], input_w, input_h, m.body));
    if in_list {
        draw_search(memo, &mut frame, ctx, input, lang);
        draw_list(memo, &mut frame, ctx, below, body_end, lang);
    } else {
        controls::header(memo, &mut frame, ctx, lang, command_w);
        render::editor(memo, &mut frame, ctx, input, lang, d.drawer.mouse_selecting);
        controls::overlay(memo, &mut frame, ctx, input, lang, d.drawer.mouse_selecting);
    }
    ctx.icons.extend(frame.icons);
    ctx.capsules.extend(frame.capsules);
    ctx.texts.extend(frame.texts);
    ctx.hitboxes.extend(frame.hitboxes);
}

fn draw_search(
    memo: &mut MemoState,
    frame: &mut UiFrame<'_>,
    ctx: &mut TabDrawCtx<'_>,
    [x, y, w, h]: [f32; 4],
    lang: UiLanguage,
) {
    let buf = &memo.search;
    let fs = ctx.metrics.body;
    let line = fs * 1.25;
    let (value, cursor) = rice_input::format_input_text(&buf.text, buf.cursor, ctx.ime_preedit);
    let empty = value.is_empty();
    let content_h = ctx
        .measurer
        .measure_wrapped_line_count(&value, w, fs)
        .max(1) as f32
        * line;
    let max = (content_h - h).max(0.);
    let (cx, cy) = ctx
        .measurer
        .measure_cursor_offset(&value, cursor, w, content_h + line, fs);
    let scroll = memo.input_scroll.max(cy + line - h).min(cy).clamp(0., max);
    memo.input_scroll = scroll;
    memo.input_scroll_max = max;
    if let Some((start, end)) = selection_range_for_display(buf, ctx.ime_preedit) {
        for [rx, ry, rw, rh] in
            ctx.measurer
                .measure_selection_range_rects(&value, w, content_h + line, fs, start, end)
        {
            let top = (y + ry - scroll).max(y);
            let bottom = (y + ry - scroll + rh).min(y + h);
            if bottom > top {
                frame.surface(
                    x + rx,
                    top,
                    rw,
                    bottom - top,
                    0.,
                    0.,
                    ctx.sel_bg_col,
                    [0.; 4],
                    0.,
                    0.,
                );
            }
        }
    }
    let caret_x = x + cx.clamp(0., (w - ctx.s).max(0.));
    let caret_y = y + cy - scroll;
    *ctx.desired_ime_rect = Some([caret_x, caret_y.clamp(y, y + h), 2. * ctx.s, line]);
    if ctx.focused && (ctx.cursor_vis || !ctx.ime_preedit.is_empty()) {
        let top = (caret_y + fs * 0.08).max(y);
        let bottom = (caret_y + line).min(y + h);
        if bottom > top {
            frame.surface(
                caret_x,
                top,
                1.5 * ctx.s,
                bottom - top,
                0.,
                0.,
                ctx.cursor_bar_col,
                [0.; 4],
                0.,
                0.,
            );
        }
    }
    let text = if empty {
        match memo.view {
            MemoView::List if w < fs * 6.5 => lang.pick("메모 검색", "Search"),
            MemoView::List => lang.pick("메모 검색", "Search memos"),
            MemoView::Editor => lang.pick("메모 작성", "Write a memo"),
        }
        .into()
    } else {
        value
    };
    frame.texts.push(TextItem {
        spans: vec![],
        text,
        left: x,
        top: y - scroll,
        width: w,
        height: content_h + line,
        font_size: fs,
        color: if empty {
            frame.theme.text_secondary
        } else {
            frame.theme.text_primary
        },
        bold: false,
        align: TextAlign::Left,
        clip_y: Some([y, y + h]),
    });
}

fn draw_list(
    memo: &mut MemoState,
    frame: &mut UiFrame<'_>,
    ctx: &TabDrawCtx<'_>,
    y: f32,
    bottom: f32,
    lang: UiLanguage,
) {
    let m = ctx.metrics;
    let x = ctx.body_x;
    let h = (bottom - y).max(0.);
    let title_h = m.body * 1.35;
    let row = title_h + m.caption * 1.35 + m.tight * 2.;
    let matches = memo.matches();
    memo.list_capacity = ((h / row).floor() as usize).max(1);
    let max = matches.len().saturating_sub(memo.list_capacity);
    memo.scroll_list_to(memo.list_offset.min(max));
    memo.highlight = memo.highlight.min(matches.len().saturating_sub(1));
    if matches.is_empty() && memo.status != MemoStatus::Error {
        let message = if memo.search.text.is_empty() {
            lang.pick("저장된 메모가 없습니다", "No saved memos")
        } else {
            lang.pick("검색 결과가 없습니다", "No matching memos")
        };
        aligned_label(
            frame,
            [x + m.gap, y, ctx.avail_w - m.gap, row],
            message,
            m.label,
            false,
            TextAlign::Left,
        );
    }
    let width = ctx.avail_w - if max > 0 { 16. * ctx.s } else { 0. };
    for (r, &index) in matches
        .iter()
        .skip(memo.list_offset)
        .take(memo.list_capacity)
        .enumerate()
    {
        let ry = y + r as f32 * row;
        let action = ClickAction::MemoOpen(index);
        let selected = memo.highlight == memo.list_offset + r;
        let hover = frame.hover_factor(action, false);
        if selected || hover > 0. {
            frame.surface(
                x,
                ry,
                width,
                row,
                frame.radius_sm,
                0.,
                frame.theme.bg_elevated,
                frame.theme.hairline_border,
                0.,
                hover,
            );
        }
        if selected {
            frame.surface(
                x,
                ry + m.tight,
                m.focus_line,
                row - 2. * m.tight,
                m.focus_line * 0.5,
                0.,
                frame.theme.accent,
                [0.; 4],
                0.,
                0.,
            );
        }
        let note = &memo.notes[index];
        let title_top = if note.summary.is_empty() {
            ry + (row - title_h) * 0.5
        } else {
            ry + m.tight
        };
        let format = if width > m.label * 20. {
            note.format.label().to_owned()
        } else {
            note.format.extension().to_ascii_uppercase()
        };
        let tag_width = (format.len() as f32 * m.caption * 0.68 + m.gap).min(width * 0.42);
        let tag_left = x + width - tag_width - m.gap;
        aligned_label(
            frame,
            [tag_left, title_top, tag_width, title_h],
            &format,
            m.caption,
            false,
            TextAlign::Right,
        );
        aligned_label(
            frame,
            [
                x + m.gap,
                title_top,
                width - 3. * m.gap - tag_width,
                title_h,
            ],
            title(note.title(), lang),
            m.body,
            selected,
            TextAlign::Left,
        );
        if !note.summary.is_empty() {
            frame.texts.push(TextItem {
                text: note.summary.clone(),
                spans: Vec::new(),
                left: x + m.gap,
                top: title_top + title_h,
                width: width - 2. * m.gap,
                height: m.caption * 1.25,
                font_size: m.caption,
                color: frame.theme.text_secondary,
                bold: false,
                align: TextAlign::Left,
                clip_y: Some([ry, ry + row]),
            });
        }
        frame.hitbox_px(x, ry, width, row, action);
    }
    frame.scroll_indicator(
        x + ctx.avail_w,
        y,
        h,
        ScrollBar::new(
            ScrollTarget::MemoList,
            max,
            memo.list_capacity,
            memo.list_offset,
        ),
    );
}
