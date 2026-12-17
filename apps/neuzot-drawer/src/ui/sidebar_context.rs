//! Keep page, media and dashboard controls stationary while content changes.
use super::{ClickAction, ControlState, UiFrame, label};
use super::{TextAlign, aligned_label, place_text};
use crate::config::UiLanguage;
use crate::state::calendar::{Calendar, Navigation};
use crate::state::control_state::SidebarPage as Page;
use ClickAction::{ControlMediaNext, ControlMediaPlayPause, ControlMediaPrev, SidebarAlerts};

pub(super) fn draw(
    f: &mut UiFrame<'_>,
    areas_px: &mut super::Areas,
    control_state: &ControlState,
    [x, y, w, h]: [f32; 4],
    s: f32,
    lang: crate::config::UiLanguage,
) {
    let snapshot = &control_state.snapshot;
    let th = f.theme;
    // A six-week month, playback controls and the dashboard share this column.
    let s = s.min((h / 246.).max(f.scale));
    let line = 19. * s;
    let control = 32. * s;
    let gap = 8. * s;
    if h < control || w < control {
        return;
    }
    let page_min = control + 28. * s + 7. * 14. * f.scale;
    let footer = if w < 100. * s { 52. * s } else { 40. * s };
    let h = if h >= page_min + control + gap * 2. + footer {
        super::super::dashboard::thumbnail(
            f,
            areas_px,
            &control_state.status,
            lang,
            [x, y + h - footer, w, footer],
            s,
        );
        h - footer - gap
    } else {
        h
    };
    let mut at = y;
    let bottom = y + h;
    let media_room = (h - page_min - gap).min(2. * line + control);
    if let Some(media) = &snapshot.media
        && media_room >= control
    {
        let title = if media.title.trim().is_empty() {
            &media.player
        } else {
            &media.title
        };
        if media_room >= line + control {
            label(f, [x, at, w, line], title, 13. * s, true);
            at += line;
            let artist = media.artist.trim();
            if media_room >= 2. * line + control
                && w >= 100. * s
                && !artist.is_empty()
                && artist != title
            {
                label(f, [x, at, w, line], artist, 11.5 * s, false);
                at += line;
            }
        }
        let playing = media.status.eq_ignore_ascii_case("playing");
        let controls = [
            ("skip-back", ControlMediaPrev),
            (
                if playing { "pause" } else { "play" },
                ControlMediaPlayPause,
            ),
            ("skip-forward", ControlMediaNext),
        ];
        let visible = if w >= 72. * s {
            &controls[..]
        } else {
            &controls[1..2]
        };
        let slot = (w / visible.len() as f32).min(42. * s);
        let left = x + (w - slot * visible.len() as f32) * 0.5;
        for (i, &(icon, action)) in visible.iter().enumerate() {
            let bx = left + i as f32 * slot;
            let primary = action == ControlMediaPlayPause;
            let diameter = (slot - 2. * s).min(control - 2. * s);
            let size = if primary { 16. } else { 14. } * s;
            let cx = bx + slot * 0.5;
            let cy = at + control * 0.5;
            let hover = f.hover_factor(action, false);
            let mut tint = th.accent;
            tint[3] = (if primary { 0.11 } else { 0. }) + hover * 0.12;
            let r = diameter * 0.5;
            f.surface(
                cx - r,
                cy - r,
                diameter,
                diameter,
                r,
                0.,
                tint,
                [0.; 4],
                0.,
                0.,
            );
            let fg = if primary || hover > 0. {
                th.text_primary
            } else {
                th.text_secondary
            };
            f.lucide_icon(icon, fg, cx - size * 0.5, cy - size * 0.5, size);
            f.hitbox_px(bx, at, slot, control, action);
        }
    }

    let at = if media_room >= control {
        y + media_room + gap
    } else {
        y
    };
    if at > y {
        f.surface(
            x,
            at - gap * 0.5,
            w,
            f.scale,
            0.,
            0.,
            th.hairline_border,
            [0.; 4],
            0.,
            0.,
        );
    }
    tabs(f, control_state, [x, at, w, control], s, lang);
    let area = [x, at + control, w, bottom - at - control];
    match control_state.sidebar_page {
        Page::Alerts => alerts(f, control_state, area, s, lang),
        Page::Calendar => calendar(f, &control_state.calendar, area, s, lang),
    }
}

