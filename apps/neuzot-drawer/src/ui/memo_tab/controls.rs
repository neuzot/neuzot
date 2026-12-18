use super::{ClickAction, TabDrawCtx, UiFrame, UiLanguage};
use crate::state::memo::{Action, MemoState, Menu, Mode, Picker, edit::Format};

pub(crate) fn label(action: Action, memo: &MemoState, lang: UiLanguage) -> &'static str {
    match action {
        Action::SetMode(Mode::Edit) => lang.pick("수정", "Edit"),
        Action::SetMode(Mode::Preview) => lang.pick("프리뷰", "Preview"),
        Action::Choose(format) => format.label(),
        Action::Pick(Picker::Fence) => lang.pick("코드 블록 만들기", "Create code block"),
        Action::Pick(Picker::Document) => lang.pick("문서 형식", "Document format"),
        Action::Reformat => lang.pick("코드 정렬", "Format code"),
        Action::Diagnostic => lang.pick("오류 위치로 이동", "Go to problem"),
        Action::Fold(id) if memo.analysis.folded.contains(&id) => lang.pick("펼치기", "Expand"),
        Action::Fold(_) => lang.pick("접기", "Collapse"),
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
    command_w: f32,
) {
    let m = ctx.metrics;
    let th = frame.theme;
    let [x, y, w] = [ctx.body_x, ctx.body_y, ctx.avail_w];
    let menu = m.field.min(w * 0.17);
    let mode_icons = w < 315. * ctx.s;
    let mode = if mode_icons {
        m.field.min(w * 0.16)
    } else {
        (m.label * 5.2).min(w * 0.18)
    };
    let left = x + w - menu - m.tight - mode * 2.;
    let format_left = x + command_w + m.tight;
    let format_width = (left - format_left - m.gap).clamp(1., m.label * 10.);
    let action = ClickAction::Memo(Action::Pick(Picker::Document));
    frame.surface(
        format_left,
        y,
        format_width,
        m.field,
        frame.radius_sm,
        frame.border_w,
        th.bg_elevated,
        th.hairline_border,
        0.,
        frame.hover_factor(action, false),
    );
    let label_width = (format_width - m.icon - m.gap * 2.).max(1.);
    let format = memo.format();
    let name = if label_width < crate::ui::workspace::label_width(format.label(), m.label) {
        format.extension()
    } else {
        format.label()
    };
    super::aligned_label(
        frame,
        [format_left + m.gap, y, label_width, m.field],
        name,
        m.label,
        true,
        crate::renderer::TextAlign::Left,
    );
    frame.lucide_icon(
        "chevron-down",
        th.text_secondary,
        format_left + format_width - m.icon - m.tight,
        y + (m.field - m.icon) * 0.5,
        m.icon,
    );
    frame.hitbox_px(format_left, y, format_width, m.field, action);

    frame.surface(
        left,
        y,
        mode * 2.,
        m.field,
        frame.radius_sm,
        frame.border_w,
        th.bg_elevated,
        th.hairline_border,
        0.,
        0.,
    );
    for (i, which) in [Mode::Edit, Mode::Preview].into_iter().enumerate() {
        let active = memo.prefs.mode == which;
        let item = Action::SetMode(which);
        let action = ClickAction::Memo(item);
        let left = left + i as f32 * mode;
        let inset = 3. * ctx.s;
        if active || frame.is_hovered(action) {
            let mut fill = th.accent;
            fill[3] = if active { 0.19 } else { 0.07 };
            frame.surface(
                left + inset,
                y + inset,
                mode - 2. * inset,
                m.field - 2. * inset,
                frame.radius_sm - inset,
                0.,
                fill,
                [0.; 4],
                0.,
                0.,
            );
        }
        if mode_icons {
            let [l, t, size] = m.icon_bounds([left, y, mode, m.field]);
            frame.lucide_icon(
                if which == Mode::Edit { "pencil" } else { "eye" },
                if active {
                    th.text_accent
                } else {
                    th.text_secondary
                },
                l,
                t,
                size,
            );
        } else {
            super::aligned_label(
                frame,
                [left, y, mode, m.field],
                label(item, memo, lang),
                m.label,
                active,
                crate::renderer::TextAlign::Center,
            );
        }
        frame.hitbox_px(left, y, mode, m.field, action);
    }
    frame.ghost_icon_button(
        &m,
        [x + w - menu, y, menu, m.field],
        "ellipsis",
        th.text_primary,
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
    // Glass surfaces cap opacity. Use the same backing as a dropdown
    // so neither bright source text nor a selection shows through the menu.
    let popup = |f: &mut UiFrame<'_>, left, top, width, height| {
        let mut background = th.bg_elevated;
        background[3] = 1.;
        let s = ctx.s;
        f.surface(
            left + s,
            top + s,
            width - 2. * s,
            height - 2. * s,
            f.radius_md - s,
            0.,
            background,
            [0.; 4],
            0.,
            0.,
        );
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
    };
    let pad = m.tight;
    if let Some(menu) = memo.menu {
        let top = ctx.body_y + m.field + pad;
        let mut actions = Vec::new();
        let mut column_count = 1;
        let mut title = None;
        let mut selected = None;
        let width = match menu {
            Menu::Settings => {
                if memo.is_markdown() {
                    actions.extend([Action::Markers, Action::Toolbar]);
                    if memo.prefs.mode == Mode::Edit && !memo.in_code() {
                        actions.push(Action::Pick(Picker::Fence));
                    }
                }
                let format = memo
                    .analysis
                    .at(memo.editor.cursor)
                    .map_or(memo.format(), |s| s.format);
                if memo.prefs.mode == Mode::Edit && neuzot_formats::can_format(format) {
                    actions.push(Action::Reformat);
                }
                actions.push(Action::Pick(Picker::Document));
                (m.label * 17.).min(ctx.avail_w)
            }
            Menu::Formats(picker, choice) => {
                title = Some(label(Action::Pick(picker), memo, lang));
                selected = Some(Action::Choose(choice));
                actions.extend(
                    neuzot_formats::Format::ALL
                        .iter()
                        .copied()
                        .map(Action::Choose),
                );
                column_count = 2;
                (m.label * 20.).min(ctx.avail_w)
            }
        };
        let left = if column_count == 1 {
            ctx.body_x + ctx.avail_w - width
        } else {
            (ctx.body_x + ctx.avail_w - width).min(ctx.body_x + m.label * 6.2)
        };
        let heading = if title.is_some() { m.button } else { 0. };
        let rows = actions.len().div_ceil(column_count);
        let line = m
            .field
            .min((ctx.body_h - m.field - 3. * pad - heading).max(1.) / rows as f32);
        let height = line * rows as f32 + 2. * pad + heading;
        let cell = (width - pad * 2.) / column_count as f32;
        popup(&mut f, left, top, width, height);
        if let Some(title) = title {
            super::aligned_label(
                &mut f,
                [left + m.gap, top + pad, width - m.gap * 2., heading],
                title,
                m.caption,
                true,
                crate::renderer::TextAlign::Left,
            );
        }
        for (i, action) in actions.into_iter().enumerate() {
            let active = selected == Some(action);
            let pos = [
                left + pad + cell * (i % column_count) as f32,
                top + pad + heading + line * (i / column_count) as f32,
                cell,
                line,
            ];
            let [l, t, w, h] = pos;
            let hit = ClickAction::Memo(action);
            if active || f.is_hovered(hit) {
                let mut fill = th.accent;
                fill[3] = if active { 0.21 } else { 0.10 };
                f.surface(l, t, w, h, f.radius_sm, 0., fill, [0.; 4], 0., 0.);
            }
            let caption = label(action, memo, lang);
            let avail = (w - 2. * m.gap).max(1.);
            let mut size = m.label.min(h * 0.74);
            let mut short = caption;
            if let Action::Choose(format) = action {
                let units = crate::ui::workspace::label_width(caption, 1.);
                size = size.min(((avail - 1.) / units).max(m.caption.min(size)));
                if size * units > avail {
                    short = format.extension();
                }
            }
            super::aligned_label(
                &mut f,
                [l + m.gap, t, avail, h],
                short,
                size,
                active,
                crate::renderer::TextAlign::Left,
            );
            if matches!(action, Action::Pick(_)) {
                f.lucide_icon(
                    "chevron-right",
                    th.text_secondary,
                    l + w - m.icon - m.gap,
                    t + (h - m.icon) * 0.5,
                    m.icon,
                );
            }
            if action == Action::Reformat
                && crate::ui::workspace::label_width(caption, size) + m.gap <= w * 0.5
                && crate::ui::workspace::label_width("Ctrl+Shift+F", m.caption) + m.gap <= w * 0.5
            {
                super::aligned_label(
                    &mut f,
                    [l + w * 0.5, t, w * 0.5 - m.gap, h],
                    "Ctrl+Shift+F",
                    m.caption,
                    false,
                    crate::renderer::TextAlign::Right,
                );
            }
            f.hitbox_px(l, t, w, h, hit);
        }
    } else if memo.prefs.toolbar
        && memo.editing()
        && memo.is_markdown()
        && !memo.in_code()
        && !dragging
        && let Some((first, last)) = memo.editor.selection_range()
    {
        let [cx, cy, line] = memo.layout.caret(memo.editor.cursor);
        let caret_y = y + cy - memo.input_scroll;
        if caret_y + line <= y || caret_y >= y + h {
            return;
        }
        let size = m.button.min(((w - 2. * pad) / 7.).max(1.));
        let width = size * 7. + pad * 2.;
        let height = size + pad * 2.;
        let left = (x + cx - width / 2.).clamp(x, (x + w - width).max(x));
        // Never obscure the selection or an adjacent paragraph. A long
        // document with no whitespace uses the status strip, leaving the
        // mode and format controls accessible.
        let origin = y - memo.input_scroll;
        let [_, end, last_line] = memo.layout.caret(last);
        let below = origin + memo.layout.height.max(end + last_line) + m.gap;
        let above = origin + memo.layout.caret(first)[1] - height - m.gap;
        let top = if above >= y
            && memo.layout.cells.iter().all(|c| {
                let row_top = origin + c.item.top;
                c.item.text.trim().is_empty()
                    || row_top + c.item.height <= above
                    || row_top >= above + height
            }) {
            above
        } else if below + height <= y + h && below - caret_y < height * 3. {
            below
        } else {
            ctx.body_y + ctx.body_h - height
        };
        popup(&mut f, left, top, width, height);
        for (index, (action, icon)) in [
            (Action::Format(Format::Bold), "bold"),
            (Action::Format(Format::Italic), "italic"),
            (Action::Format(Format::Strike), "strikethrough"),
            (Action::Format(Format::Code), "code"),
            (Action::Format(Format::Link), "link"),
            (Action::Format(Format::Heading), "heading"),
            (Action::Pick(Picker::Fence), "square-code"),
        ]
        .into_iter()
        .enumerate()
        {
            f.ghost_icon_button(
                &m,
                [left + pad + index as f32 * size, top + pad, size, size],
                icon,
                th.text_primary,
                ClickAction::Memo(action),
            );
        }
    }
    ctx.overlay_capsules.extend(f.capsules);
    ctx.overlay_icons.extend(f.icons);
    ctx.overlay_texts.extend(f.texts);
    frame.hitboxes.extend(f.hitboxes);
}

