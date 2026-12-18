use super::{ButtonFlags, ButtonStyle, ClickAction, TabDrawCtx, UiFrame, UiLanguage};
use crate::state::memo::{Action, MemoState, Mode, edit::Format};

pub(crate) fn label(action: Action, memo: &MemoState, lang: UiLanguage) -> &'static str {
    match action {
        Action::SwitchMode if memo.prefs.mode == Mode::Edit => lang.pick("프리뷰", "Preview"),
        Action::SwitchMode => lang.pick("수정", "Edit"),
        Action::Menu => lang.pick("메모 설정", "Memo settings"),
        Action::Markers if memo.prefs.always_show_markers => {
            lang.pick("기호 항상 노출", "Always show markers")
        }
        Action::Markers => lang.pick("커서가 있는 서식만 노출", "Markers at cursor"),
        Action::Toolbar if memo.prefs.toolbar => lang.pick("플로팅 툴바 켜짐", "Toolbar on"),
        Action::Toolbar => lang.pick("플로팅 툴바 꺼짐", "Toolbar off"),
        Action::Format(Format::Bold) => lang.pick("굵게", "Bold"),
        Action::Format(Format::Italic) => lang.pick("기울임", "Italic"),
        Action::Format(Format::Strike) => lang.pick("취소선", "Strikethrough"),
        Action::Format(Format::Code) => lang.pick("코드", "Code"),
        Action::Format(Format::Link) => lang.pick("링크", "Link"),
        Action::Format(Format::Heading) => lang.pick("제목", "Heading"),
        Action::Format(Format::Task) => lang.pick("체크박스", "Task"),
        Action::Task(_) => lang.pick("완료 상태 변경", "Toggle task"),
        Action::Link(_) => lang.pick("링크 열기", "Open link"),
    }
}

pub(super) fn header(
    memo: &MemoState,
    frame: &mut UiFrame<'_>,
    ctx: &TabDrawCtx<'_>,
    lang: UiLanguage,
) {
    let m = ctx.metrics;
    let end = ctx.body_x + ctx.avail_w;
    let menu = m.field.min(ctx.avail_w * 0.2);
    let mode = (m.label * 5.7).min(ctx.avail_w * 0.37);
    frame.button_styled(
        ButtonStyle::Subtle,
        [
            end - menu - m.tight - mode,
            ctx.body_y,
            mode,
            m.field,
            frame.radius_sm,
        ],
        label(Action::SwitchMode, memo, lang),
        (m.label, frame.theme.text_primary),
        ButtonFlags {
            active: memo.prefs.mode == Mode::Preview,
            force_hover: false,
            bold: true,
        },
        ClickAction::Memo(Action::SwitchMode),
    );
    frame.ghost_icon_button(
        &m,
        [end - menu, ctx.body_y, menu, m.field],
        "ellipsis",
        frame.theme.text_primary,
        ClickAction::Memo(Action::Menu),
    );
}

pub(super) fn overlay(
    memo: &MemoState,
    frame: &mut UiFrame<'_>,
    ctx: &mut TabDrawCtx<'_>,
    [x, y, w, h]: [f32; 4],
    lang: UiLanguage,
    dragging: bool,
) {
    let m = ctx.metrics;
    let th = frame.theme;
    let mut f = UiFrame::new(ctx.s, th, frame.hovered).with_hover_t(frame.hover_t);
    let mut background = th.bg_base;
    background[3] = 0.99;
    let pad = m.tight;
    if memo.menu_open {
        let width = (m.label * 16.0).min(ctx.avail_w);
        let left = ctx.body_x + ctx.avail_w - width;
        let top = ctx.body_y + m.field + pad;
        f.surface(
            left,
            top,
            width,
            2. * m.field + 2. * pad,
            f.radius_md,
            f.border_w,
            background,
            th.hairline_border,
            0.,
            0.,
        );
        for (index, action) in [Action::Markers, Action::Toolbar].into_iter().enumerate() {
            f.button_styled(
                ButtonStyle::Subtle,
                [
                    left + pad,
                    top + pad + index as f32 * m.field,
                    width - 2. * pad,
                    m.field,
                    f.radius_sm,
                ],
                label(action, memo, lang),
                (m.label, th.text_primary),
                ButtonFlags {
                    active: false,
                    force_hover: false,
                    bold: false,
                },
                ClickAction::Memo(action),
            );
        }
    } else if memo.prefs.toolbar
        && memo.editing()
        && !dragging
        && let Some((first, last)) = memo.editor.selection_range()
    {
        let [cx, cy, line] = memo.layout.caret(memo.editor.cursor);
        let caret_y = y + cy - memo.input_scroll;
        if caret_y + line <= y || caret_y >= y + h {
            return;
        }
        let size = m.button.min(((w - 2. * pad) / 6.).max(1.));
        let width = size * 6. + pad * 2.;
        let height = size + pad * 2.;
        let left = (x + cx - width / 2.).clamp(x, (x + w - width).max(x));
        // A reversed drag puts the caret above the selection. Place the
        // controls outside the entire range whenever it fits on screen.
        let origin = y - memo.input_scroll;
        let above = origin + memo.layout.caret(first)[1] - m.tight - height;
        let [_, end, last_line] = memo.layout.caret(last);
        let below = origin + end + last_line + m.tight;
        let top = if above >= y {
            above
        } else if below + height <= y + h {
            below
        } else if caret_y - y > h * 0.5 {
            (caret_y - height - m.tight).max(y)
        } else {
            (caret_y + line + m.tight).min(y + h - height).max(y)
        };
        f.surface(
            left,
            top,
            width,
            height,
            f.radius_md,
            f.border_w,
            background,
            th.hairline_border,
            0.,
            0.,
        );
        for (index, (kind, icon)) in [
            (Format::Bold, "bold"),
            (Format::Italic, "italic"),
            (Format::Strike, "strikethrough"),
            (Format::Code, "code"),
            (Format::Link, "link"),
            (Format::Heading, "heading"),
        ]
        .into_iter()
        .enumerate()
        {
            f.ghost_icon_button(
                &m,
                [left + pad + index as f32 * size, top + pad, size, size],
                icon,
                th.text_primary,
                ClickAction::Memo(Action::Format(kind)),
            );
        }
    }
    ctx.overlay_capsules.extend(f.capsules);
    ctx.overlay_icons.extend(f.icons);
    ctx.overlay_texts.extend(f.texts);
    frame.hitboxes.extend(f.hitboxes);
}
