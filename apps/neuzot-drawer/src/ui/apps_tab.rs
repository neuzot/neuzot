use crate::state::scrollbar::{ScrollBar, ScrollTarget};
use crate::apps::AppEntry;
use crate::renderer::{IconItem, TextAlign, TextItem};
use crate::state::DomainState;
use crate::state::apps_state::{AppsViewMode, cached_icon};
use crate::theme;
use crate::ui::tabs::TabDrawCtx;
use crate::ui::{ClickAction, HitBox, UiFrame, files_tab::header};

/// The last painted rows define the Enter target, including a partial final
/// grid row. A queued scroll or an unpainted search must not launch a stale app.
pub(crate) fn visible_app_target(
    hitboxes: &[HitBox],
    selected: usize,
    scroll: usize,
    original_index: usize,
) -> bool {
    let Some(row) = selected.checked_sub(scroll) else {
        return false;
    };
    hitboxes
        .iter()
        .filter_map(|hit| match hit.action {
            ClickAction::LaunchApp(index) => Some(index),
            _ => None,
        })
        .nth(row)
        == Some(original_index)
}

pub(crate) fn draw_apps_tab(domain: &mut DomainState, ctx: &mut TabDrawCtx<'_>) {
    let lang = domain.theme.ui_config.language;
    let s = ctx.s;
    let ui = ctx.ui;
    let avail_w = ctx.avail_w;
    let body_x = ctx.body_x;
    let body_y = ctx.body_y;
    let body_h = ctx.body_h;
    let glass_card_bg = ctx.glass_card_bg;
    let is_grid = domain.apps.view_mode == AppsViewMode::Grid;
    let is_light = domain.theme.theme.is_light > 0.5;
    let palette = neuzot_ui::GlassPalette::for_mode(is_light);
    let list_y = body_y + header::height(ctx.metrics, avail_w, domain.files.show_search) + ctx.metrics.gap;
    let list_h = (body_y + body_h - list_y).max(60.0 * s);
    let name_fs = ctx.metrics.body;
    let comment_fs = (12.0 * s * ui.sqrt()).clamp(11.0 * s, 16.0 * s);
    let icon_px = (domain.theme.theme.icon_size * 1.5).clamp(20.0, 40.0) * s;
    let row_h = (16.0 * s + name_fs * 1.35 + comment_fs * 1.35)
        .max(icon_px + 12.0 * s)
        .max(46.0 * s);
    let row_gap = 0.0;

    // Grid 모드 메트릭 (스크롤바 전용 거터 고려)
    let sb_gutter = 12.0 * s;
    let grid_gap = ctx.metrics.gap;
    let grid_cols = (((avail_w - sb_gutter) / (96.0 * s * ui.sqrt())).floor() as usize).clamp(2, 6);
    domain.apps.last_grid_cols = grid_cols;
    let grid_icon_px = (34.0 * s * ui.min(1.25)).clamp(26.0 * s, 44.0 * s);
    let tile_h = (grid_icon_px + 42.0 * s * ui).clamp(78.0 * s, 118.0 * s);
    let grid_vis_rows = ((list_h / (tile_h + grid_gap)).floor() as usize).max(1);
    let grid_page_cap = grid_cols * grid_vis_rows;

    let max_list_rows = ((list_h / (row_h + row_gap)).floor() as usize).max(1);
    let vis_capacity = if is_grid {
        grid_page_cap
    } else {
        max_list_rows
    };

    let (total_filtered, sel_idx, scroll_idx, max_scroll_idx, filtered) = {
        let all_filtered = domain.apps.filtered(ctx.ime_preedit, domain.files.show_search);
        let total = all_filtered.len();
        let (sel, scr, max_scr) = if total == 0 {
            (0, 0, 0)
        } else {
            let sel = domain.apps.selected.min(total - 1);
            let mut scr = domain.apps.scroll;
            let follow = domain.apps.follow_selected;
            if is_grid {
                // 행 단위 정렬 스크롤 (마지막 부분 행까지 끝까지 도달 가능)
                let total_rows = total.div_ceil(grid_cols);
                let max_scr = total_rows.saturating_sub(grid_vis_rows) * grid_cols;
                scr = ((scr / grid_cols) * grid_cols).min(max_scr);
                if follow {
                    if sel < scr {
                        scr = (sel / grid_cols) * grid_cols;
                    } else if sel >= scr + grid_page_cap {
                        let sel_row = sel / grid_cols;
                        scr = sel_row.saturating_sub(grid_vis_rows - 1) * grid_cols;
                    }
                    scr = scr.min(max_scr);
                }
                (sel, scr, max_scr)
            } else {
                let max_scr = total.saturating_sub(max_list_rows);
                scr = scr.min(max_scr);
                if follow {
                    if sel < scr {
                        scr = sel;
                    } else if sel >= scr + max_list_rows {
                        scr = sel + 1 - max_list_rows;
                    }
                    scr = scr.min(max_scr);
                }
                (sel, scr, max_scr)
            }
        };
        let items: Vec<(usize, AppEntry)> = all_filtered
            .into_iter()
            .skip(scr)
            .take(vis_capacity)
            .map(|(orig_idx, a)| (orig_idx, a.clone()))
            .collect();
        (total, sel, scr, max_scr, items)
    };
    domain.apps.selected = sel_idx;
    domain.apps.scroll = scroll_idx;
    let has_scrollbar = max_scroll_idx > 0;
    let content_w = if has_scrollbar {
        (avail_w - sb_gutter).max(120.0 * s)
    } else {
        avail_w
    };
    let tile_w = (content_w - grid_gap * ((grid_cols - 1) as f32)) / (grid_cols as f32);
    header::draw(domain, ctx, Some(total_filtered));
    let capsules = &mut *ctx.capsules;
    let icons = &mut *ctx.icons;
    let texts = &mut *ctx.texts;
    let hitboxes = &mut *ctx.hitboxes;
    let mut ui_frame = UiFrame::new(s, &domain.theme.theme, domain.drawer.hovered_action)
        .with_hover_t(domain.drawer.anim_hover_t);

    if filtered.is_empty() {
        let e_title_fs = (14.0 * s * ui).clamp(12.0 * s, 22.0 * s);
        let e_sub_fs = (11.5 * s * ui).clamp(10.0 * s, 18.0 * s);
        let ey = list_y + (list_h - (e_title_fs * 1.4 + e_sub_fs * 1.4)) * 0.42;
        texts.push(TextItem {
            spans: Vec::new(),
            text: if domain.files.show_search {
                lang.pick("일치하는 앱이 없습니다", "No matching apps")
            } else {
                lang.pick("앱이 없습니다", "No apps available")
            }.to_string(),
            left: body_x,
            top: ey,
            width: avail_w,
            height: e_title_fs * 1.4,
            font_size: e_title_fs,
            color: domain.theme.theme.text_primary,
            bold: false,
            align: TextAlign::Center,
            clip_y: None,
        });
        texts.push(TextItem {
            spans: Vec::new(),
            text: if domain.files.show_search {
                lang.pick("다른 이름으로 검색해 보세요", "Try a different name").to_string()
            } else {
                String::new()
            },
            left: body_x,
            top: ey + e_title_fs * 1.4 + 4.0 * s,
            width: avail_w,
            height: e_sub_fs * 1.4,
            font_size: e_sub_fs,
            color: domain.theme.theme.text_secondary,
            bold: false,
            align: TextAlign::Center,
            clip_y: None,
        });
        capsules.append(&mut ui_frame.capsules);
        texts.append(&mut ui_frame.texts);
        hitboxes.append(&mut ui_frame.hitboxes);
        return;
    }

    if is_grid {
        // ── GRID VIEW MODE ──
        let g_name_fs = (11.2 * s * ui).clamp(10.0 * s, 14.0 * s);
        for (vis_idx, (orig_idx, app)) in filtered.into_iter().enumerate() {
            let col = vis_idx % grid_cols;
            let row = vis_idx / grid_cols;
            let tx = body_x + (col as f32) * (tile_w + grid_gap);
            let ty = list_y + (row as f32) * (tile_h + grid_gap);
            let is_sel = (domain.apps.scroll + vis_idx) == domain.apps.selected;
            let action = ClickAction::LaunchApp(orig_idx);
            let hover_f = ui_frame.hover_factor(action, false);

            ui_frame.surface(
                tx,
                ty,
                tile_w,
                tile_h,
                12.0 * s,
                1.0 * s,
                if is_sel {
                    palette.row_selected
                } else {
                    glass_card_bg
                },
                if is_sel {
                    [
                        domain.theme.theme.accent[0],
                        domain.theme.theme.accent[1],
                        domain.theme.theme.accent[2],
                        0.72,
                    ]
                } else {
                    domain.theme.theme.hairline_border
                },
                if is_sel { 0.35 } else { 0.0 },
                hover_f,
            );

            let icon_path = cached_icon(
                &mut domain.apps.icon_path_cache, &app.icon, &domain.theme.theme.icon_theme,
            );
            let ic_x = tx + (tile_w - grid_icon_px) * 0.5;
            let ic_y = ty + 14.0 * s;
            if let Some(path) = icon_path {
                icons.push(IconItem::from_file(path, ic_x, ic_y, grid_icon_px));
            } else {
                let (badge_bg, badge_border, badge_fg) =
                    fallback_badge_palette(&app.name, is_light);
                ui_frame.surface(
                    ic_x,
                    ic_y,
                    grid_icon_px,
                    grid_icon_px,
                    10.0 * s,
                    1.0 * s,
                    badge_bg,
                    badge_border,
                    0.0,
                    0.0,
                );
                let initial = app
                    .name
                    .chars()
                    .find(|c| c.is_alphanumeric())
                    .unwrap_or('A')
                    .to_uppercase()
                    .to_string();
                let mono_fs = (grid_icon_px * 0.46).clamp(12.0 * s, 20.0 * s);
                texts.push(TextItem {
                    spans: Vec::new(),
                    text: initial,
                    left: ic_x,
                    top: ic_y + (grid_icon_px - mono_fs * 1.25) * 0.5,
                    width: grid_icon_px,
                    height: grid_icon_px,
                    font_size: mono_fs,
                    color: badge_fg,
                    bold: true,
                    align: TextAlign::Center,
                    clip_y: None,
                });
            }

            let short_name: String = if app.name.chars().count() > 14 {
                format!(
                    "{}…",
                    app.name.chars().take(13).collect::<String>().trim_end()
                )
            } else {
                app.name
            };
            texts.push(TextItem {
                spans: Vec::new(),
                text: short_name,
                left: tx + 6.0 * s,
                top: ic_y + grid_icon_px + 8.0 * s,
                width: (tile_w - 12.0 * s).max(24.0 * s),
                height: g_name_fs * 1.4,
                font_size: g_name_fs,
                color: if is_sel {
                    domain.theme.theme.text_accent
                } else {
                    domain.theme.theme.text_primary
                },
                bold: is_sel,
                align: TextAlign::Center,
                clip_y: Some([ty, ty + tile_h - 4.0 * s]),
            });

            if is_sel {
                let badge_w = (20.0 * s * ui).clamp(18.0 * s, 26.0 * s);
                let badge_h = (16.0 * s * ui).clamp(15.0 * s, 22.0 * s);
                let badge_x = tx + tile_w - badge_w - 6.0 * s;
                let badge_y = ty + 6.0 * s;
                let badge_fs = (10.0 * s * ui).clamp(9.5 * s, 13.5 * s);
                ui_frame.surface(
                    badge_x,
                    badge_y,
                    badge_w,
                    badge_h,
                    5.0 * s,
                    1.0 * s,
                    domain.theme.theme.bg_surface_high,
                    domain.theme.theme.hairline_border,
                    0.25,
                    0.0,
                );
                texts.push(TextItem {
                    spans: Vec::new(),
                    text: "↵".to_string(),
                    left: badge_x,
                    top: badge_y + (badge_h - badge_fs * 1.2) * 0.5,
                    width: badge_w,
                    height: badge_h,
                    font_size: badge_fs,
                    color: domain.theme.theme.text_accent,
                    bold: true,
                    align: TextAlign::Center,
                    clip_y: Some([ty, ty + tile_h - 4.0 * s]),
                });
            }

            hitboxes.push(HitBox {
                x: tx / s,
                y: ty / s,
                w: tile_w / s,
                h: tile_h / s,
                action,
            });
        }
    } else {
        // ── LIST VIEW MODE ──
        let divider_col = palette.divider;
        let icon_slot_left = body_x + (12.0 * s);
        let text_left = icon_slot_left + icon_px + (10.0 * s);
        let text_w = (content_w - ((12.0 * s) + icon_px + (24.0 * s))).max(60.0 * s);

        let sel_in_view = domain.apps.selected >= domain.apps.scroll
            && domain.apps.selected < domain.apps.scroll + filtered.len();
        let hint_w = (24.0 * s * ui).clamp(22.0 * s, 32.0 * s);
        let hint_h = (20.0 * s * ui).clamp(18.0 * s, 26.0 * s);
        let hint_fs = (11.5 * s * ui).clamp(10.5 * s, 15.0 * s);
        if sel_in_view {
            let max_vis_f = (filtered.len().saturating_sub(1)) as f32;
            let sel_vis = domain.drawer.anim_app_sel_vis.clamp(0.0, max_vis_f);
            let sel_ry = list_y + sel_vis * (row_h + row_gap);
            ui_frame.surface(
                body_x,
                sel_ry + 1.0 * s,
                content_w,
                row_h - 2.0 * s,
                8.0 * s,
                1.0 * s,
                palette.row_selected,
                [0.0; 4],
                0.25,
                0.0,
            );
            let bar_h = (row_h * 0.46).max(16.0 * s);
            ui_frame.surface(
                body_x + 3.0 * s,
                sel_ry + (row_h - bar_h) * 0.5,
                3.0 * s,
                bar_h,
                1.5 * s,
                0.0,
                [
                    domain.theme.theme.accent[0],
                    domain.theme.theme.accent[1],
                    domain.theme.theme.accent[2],
                    0.95,
                ],
                [0.0; 4],
                0.0,
                0.0,
            );
            let hint_x = body_x + content_w - hint_w - 10.0 * s;
            let hint_y = sel_ry + (row_h - hint_h) * 0.5;
            ui_frame.surface(
                hint_x,
                hint_y,
                hint_w,
                hint_h,
                6.0 * s,
                1.0 * s,
                domain.theme.theme.bg_elevated,
                domain.theme.theme.hairline_border,
                0.0,
                0.0,
            );
            texts.push(TextItem {
                spans: Vec::new(),
                text: "↵".to_string(),
                left: hint_x,
                top: hint_y + (hint_h - hint_fs * 1.22) * 0.5,
                width: hint_w,
                height: hint_h,
                font_size: hint_fs,
                color: domain.theme.theme.text_accent,
                bold: true,
                align: TextAlign::Center,
                clip_y: None,
            });
        }

        for (vis_idx, (orig_idx, app)) in filtered.into_iter().enumerate() {
            let ry = list_y + (vis_idx as f32) * (row_h + row_gap);
            let is_sel = (domain.apps.scroll + vis_idx) == domain.apps.selected;
            let action = ClickAction::LaunchApp(orig_idx);
            let hover_f = ui_frame.hover_factor(action, false);

            if !is_sel && hover_f > 0.01 {
                ui_frame.surface(
                    body_x,
                    ry + 1.0 * s,
                    content_w,
                    row_h - 2.0 * s,
                    8.0 * s,
                    0.0,
                    domain.theme.theme.bg_elevated,
                    domain.theme.theme.hairline_border,
                    0.0,
                    hover_f,
                );
            } else if !is_sel {
                ui_frame.surface(
                    body_x + (8.0 * s),
                    ry + row_h - 1.0 * s,
                    (content_w - (16.0 * s)).max(20.0 * s),
                    1.0 * s,
                    0.0,
                    0.0,
                    divider_col,
                    divider_col,
                    0.0,
                    0.0,
                );
            }

            let icon_path = cached_icon(
                &mut domain.apps.icon_path_cache, &app.icon, &domain.theme.theme.icon_theme,
            );
            if let Some(path) = icon_path {
                icons.push(IconItem::from_file(
                    path,
                    icon_slot_left,
                    ry + (row_h - icon_px) * 0.5,
                    icon_px,
                ));
            } else {
                let badge_y = ry + (row_h - icon_px) * 0.5;
                let (badge_bg, badge_border, badge_fg) =
                    fallback_badge_palette(&app.name, is_light);
                ui_frame.surface(
                    icon_slot_left,
                    badge_y,
                    icon_px,
                    icon_px,
                    8.0 * s,
                    1.0 * s,
                    badge_bg,
                    badge_border,
                    0.0,
                    0.0,
                );
                let initial = app
                    .name
                    .chars()
                    .find(|c| c.is_alphanumeric())
                    .unwrap_or('A')
                    .to_uppercase()
                    .to_string();
                let mono_fs = (icon_px * 0.48).clamp(11.0 * s, 18.0 * s);
                texts.push(TextItem {
                    spans: Vec::new(),
                    text: initial,
                    left: icon_slot_left,
                    top: badge_y + (icon_px - mono_fs * 1.25) * 0.5,
                    width: icon_px,
                    height: icon_px,
                    font_size: mono_fs,
                    color: badge_fg,
                    bold: true,
                    align: TextAlign::Center,
                    clip_y: None,
                });
            }
            let row_text_w = if is_sel {
                (text_w - hint_w - 14.0 * s).max(60.0 * s)
            } else {
                text_w
            };
            texts.push(TextItem {
                spans: Vec::new(),
                text: app.name,
                left: text_left,
                top: if app.comment.is_empty() { ry + (row_h - name_fs * 1.25) * 0.5 } else { ry + 7.0 * s },
                width: row_text_w,
                height: name_fs * 1.35,
                font_size: name_fs,
                color: if is_sel {
                    domain.theme.theme.text_accent
                } else {
                    domain.theme.theme.text_primary
                },
                bold: is_sel,
                align: TextAlign::Left,
                clip_y: None,
            });
            if !app.comment.is_empty() {
                texts.push(TextItem {
                    spans: Vec::new(),
                    text: app.comment,
                    left: text_left,
                    top: ry + (7.0 * s) + name_fs * 1.30,
                    width: row_text_w,
                    height: comment_fs * 1.35,
                    font_size: comment_fs,
                    color: domain.theme.theme.text_secondary,
                    bold: false,
                    align: TextAlign::Left,
                    clip_y: None,
                });
            }

            hitboxes.push(HitBox {
                x: body_x / s,
                y: ry / s,
                w: content_w / s,
                h: row_h / s,
                action,
            });
        }
    }
    capsules.append(&mut ui_frame.capsules);
    texts.append(&mut ui_frame.texts);
    hitboxes.append(&mut ui_frame.hitboxes);

    if has_scrollbar {
        let step = if is_grid { grid_cols } else { 1 };
        let visible = if is_grid { grid_vis_rows } else { max_list_rows };
        ui_frame.scroll_indicator(
            body_x + avail_w + 4.0 * s, list_y, list_h,
            ScrollBar::new(ScrollTarget::Apps(step), max_scroll_idx / step, visible, scroll_idx / step),
        );
        capsules.extend(ui_frame.capsules);
        hitboxes.extend(ui_frame.hitboxes);
    }
}