fn location(text: &str, at: usize) -> (usize, usize) {
    use unicode_segmentation::UnicodeSegmentation;
    let prefix = &text[..text.floor_char_boundary(at.min(text.len()))];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() + 1;
    let last = prefix.rsplit_once('\n').map_or(prefix, |p| p.1);
    (line, last.graphemes(true).count() + 1)
}

pub(crate) fn diagnostic(memo: &MemoState, lang: UiLanguage) -> Option<String> {
    let error = memo.analysis.issue()?;
    let (line, col) = location(&memo.editor.text, error.offset);
    let message = match error.message.as_str() {
        "expected value" => lang.pick("값이 필요합니다", "Expected a value"),
        "key must be a string" => lang.pick("키를 큰따옴표로 감싸세요", "Expected a quoted key"),
        "trailing comma" => lang.pick("마지막 쉼표를 지우세요", "Unexpected trailing comma"),
        "trailing characters" => lang.pick(
            "값 다음에 불필요한 문자가 있습니다",
            "Unexpected trailing characters",
        ),
        "Syntax error" => lang.pick("문법을 확인하세요", "Syntax error"),
        "Missing end" => lang.pick("end가 필요합니다", "Missing end"),
        "Analysis limit exceeded" => lang.pick("분석 한도를 넘었습니다", "Analysis limit exceeded"),
        other => other,
    };
    let prefix = lang.pick("오류", "Error");
    let position = if lang == UiLanguage::Ko {
        format!("{line}행 {col}열")
    } else {
        format!("Ln {line} Col {col}")
    };
    Some(format!("{prefix}  {position}    {message}"))
}

