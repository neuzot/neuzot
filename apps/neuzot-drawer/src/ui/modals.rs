use crate::renderer::{CapsuleInstance, IconItem, TextAlign, TextItem};
use crate::state::DomainState;
use crate::ui::popover::{
    PopoverAnchor, PopoverItem, PopoverList, PopoverPlacement, PopoverRenderCtx,
};
use crate::ui::{ClickAction, HitBox, UiFrame};

struct DrawerMenuPopover {
    lang: crate::config::UiLanguage,
    anchor: PopoverAnchor,
    theme_label: String,
}

impl PopoverList for DrawerMenuPopover {
    fn anchor(&self) -> PopoverAnchor {
        self.anchor
    }

    fn items(&self) -> Vec<PopoverItem> {
        vec![
            PopoverItem::new(
                format!("Theme: {}", self.theme_label),
                ClickAction::ToggleTheme,
            ),
            PopoverItem::new("Keybinds", ClickAction::MenuKeybinds),
            PopoverItem::new(self.lang.pick("모양 설정", "Appearance"), ClickAction::MenuSettings),
            PopoverItem::new(self.lang.pick("Omni-Locus 열기", "Open Omni-Locus"), ClickAction::MenuLocus),
            PopoverItem::new(self.lang.pick("창 전체 보기", "All windows"), ClickAction::OpenWindows),
            PopoverItem::new(self.lang.pick("사이드바 접기", "Hide sidebar"), ClickAction::ToggleSidebar),
            PopoverItem::new("Info", ClickAction::MenuInfo),
            PopoverItem::new("Quit", ClickAction::MenuQuit).danger(true),
        ]
    }

    fn placement(&self) -> PopoverPlacement {
        PopoverPlacement::Below
    }

    fn width_bounds(&self, scale: f32) -> (f32, f32) {
        (176.0 * scale, 220.0 * scale)
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_modals_and_menu(
    domain: &DomainState,
    s: f32,
    ui: f32,
    panel_x: f32,
    panel_w: f32,
    panel_h: f32,
    inner_pad: f32,
    header_y: f32,
    header_h: f32,
    body_y: f32,
    overlay_capsules: &mut Vec<CapsuleInstance>,
    overlay_icons: &mut Vec<IconItem>,
    overlay_texts: &mut Vec<TextItem>,
    hitboxes: &mut Vec<HitBox>,
) {
    let th = &domain.theme.theme;
    let mut frame =
        UiFrame::new(s, th, domain.drawer.hovered_action).with_hover_t(domain.drawer.anim_hover_t);

    if domain.drawer.info_modal_open {
        let modal_w = (panel_w - (48.0 * s)).max(240.0 * s);
        let row_step = 26.0 * s * ui;
        let modal_h = 36.0 * s + 7.0 * row_step;
        let modal_x = panel_x + (panel_w - modal_w) * 0.5;
        let modal_y = body_y;
        let mut modal_bg = th.bg_surface_high;
        modal_bg[3] = modal_bg[3].max(0.96);
        frame.surface(
            modal_x,
            modal_y,
            modal_w,
            modal_h,
            frame.radius_lg,
            1.5 * s,
            modal_bg,
            th.accent,
            0.0,
            0.0,
        );
        frame.hitboxes.push(HitBox {
            x: modal_x / s,
            y: modal_y / s,
            w: modal_w / s,
            h: modal_h / s,
            action: ClickAction::ModalCard,
        });
        let m_close_w = 26.0 * s * ui;
        let m_close_x = modal_x + modal_w - (12.0 * s) - m_close_w;
        let m_close_y = modal_y + (10.0 * s);
        frame.pill_button(
            m_close_x,
            m_close_y,
            m_close_w,
            m_close_w,
            "×",
            m_close_w * 0.54,
            th.text_primary,
            false,
            false,
            true,
            ClickAction::CloseInfoModal,
        );

        let info_lines = [
            ("rice-shell", true, th.text_primary),
            (
                &format!("Version: {}", env!("CARGO_PKG_VERSION")),
                false,
                th.text_secondary,
            ),
            (&format!("Theme: {:?}", th.mode), false, th.text_secondary),
            (
                &format!("Font Size: {:.0} px", domain.drawer.font_size),
                false,
                th.text_secondary,
            ),
            (
                &format!(
                    "Width Preset: {} ({} px)",
                    domain.drawer.width_preset,
                    domain.drawer.effective_width()
                ),
                false,
                th.text_secondary,
            ),
            (
                &format!(
                    "AI Model: {} ({})",
                    domain.ai.model_label(),
                    if domain.ai.cli_backend == "codex" {
                        domain.ai.sandbox.label()
                    } else if domain.ai.cli_backend == "agy" {
                        domain
                            .ai
                            .agy_selection()
                            .and_then(|(_, e)| e)
                            .map_or("CLI", |e| e.display_name())
                    } else {
                        "CLI"
                    }
                ),
                false,
                th.text_secondary,
            ),
            (
                &format!("Icon Theme: {} ({:.0} px)", th.icon_theme, th.icon_size),
                false,
                th.text_secondary,
            ),
        ];
        for (idx, (line, bold, color)) in info_lines.iter().enumerate() {
            frame.texts.push(TextItem {
                spans: Vec::new(),
                text: (*line).to_string(),
                left: modal_x + (16.0 * s),
                top: modal_y + (14.0 * s) + (idx as f32) * row_step,
                width: modal_w - (48.0 * s),
                height: 22.0 * s * ui,
                font_size: if idx == 0 {
                    15.0 * s * ui
                } else {
                    13.0 * s * ui
                },
                color: *color,
                bold: *bold,
                align: TextAlign::Left,
                clip_y: None,
            });
        }
    }

    overlay_capsules.extend(frame.capsules);
    overlay_icons.extend(frame.icons);
    overlay_texts.extend(frame.texts);
    hitboxes.extend(frame.hitboxes);

    let menu_t = domain.drawer.menu_progress(ClickAction::ToggleMenu);
    if domain.drawer.menu_open || menu_t > 0.01 {
        let anchor = hitboxes
            .iter()
            .rev()
            .find(|hit| hit.action == ClickAction::ToggleMenu)
            .map(|hit| PopoverAnchor::new(hit.x * s, hit.y * s, hit.w * s, hit.h * s))
            .unwrap_or_else(|| {
                PopoverAnchor::new(panel_x + inner_pad, header_y, header_h, header_h)
            });
        let menu_popover = DrawerMenuPopover {
            lang: domain.theme.ui_config.language,
            anchor,
            theme_label: th.mode.label().to_string(),
        };
        let mut pop_ctx = PopoverRenderCtx {
            progress: menu_t.max(0.02),
            interactive: domain.drawer.menu_open,
            theme: th,
            scale: s,
            ui,
            bounds_w: panel_w,
            bounds_h: panel_h,
            hovered_action: domain.drawer.hovered_action,
            anim_hover_t: domain.drawer.anim_hover_t,
            overlay_capsules,
            overlay_icons,
            overlay_texts,
            hitboxes,
        };
        menu_popover.render(&mut pop_ctx);
    }
}