fn tabs(
    f: &mut UiFrame<'_>,
    state: &ControlState,
    [x, y, w, h]: [f32; 4],
    s: f32,
    lang: UiLanguage,
) {
    let count = state.snapshot.notifications.len();
    let number = if count >= 20 {
        "20+".to_owned()
    } else {
        count.to_string()
    };
    let slot = w * 0.5;
    let unit = s.min(
        slot / match lang {
            UiLanguage::Ko => 74.,
            UiLanguage::En => 94.,
        },
    );
    let show_labels = unit >= 0.92 * f.scale;
    let u = unit.max(f.scale);
    let th = f.theme;
    for (i, (page, icon, title)) in [
        (Page::Alerts, "bell", lang.pick("알림", "Alerts")),
        (Page::Calendar, "calendar", lang.pick("달력", "Calendar")),
    ]
    .into_iter()
    .enumerate()
    {
        let left = x + slot * i as f32;
        let active = page == state.sidebar_page;
        let action = ClickAction::SidebarPage(page);
        f.menu_highlight([left, y, slot, h], action, active, false, 1.);
        f.hitbox_px(left, y, slot, h, action);
        let tint = if active {
            th.text_accent
        } else {
            th.text_secondary
        };
        let badge = page == Page::Alerts && count != 0;
        let icon_size = (14. * u).min(22. * f.scale);
        let badge_w = if badge {
            (2. + number.len() as f32 * 6.5) * u
        } else {
            0.
        };
        let title_w = if !show_labels {
            0.
        } else {
            (match (lang, page) {
                (UiLanguage::Ko, _) => 26.,
                (UiLanguage::En, Page::Alerts) => 46.,
                (UiLanguage::En, Page::Calendar) => 62.,
            }) * u
        };
        let gap = if show_labels { 4. * u } else { 0. };
        let width = icon_size + gap + title_w + badge_w;
        let start = left + (slot - width) * 0.5;
        f.lucide_icon(icon, tint, start, y + (h - icon_size) * 0.5, icon_size);
        if show_labels {
            label(
                f,
                [start + icon_size + gap, y, title_w, h],
                title,
                11. * u,
                active,
            );
        }
        if badge {
            label(
                f,
                [start + width - badge_w, y, badge_w, h],
                &number,
                10. * u,
                true,
            );
        }
        if active {
            let mark = (slot * 0.5).min(36. * u);
            f.surface(
                left + (slot - mark) * 0.5,
                y + h - 2. * f.scale,
                mark,
                2. * f.scale,
                f.scale,
                0.,
                th.accent,
                [0.; 4],
                0.,
                0.,
            );
        }
    }
}

fn alerts(
    f: &mut UiFrame<'_>,
    state: &ControlState,
    [x, y, w, h]: [f32; 4],
    s: f32,
    lang: UiLanguage,
) {
    let footer = (32. * s).min(h);
    if footer < 24. * f.scale {
        return;
    }
    let line = 19. * s;
    let gap = 8. * s;
    let row = line * 2. + gap;
    let notes = &state.snapshot.notifications;
    let visible = notes.len().min(3).min(((h - footer) / row) as usize);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    for (i, note) in notes.iter().take(visible).enumerate() {
        let action = ClickAction::SidebarNotification(state.notification_key(i));
        let top = y + i as f32 * row;
        f.menu_highlight([x, top, w, row], action, false, false, 1.);
        f.hitbox_px(x, top, w, row, action);
        let age = relative_time(now, note.timestamp_unix, lang);
        let time_w = if age.is_empty() || w < 130. * s {
            0.
        } else {
            54. * s
        };
        let app = if note.sender().is_empty() {
            lang.pick("알림", "Alert")
        } else {
            note.sender()
        };
        let pad = gap.min(w * 0.06);
        let text_x = x + pad;
        let text_w = w - pad * 2.;
        let top = top + gap * 0.5;
        aligned_label(
            f,
            [text_x, top, text_w - time_w, line],
            app,
            11. * s,
            false,
            TextAlign::Left,
        );
        if time_w > 0. {
            label(
                f,
                [text_x + text_w - time_w, top, time_w, line],
                &age,
                10. * s,
                false,
            );
        }
        aligned_label(
            f,
            [text_x, top + line, text_w, line],
            note.summary.trim(),
            12. * s,
            true,
            TextAlign::Left,
        );
    }
    let top = y + visible as f32 * row;
    let title = if w < 90. * s {
        lang.pick("전체", "All")
    } else {
        lang.pick("모두 보기  ›", "View all  ›")
    };
    f.menu_highlight([x, top, w, footer], SidebarAlerts, false, false, 1.);
    f.hitbox_px(x, top, w, footer, SidebarAlerts);
    label(f, [x, top, w, footer], title, 12. * s, false);
}

