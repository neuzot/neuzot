//! Keep the alerts header stationary across playback changes.
use super::{ClickAction, ControlState, UiFrame, label};
use super::{TextAlign, aligned_label};
use crate::config::UiLanguage;
use ClickAction::{ControlMediaNext, ControlMediaPlayPause, ControlMediaPrev, SidebarAlerts};

pub(super) fn draw(
    f: &mut UiFrame<'_>,
    control_state: &ControlState,
    [x, y, w, h]: [f32; 4],
    s: f32,
    lang: crate::config::UiLanguage,
) {
    let snapshot = &control_state.snapshot;
    let th = f.theme;
    let line = 19. * s;
    let control = 32. * s;
    let gap = 8. * s;
    if h < control || w < control {
        return;
    }
    let h = if h >= 2. * control + 48. * s {
        super::super::dashboard::thumbnail(f, &control_state.status, lang, [x, y + h - 40. * s, w, 40. * s], s);
        h - 48. * s
    } else { h };
    let mut at = y;
    let bottom = y + h;
    let media_room = (h - control - gap).min(2. * line + control);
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
    let count = snapshot.notifications.len();
    let wide = w >= 136. * s;
    let row = line * 2. + gap;
    // Leave room for the footer, and only show complete previews.
    let visible = if wide {
        count
            .min(3)
            .min(((bottom - at - 2. * control) / row) as usize)
    } else {
        0
    };
    let height = if visible > 0 {
        visible as f32 * row + 2. * control
    } else {
        control
    };
    let mut tint = th.accent;
    tint[3] = 0.06 * f.hover_factor(SidebarAlerts, false);
    f.surface(x, at, w, height, 9. * s, 0., tint, [0.; 4], 0., 0.);
    f.hitbox_px(x, at, w, height, SidebarAlerts);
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
    let icon = 15. * s;
    let left = if wide {
        x + gap
    } else if count == 0 {
        x + (w - icon) * 0.5
    } else {
        x + (w - 47. * s) * 0.5
    };
    f.lucide_icon(
        "bell",
        th.text_secondary,
        left,
        at + (control - icon) * 0.5,
        icon,
    );
    let mut tx = left + icon + gap;
    if wide {
        let cw = match lang {
            UiLanguage::Ko => 28.,
            UiLanguage::En => 48.,
        } * s;
        aligned_label(
            f,
            [tx, at, cw, control],
            lang.pick("알림", "Alerts"),
            12. * s,
            true,
            TextAlign::Left,
        );
        tx += cw;
        label(
            f,
            [x + w - control, at, control, control],
            "›",
            16. * s,
            false,
        );
    }
    if count == 0 {
        return;
    }
    let number = if count >= 20 {
        "20+".to_owned()
    } else {
        count.to_string()
    };
    label(f, [tx, at, 24. * s, control], &number, 12. * s, true);
    if visible == 0 {
        return;
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    for (i, note) in snapshot.notifications.iter().take(visible).enumerate() {
        let top = at + control + i as f32 * row + gap * 0.5;
        let age = relative_time(now, note.timestamp_unix, lang);
        let time_w = if age.is_empty() { 0. } else { 52. * s };
        let app = if note.app_name.trim().is_empty() {
            lang.pick("알림", "Alert")
        } else {
            note.app_name.trim()
        };
        let text_x = x + gap;
        let text_w = w - gap * 2.;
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
    label(
        f,
        [x, at + height - control, w, control],
        lang.pick("모두 보기  ›", "View all  ›"),
        12. * s,
        false,
    );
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
