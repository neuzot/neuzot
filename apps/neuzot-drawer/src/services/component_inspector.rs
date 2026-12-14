//! In-process inspector. Only the drawer's own Wayland events feed this service.
use crate::renderer::{CapsuleInstance, TextAlign, TextItem};
use crate::state::DomainState;
use crate::ui::{TextMeasurer, layout::DrawerScene};

#[derive(Default)]
pub(crate) struct ComponentInspector {
    // Logical coordinates survive changes in output scale.
    pointer: Option<[f32; 2]>,
}

impl ComponentInspector {
    pub(crate) fn set_pointer(&mut self, pointer: Option<[f32; 2]>) {
        self.pointer = pointer;
    }

    pub(crate) fn draw(
        &self,
        scene: &mut DrawerScene,
        domain: &DomainState,
        alt: bool,
        measurer: &mut dyn TextMeasurer,
    ) {
        if !alt || !domain.drawer.drawer_focused {
            return;
        }
        let Some([x, y]) = self.pointer else { return };
        let drawer = &domain.drawer;
        let s = drawer.scale.max(1) as f32;
        let [px, py] = [x * s, y * s];
        let width = drawer.width as f32 * s;
        let height = drawer.height as f32 * s;
        if !(0.0..width).contains(&px) || !(0.0..height).contains(&py) {
            return;
        }

        // Match click precedence, including menus and modal masking.
        let name = if let Some(hit) = scene.hitboxes.iter().rev().find(|hit| hit.contains(x, y)) {
            let mut name = format!("{:?}", hit.action);
            if let Some(i) = name.find('(') {
                name.truncate(i);
            }
            name
        } else if drawer.info_modal_open {
            return;
        } else if drawer
            .active_input_box
            .is_some_and(|(x, y, w, h, _)| (x..=x + w).contains(&px) && (y..=y + h).contains(&py))
        {
            "ActiveInput".to_owned()
        } else if drawer.output_text_boxes.iter().any(|b| {
            (b.left..=b.left + b.width).contains(&px)
                && (b.top.max(b.clip_top)..=b.bottom.min(b.clip_bottom)).contains(&py)
        }) {
            "OutputTextBox".to_owned()
        } else {
            return;
        };

        let font = drawer.font_size.clamp(12.0, 16.0) * s;
        let measured = measurer
            .measure_cursor_offset(&name, name.len(), 4096.0 * s, 64.0 * s, font)
            .0;
        let w = (measured.ceil() + 22.0 * s).min(width);
        let h = (font * 1.25 + 12.0 * s).min(height);
        let place = |p: f32, size: f32, limit: f32| {
            let gap = 16.0 * s;
            if p + gap + size <= limit {
                p + gap
            } else {
                (p - gap - size).max(0.0)
            }
        };
        let x = place(px, w, width);
        let y = place(py, h, height);
        let theme = &domain.theme.theme;
        let mut bg = theme.bg_base;
        bg[3] = 1.0;
        scene.overlay_capsules.push(CapsuleInstance {
            rect: [x, y, w, h],
            params: [6.0 * s, s, 0.0, 0.0],
            bg_color: bg,
            border_color: theme.hairline_border,
            accent_color: theme.accent,
        });
        scene.overlay_texts.push(TextItem {
            spans: Vec::new(),
            text: name,
            left: x,
            top: y + 6.0 * s,
            width: w,
            height: h,
            font_size: font,
            color: theme.text_primary,
            bold: false,
            align: TextAlign::Center,
            clip_y: None,
        });
    }
}
