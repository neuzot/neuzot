use super::Name;
use crate::renderer::{CapsuleInstance, TextAlign, TextItem};
use crate::state::DomainState;
use crate::ui::{ClickAction, TextMeasurer, layout::DrawerScene};

pub(super) fn draw(
    scene: &mut DrawerScene,
    d: &DomainState,
    [px, py]: [f32; 2],
    name: Option<&Name>,
    measurer: &mut dyn TextMeasurer,
) {
    let lang = d.theme.ui_config.language;
    let theme = &d.theme.theme;
    let (title, caption) = match name {
        Some(n) => {
            let hint = if d.drawer.inspect_once {
                lang.pick("클릭해 복사 · Esc 취소", "Click to copy · Esc to cancel")
            } else {
                lang.pick("클릭해 복사", "Click to copy")
            };
            (n.path(), format!("{}  ·  {hint}", n.symbol))
        }
        None => (
            lang.pick("요소를 가리키세요", "Point at an element")
                .to_owned(),
            lang.pick(
                "클릭해 이름 복사 · Esc 취소",
                "Click to copy a name · Esc to cancel",
            )
            .to_owned(),
        ),
    };
    let s = d.drawer.scale.max(1) as f32;
    let width = d.drawer.width as f32 * s;
    let height = d.drawer.height as f32 * s;
    let pad = 11. * s;
    let font = d.drawer.font_size.clamp(13., 16.) * s;
    let small = font * 0.85;
    let mut measure = |text: &str, size| {
        measurer
            .measure_cursor_offset(text, text.len(), 4096. * s, 64. * s, size)
            .0
    };
    let content = (measure(&title, font) * 1.08).max(measure(&caption, small));
    let w = (content.ceil() + 2. * pad + 2. * s).min(width);
    let text_w = (w - 2. * pad).max(s);
    let mut line_height = |text: &str, size| {
        let lines = measurer
            .measure_wrapped_line_count(text, text_w, size)
            .max(1);
        (lines as f32 * size * 1.25).ceil() + s
    };
    let heading = line_height(&title, font);
    let detail = line_height(&caption, small);
    let h = (heading + detail + 19. * s).min(height);
    let place = |p: f32, size: f32, limit: f32| {
        let gap = 16. * s;
        let offset = if p + gap + size <= limit {
            p + gap
        } else {
            p - gap - size
        };
        offset.clamp(0., limit - size)
    };
    let x = place(px * s, w, width);
    let mut y = place(py * s, h, height);
    if let Some(card) = scene
        .hitboxes
        .iter()
        .rev()
        .find(|hit| hit.action == ClickAction::ModalCard && hit.contains(px, py))
    {
        let below = (card.y + card.h + 5.) * s;
        let above = (card.y - 5.) * s - h;
        if below + h <= height {
            y = below;
        } else if above >= 0. {
            y = above;
        }
    }

    let outside = |l: f32, t: f32, width: f32, height: f32| {
        l + width <= x || l >= x + w || t + height <= y || t >= y + h
    };
    scene
        .overlay_texts
        .retain(|item| outside(item.left, item.top, item.width, item.height));
    scene
        .overlay_icons
        .retain(|item| outside(item.left, item.top, item.size, item.size));
    let mut bg = theme.bg_surface_high;
    bg[3] = 1.;
    let card = CapsuleInstance {
        rect: [x, y, w, h],
        params: [8. * s, s, 0., 0.],
        bg_color: bg,
        border_color: theme.hairline_border,
        accent_color: theme.accent,
    };
    if w > 2. * s && h > 2. * s {
        scene.overlay_capsules.push(CapsuleInstance {
            rect: [x + s, y + s, w - 2. * s, h - 2. * s],
            params: [7. * s, 0., 0., 0.],
            ..card
        });
    }
    scene.overlay_capsules.push(card);
    for (text, size, top, line, color, bold) in [
        (title, font, y + 8. * s, heading, theme.text_primary, true),
        (
            caption,
            small,
            y + 11. * s + heading,
            detail,
            theme.text_accent,
            false,
        ),
    ] {
        scene.overlay_texts.push(TextItem {
            spans: Vec::new(),
            text,
            left: x + pad,
            top,
            width: text_w,
            height: line,
            font_size: size,
            color,
            bold,
            align: TextAlign::Left,
            clip_y: Some([y, y + h]),
        });
    }
}
