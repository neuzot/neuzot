use super::{ButtonFlags, ButtonStyle, ClickAction, UiFrame, popover::fit_label, tabs::TabDrawCtx};
use crate::{
    renderer::{TextAlign, TextItem},
    state::{
        DomainState,
        request::{Action, Purpose},
    },
};

fn wrap(text: &str, width: f32, size: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for line in text.lines() {
        let mut buf = String::new();
        let mut w = 0.;
        for c in line.chars() {
            let advance = if c.is_ascii() {
                size * 0.72
            } else {
                size * 1.1
            };
            if w + advance > width && !buf.is_empty() {
                lines.push(std::mem::take(&mut buf));
                w = 0.;
            }
            buf.push(if c.is_control() { ' ' } else { c });
            w += advance;
        }
        lines.push(buf);
    }
    lines
}

pub(super) fn draw(d: &mut DomainState, ctx: &mut TabDrawCtx<'_>) {
    let Some(panel) = &mut d.ai.panel else { return };
    d.drawer.active_input_box = None;
    let lang = d.theme.ui_config.language;
    let th = &d.theme.theme;
    let mut frame =
        UiFrame::new(ctx.s, th, d.drawer.hovered_action).with_hover_t(d.drawer.anim_hover_t);
    let (x, w) = (ctx.body_x, ctx.avail_w);
    let gap = ctx.metrics.tight;
    let fs = ctx.metrics.caption.min(w / 19.);
    let line = fs * 1.45;
    let h = ctx.metrics.button.min(ctx.body_h / 6.);
    let mut y = ctx.body_y;
    let bottom = ctx.body_y + ctx.body_h - h;
    let mut text = |label: String, y: f32, bold: bool| {
        ctx.texts.push(TextItem {
            spans: vec![],
            text: label,
            left: x,
            top: y,
            width: w,
            height: line,
            font_size: fs,
            color: if bold {
                th.text_primary
            } else {
                th.text_secondary
            },
            bold,
            align: TextAlign::Left,
            clip_y: Some([ctx.body_y, bottom]),
        });
    };
    let mut visible = Vec::new();
    let focus = panel.focus;
    let mut button = |action: Action, label: &str, x: f32, y: f32, bw: f32, primary: bool| {
        visible.push(action);
        let room = bw - 2. * gap;
        let (label, font_size) = if matches!(action, Action::Save | Action::Once) {
            // Truncating “Save & send” can hide the send action.
            let width = ctx
                .measurer
                .measure_cursor_offset(label, label.len(), 100_000., fs * 2., fs)
                .0;
            (
                label.to_owned(),
                fs * (room / width.max(1.)).clamp(0.75, 1.0),
            )
        } else {
            (fit_label(label, room, fs), fs)
        };
        frame.button_styled(
            if primary {
                ButtonStyle::Primary
            } else {
                ButtonStyle::Secondary
            },
            [x, y, bw, h, 6. * ctx.s],
            &label,
            (font_size, th.text_primary),
            ButtonFlags {
                active: focus == Some(action),
                force_hover: focus == Some(action),
                bold: primary,
            },
            ClickAction::Request(action),
        );
    };
    let detail = panel.detail.and_then(|i| panel.rows.get(i));
    let title = detail.map_or(panel.title.as_str(), |r| &r.label);
    text(fit_label(title, w, fs), y, true);
    y += line + gap;
    let pager = bottom - gap - h;
    let (page, count) = if detail.is_some() || matches!(panel.purpose, Purpose::Info) {
        let lines = wrap(detail.map_or(panel.summary.as_str(), |r| &r.text), w, fs);
        let capacity = (((pager - y) / line).floor() as usize).max(1);
        let pages = lines.len().div_ceil(capacity).max(1);
        panel.offset = panel.offset.min(pages - 1);
        for l in lines
            .into_iter()
            .skip(panel.offset * capacity)
            .take(capacity)
        {
            text(l, y, false);
            y += line;
        }
        (panel.offset, pages)
    } else {
        for l in wrap(&panel.summary, w, fs) {
            if y + line > pager - h - gap {
                break;
            }
            text(l, y, false);
            y += line;
        }
        y += gap;
        let capacity = (((pager - y) / (h + gap)).floor() as usize).max(1);
        let pages = panel.rows.len().div_ceil(capacity).max(1);
        panel.page = panel.page.min(pages - 1);
        for (i, r) in panel
            .rows
            .iter()
            .enumerate()
            .skip(panel.page * capacity)
            .take(capacity)
        {
            let mut left = x;
            if panel.can_toggle(i) {
                let bw = (fs * 5.).min(w * 0.30);
                let label = if r.enabled {
                    lang.pick("✓ 포함", "✓ Send")
                } else {
                    lang.pick("제외", "Skip")
                };
                button(Action::Toggle(i), label, x, y, bw, false);
                left += bw + gap;
            }
            let act = if panel.can_pick() {
                Action::Pick(i)
            } else {
                Action::View(i)
            };
            let label = if panel.can_pick() {
                r.label.clone()
            } else {
                format!("{}  ›", r.label)
            };
            button(act, &label, left, y, x + w - left, false);
            y += h + gap;
        }
        (panel.page, pages)
    };
    if count > 1 {
        let bw = (w - gap) * 0.5;
        if page > 0 {
            button(
                Action::Page(-1),
                &format!("‹  {page}/{count}"),
                x,
                pager,
                bw,
                false,
            );
        }
        if page + 1 < count {
            button(
                Action::Page(1),
                &format!("{}/{count}  ›", page + 2),
                x + bw + gap,
                pager,
                bw,
                false,
            );
        }
    }
    let mut actions = vec![Action::Cancel];
    if detail.is_some() {
        actions.push(Action::Back);
    } else if panel.can_send() {
        if panel.can_save() {
            actions.push(Action::Save);
        }
        actions.push(Action::Once);
    }
    let bw = (w + gap) / actions.len() as f32 - gap;
    for (i, a) in actions.into_iter().enumerate() {
        let label = match a {
            Action::Once if !panel.can_save() => lang.pick("전송", "Send"),
            Action::Cancel if panel.can_send() => lang.pick("취소", "Cancel"),
            _ => a.label(lang),
        };
        button(
            a,
            label,
            x + (bw + gap) * i as f32,
            bottom,
            bw,
            a == Action::Once,
        );
    }
    panel.focus = panel.focus.filter(|a| visible.contains(a));
    panel.visible = visible;
    ctx.capsules.extend(frame.capsules);
    ctx.texts.extend(frame.texts);
    ctx.hitboxes.extend(frame.hitboxes);
}