/// Computes a deterministic Liquid-Glass tinted fallback badge palette from an app name.
fn fallback_badge_palette(name: &str, is_light: bool) -> ([f32; 4], [f32; 4], glyphon::Color) {
    const HUES: [(u8, u8, u8); 8] = [
        (0x63, 0x66, 0xF1), // Indigo
        (0x14, 0xB8, 0xA6), // Teal
        (0xF9, 0x73, 0x16), // Coral/Orange
        (0xF5, 0x9E, 0x0B), // Amber
        (0x10, 0xB9, 0x81), // Emerald
        (0xA8, 0x55, 0xF7), // Violet
        (0x0E, 0xA5, 0xE9), // Sky
        (0xEC, 0x48, 0x99), // Rose
    ];
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    let (r, g, b) = HUES[(hash as usize) % HUES.len()];
    if is_light {
        let bg = theme::srgb_hex_to_linear(r, g, b, 0.16);
        let border = theme::srgb_hex_to_linear(r, g, b, 0.34);
        let fg = glyphon::Color::rgb(
            (r / 2).saturating_add(16),
            (g / 2).saturating_add(16),
            (b / 2).saturating_add(16),
        );
        (bg, border, fg)
    } else {
        let bg = theme::srgb_hex_to_linear(r, g, b, 0.22);
        let border = theme::srgb_hex_to_linear(r, g, b, 0.42);
        let fg = glyphon::Color::rgb(
            r.saturating_add((255 - r) / 3),
            g.saturating_add((255 - g) / 3),
            b.saturating_add((255 - b) / 3),
        );
        (bg, border, fg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_requires_matching_painted_row_after_scroll_or_query_change() {
        let hits = [3, 7, 4, 2].map(|index| HitBox {
            x: 0.0, y: 0.0, w: 1.0, h: 1.0,
            action: ClickAction::LaunchApp(index),
        });
        // Four results, e.g. three across then one in the last row.
        assert!(!visible_app_target(&hits, 2, 3, 3));
        assert!(!visible_app_target(&hits, 7, 3, 1));
        assert!(!visible_app_target(&hits, 4, 3, 2));
        assert!(!visible_app_target(&hits, 4, 4, 7));
        assert!(visible_app_target(&hits, 3, 3, 3));
        assert!(visible_app_target(&hits, 6, 3, 2));
    }

    #[test]
    fn fallback_badge_palette_is_deterministic_in_dark_and_light() {
        let a_dark = fallback_badge_palette("KDE System Settings", false);
        let b_dark = fallback_badge_palette("KDE System Settings", false);
        assert_eq!(a_dark.0, b_dark.0);
        assert_eq!(a_dark.1, b_dark.1);

        let a_light = fallback_badge_palette("KDE System Settings", true);
        let b_light = fallback_badge_palette("KDE System Settings", true);
        assert_eq!(a_light.0, b_light.0);
        assert_ne!(a_dark.0[3], a_light.0[3]);
    }
}