pub(super) fn footer(
    memo: &MemoState,
    frame: &mut UiFrame<'_>,
    ctx: &TabDrawCtx<'_>,
    lang: UiLanguage,
    y: f32,
) -> f32 {
    use crate::renderer::TextAlign;
    use crate::state::memo::MemoStatus;
    let m = ctx.metrics;
    let (x, w) = (ctx.body_x, ctx.avail_w);
    let b = &memo.editor;
    let section = memo.analysis.at(b.cursor);
    let format = section.map_or(memo.format(), |s| s.format);
    let (line, col) = location(&b.text, b.cursor);
    if !matches!(memo.status, MemoStatus::Error | MemoStatus::RecoveredCopy) {
        let position = if memo.prefs.mode == Mode::Preview {
            lang.pick("프리뷰", "Preview").to_owned()
        } else if lang == UiLanguage::Ko {
            format!("{line}행 {col}열")
        } else {
            format!("Ln {line} Col {col}")
        };
        let extra = if memo.analysis.busy() {
            lang.pick("검사 중", "Checking").to_owned()
        } else if memo.format() != memo.file_format() {
            format!(
                ".{} {}",
                memo.file_format().extension(),
                lang.pick("파일", "file")
            )
        } else if section.is_some() && memo.analysis.issue().is_none() {
            lang.pick("UTF-8 · 검사 통과", "UTF-8 · Valid").to_owned()
        } else {
            "UTF-8".to_owned()
        };
        let reserved = super::status(memo, lang)
            .map(|message| crate::ui::workspace::label_width(message, m.caption) + m.gap)
            .unwrap_or_default();
        // Drop whole fields before truncating coordinates or colliding with
        // the save status. The format is always available in the header.
        let available = (w - reserved).max(0.);
        let name = format.label();
        let candidates = [
            format!("{name} · {extra} · {position}"),
            format!("{name} · UTF-8 · {position}"),
            format!("{name} · {position}"),
            position,
            if memo.prefs.mode == Mode::Edit {
                format!("{line}:{col}")
            } else {
                String::new()
            },
        ];
        if let Some(info) = candidates
            .iter()
            .find(|label| crate::ui::workspace::label_width(label, m.caption) <= available)
        {
            super::aligned_label(
                frame,
                [x + reserved, y, available, m.button],
                info,
                m.caption,
                false,
                TextAlign::Right,
            );
        }
    }

    if let Some(label) = diagnostic(memo, lang) {
        let top = y - m.button;
        let hit = ClickAction::Memo(Action::Diagnostic);
        frame.surface(
            x,
            top,
            w,
            m.button,
            frame.radius_sm,
            0.,
            [0.; 4],
            frame.theme.danger,
            0.,
            frame.hover_factor(hit, false),
        );
        super::aligned_label(
            frame,
            [x + m.tight, top, w - 2. * m.tight, m.button],
            &label,
            m.caption,
            true,
            TextAlign::Left,
        );
        frame.texts.last_mut().unwrap().color = frame.theme.text_danger;
        frame.hitbox_px(x, top, w, m.button, hit);
        return top - m.tight;
    }
    y - m.gap
}