fn calendar(
    f: &mut UiFrame<'_>,
    calendar: &Calendar,
    [x, y, w, h]: [f32; 4],
    s: f32,
    lang: UiLanguage,
) {
    let Some(month) = calendar.view() else { return };
    let nav_h = 28. * s;
    // At 80px the usual side insets leave only 10.3px per day. Use the
    // full rail (except its divider) to fit two 10px tabular digits.
    let grid_w = (w + 2. * x - f.scale).min(w.max(7. * 14. * f.scale));
    let grid_x = x + (w - grid_w) * 0.5;
    let cell = grid_w / 7.;
    let row = ((h - nav_h) / 7.).min(22. * s).min(cell.max(14. * f.scale));
    if row < 9. * f.scale {
        return;
    }
    let button = nav_h.min(w / 3.);
    let metrics = neuzot_ui::shell::ShellMetrics::new(f.scale, s / f.scale, f.theme.is_light > 0.5);
    for (left, icon, nav) in [
        (x, "chevron-left", Navigation::Previous),
        (x + w - button, "chevron-right", Navigation::Next),
    ] {
        f.ghost_icon_button(
            &metrics,
            [left, y, button, nav_h],
            icon,
            f.theme.text_secondary,
            ClickAction::Calendar(nav),
        );
    }
    let action = ClickAction::Calendar(Navigation::Today);
    let mid = x + button;
    let width = w - 2. * button;
    f.menu_highlight([mid, y, width, nav_h], action, false, false, 1.);
    f.hitbox_px(mid, y, width, nav_h, action);
    if width >= 74. * s {
        label(f, [mid, y, width, nav_h], &month.label(lang), 11. * s, true);
    } else if width >= 52. * s {
        label(
            f,
            [mid, y, width, nav_h],
            &format!("{}.{:02}", month.year, month.number),
            11. * s,
            true,
        );
    } else {
        let half = nav_h * 0.5;
        place_text(
            f,
            [mid, y, width, half],
            month.year.to_string(),
            10. * s,
            false,
            TextAlign::Center,
        );
        label(
            f,
            [mid, y + half, width, half],
            &format!("{:02}", month.number),
            11. * s,
            true,
        );
    }

    let weekdays = match lang {
        UiLanguage::Ko => ["일", "월", "화", "수", "목", "금", "토"],
        UiLanguage::En => ["S", "M", "T", "W", "T", "F", "S"],
    };
    let grid_y = y + nav_h;
    let size = (12. * s)
        .min((cell * 0.74).max(10. * f.scale))
        .min(row * 0.72);
    for (i, day) in weekdays.iter().enumerate() {
        label(
            f,
            [grid_x + i as f32 * cell, grid_y, cell, row],
            day,
            size.min(10. * s),
            false,
        );
    }
    let first = month.first_column();
    for day in 1..=month.days() {
        let pos = first + day - 1;
        let left = grid_x + (pos % 7) as f32 * cell;
        let top = grid_y + (1 + pos / 7) as f32 * row;
        let today = calendar.today() == Some((month, day));
        if today {
            let d = row.min(cell);
            let mut tint = f.theme.accent;
            tint[3] = 0.26;
            f.surface(
                left + (cell - d) * 0.5,
                top + (row - d) * 0.5,
                d,
                d,
                d * 0.5,
                0.,
                tint,
                [0.; 4],
                0.,
                0.,
            );
        }
        // Noto Sans CJK KR digits advance 0.555em (0.590em in bold).
        let text_w = cell.max(1.2 * size);
        place_text(
            f,
            [left + (cell - text_w) * 0.5, top, text_w, row],
            day.to_string(),
            size,
            today,
            TextAlign::Center,
        );
    }
}

fn relative_time(now: u64, timestamp: u64, lang: UiLanguage) -> String {
    if timestamp == 0 {
        return String::new();
    }
    let minutes = now.saturating_sub(timestamp) / 60;
    match minutes {
        0 => lang.pick("방금", "Now").into(),
        1..=59 => format!("{minutes}{}", lang.pick("분 전", "m ago")),
        60..=1439 => format!("{}{}", minutes / 60, lang.pick("시간 전", "h ago")),
        _ => format!("{}{}", minutes / 1440, lang.pick("일 전", "d ago")),
    }
}
