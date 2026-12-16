//! The compact rail shows one recent event and outgoing commits. Full data lives in AI.
mod metrics;
mod panel;
mod plots;
use crate::{
    renderer::IconItem,
    services::agent_metrics::{ASTRA, Metric, NEON, Report, pigment},
    state::control_state::{ControlState, DashboardPage as Page},
};
pub(crate) use metrics::{accessible, page_title, period};
pub(super) use panel::draw;

fn current(control: &ControlState) -> Option<&Report> {
    control
        .report
        .as_deref()
        .filter(|r| r.query.week == control.dashboard_week)
}
use super::{
    ClickAction, TextAlign, UiFrame,
    workspace::{aligned_label, button},
};
use crate::{
    config::UiLanguage,
    services::sidebar_status::{Branch, Status},
};

fn age(minutes: u64, lang: UiLanguage) -> String {
    match minutes {
        0 => lang.pick("방금", "now").to_owned(),
        1..60 => format!("{minutes}{}", lang.pick("분 전", "m ago")),
        60..1440 => format!("{}{}", minutes / 60, lang.pick("시간 전", "h ago")),
        _ => format!("{}{}", minutes / 1440, lang.pick("일 전", "d ago")),
    }
}

pub(super) fn thumbnail(
    f: &mut UiFrame<'_>,
    data: &Status,
    lang: UiLanguage,
    [x, y, w, h]: [f32; 4],
    s: f32,
) {
    let action = ClickAction::OpenDashboard;
    let wide = w >= 100. * s;
    let target = if wide { 48. * s } else { w };
    let detail = lang.pick("상세", "Details");
    let mut border = f.theme.hairline_border;
    border[3] *= 0.7;
    f.surface(x, y, w, f.scale, 0., 0., border, [0.; 4], 0., 0.);
    button(
        f,
        [x + w - target, y, target, h],
        if wide { detail } else { "" },
        action,
        11. * s,
        false,
    );
    let left = if wide { w - target } else { w };
    let recent = data
        .activity
        .first()
        .map(|(name, minutes)| {
            if left < 96. * s {
                name.to_string()
            } else {
                format!("{name} · {}", age(*minutes, lang))
            }
        })
        .unwrap_or_else(|| lang.pick("기록 없음", "No events").to_owned());
    let outgoing = data
        .git
        .and_then(|g| g.home?.ahead?.checked_add(g.neuzot?.ahead?))
        .map_or_else(|| "Git  —".to_string(), |n| format!("Git  ↑{n}"));
    if !wide {
        for (i, text) in [recent.as_str(), outgoing.as_str(), detail]
            .iter()
            .enumerate()
        {
            let line = h / 3.;
            aligned_label(
                f,
                [x, y + i as f32 * line, w, line],
                text,
                if i == 2 { 11. * s } else { 10. * s },
                i == 2,
                TextAlign::Center,
            );
        }
        return;
    }
    for (i, text) in [recent, outgoing].iter().enumerate() {
        aligned_label(
            f,
            [x, y + 3. * s + i as f32 * 17. * s, left, 17. * s],
            text,
            10. * s,
            i == 0,
            TextAlign::Left,
        );
    }
}

pub(crate) struct Row {
    pub key: String,
    pub value: String,
    header: bool,
    percent: Option<u8>,
}

fn row(name: &str, value: String) -> Row {
    Row {
        key: name.into(),
        value,
        header: false,
        percent: None,
    }
}
fn heading(name: &str, value: String) -> Row {
    Row {
        header: true,
        ..row(name, value)
    }
}

pub(crate) fn rows(data: &Status, lang: UiLanguage) -> Vec<Row> {
    let mut rows = vec![heading(
        "Git",
        data.git.map_or_else(
            || "—".into(),
            |g| format!("{} {}", g.all, lang.pick("커밋", "commits")),
        ),
    )];
    for (label, branch) in [
        (lang.pick("홈", "Home"), data.git.and_then(|g| g.home)),
        ("Neuzot", data.git.and_then(|g| g.neuzot)),
    ] {
        rows.push(row(
            label,
            branch.map_or_else(
                || "—".into(),
                |Branch { total, ahead }| {
                    let n = ahead.map_or_else(|| "—".into(), |n| n.to_string());
                    format!("{total} · ↑{n} {}", lang.pick("미푸시", "unpushed"))
                },
            ),
        ));
    }
    let c = &data.codex;
    rows.push(heading(
        "Codex",
        c.model.clone().unwrap_or_else(|| "—".into()),
    ));
    if let Some((used, cap)) = c.context {
        let percent = (used as f64 / cap as f64 * 100.).round().clamp(0., 100.) as u8;
        rows.push(Row {
            percent: Some(percent),
            ..row(
                lang.pick("컨텍스트 사용", "Context used"),
                format!(
                    "{percent}% · {:.1}k / {:.1}k",
                    used as f64 / 1000.,
                    cap as f64 / 1000.
                ),
            )
        });
    } else {
        rows.push(row(lang.pick("컨텍스트 사용", "Context used"), "—".into()));
    }
    for minutes in [300, 10080] {
        let key = if minutes == 300 {
            lang.pick("5시간 잔여", "5h left")
        } else {
            lang.pick("주간 잔여", "Week left")
        };
        let Some(&(_, left, _)) = c.limits.iter().find(|v| v.0 == minutes) else {
            rows.push(row(key, "—".into()));
            continue;
        };
        rows.push(Row {
            percent: Some(left),
            ..row(key, format!("{left}%"))
        });
    }
    rows.push(heading(
        lang.pick("최근 활동", "Activity"),
        lang.pick("마지막 기록", "Last record").into(),
    ));
    for &(name, minutes) in &data.activity {
        rows.push(row(name, age(minutes, lang)));
    }
    if data.activity.is_empty() {
        rows.push(row(lang.pick("기록 없음", "No records"), "—".into()));
    }
    rows
}

fn draw_status(
    f: &mut UiFrame<'_>,
    data: &Status,
    lang: UiLanguage,
    [x, y, w, h]: [f32; 4],
    ui: f32,
) {
    let rows = rows(data, lang);
    let scale = f.scale;
    let unit = (scale * ui).min(w / 310.).max(scale * 0.85);
    let head = (38. * unit).min(h * 0.16);
    let back = (76. * unit).min(w * 0.32);
    button(
        f,
        [x, y, back, head],
        lang.pick("‹ 돌아가기", "‹ Back"),
        ClickAction::CloseDashboard,
        12. * unit,
        false,
    );
    aligned_label(
        f,
        [x + back, y, w - 2. * back, head],
        page_title(Page::Status, lang),
        13. * unit,
        true,
        TextAlign::Center,
    );
    button(
        f,
        [x + w - back, y, back, head],
        page_title(Page::Overview, lang),
        ClickAction::DashboardPage(Page::Overview),
        12. * unit,
        false,
    );
    let line = ((h - head) / (rows.len() as f32 + 0.9)).min(45. * unit);
    let size = (13. * unit).min(line * 0.64).max(10. * scale);
    let mut top = y + head;
    for item in rows {
        if item.header {
            top += line * 0.3;
            f.surface(
                x,
                top,
                w,
                scale,
                0.,
                0.,
                f.theme.hairline_border,
                [0.; 4],
                0.,
                0.,
            );
        }
        if top + line > y + h + 0.1 || line < size * 1.25 {
            break;
        }
        let pad = 8. * unit;
        aligned_label(
            f,
            [x + pad, top, w * 0.4 - pad, line],
            &item.key,
            size,
            item.header,
            TextAlign::Left,
        );
        aligned_label(
            f,
            [x + w * 0.40, top, w * 0.60 - pad, line],
            &item.value,
            size,
            true,
            TextAlign::Left,
        );
        if let Some(p) = item.percent {
            let width = w * 0.60 - pad;
            for (len, color) in [
                (width, f.theme.hairline_border),
                (width * p as f32 / 100., f.theme.accent),
            ] {
                if len > 0. {
                    f.surface(
                        x + w * 0.4,
                        top + line - 2. * scale,
                        len,
                        2. * scale,
                        scale,
                        0.,
                        color,
                        [0.; 4],
                        0.,
                        0.,
                    );
                }
            }
        }
        top += line;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::sidebar_status::Git;

    #[test]
    fn overview_and_every_detail_have_localized_controls_actual_values_and_fitted_bounds() {
        use crate::renderer::IconSource;
        use crate::theme::{Theme, ThemeMode};
        let mut control = ControlState::new();
        control.report = Some(Box::new(crate::services::agent_metrics::sample_report()));
        for (lang, mode) in [
            (UiLanguage::Ko, ThemeMode::Dark),
            (UiLanguage::En, ThemeMode::Light),
        ] {
            let theme = Theme::from_mode(mode);
            for (w, h, scale, ui) in [
                (240., 320., 1., 1.),
                (324., 640., 2., 1.1),
                (1012., 1850., 1., 1.8),
            ] {
                for page in std::iter::once(Page::Overview).chain(Metric::ALL.map(Page::Chart)) {
                    control.dashboard_page = page;
                    let mut frame = UiFrame::new(scale, &theme, None);
                    draw(
                        &mut frame,
                        &control,
                        lang,
                        [0., 0., w * scale, h * scale],
                        ui,
                    );
                    assert!(frame.hitboxes.iter().all(|b| b.x >= 0.
                        && b.x + b.w <= w + 0.1
                        && b.y >= 0.
                        && b.y + b.h <= h + 0.1));
                    assert!(frame.texts.iter().all(|t| t.left >= 0.
                        && t.left + t.width <= w * scale + 0.1
                        && t.top >= 0.
                        && t.top + t.height <= h * scale + 0.1));
                    for metric in Metric::ALL {
                        assert!(frame.hitboxes.iter().any(
                            |hit| hit.action == ClickAction::DashboardPage(Page::Chart(metric))
                        ));
                        assert!(neuzot_ui::lucide::svg_source(panel::icon(metric)).is_some());
                    }
                    let values = accessible(&control, lang);
                    assert!(
                        values
                            .iter()
                            .any(|v| v.key == lang.pick("토큰 사용량", "Tokens")
                                && v.value.starts_with("260"))
                    );
                    assert!(values.iter().any(|v| v.value.contains("$5.00")));
                    let textures = frame
                        .icons
                        .iter()
                        .filter(|icon| matches!(icon.source, IconSource::Raster(_)))
                        .map(|icon| &icon.source)
                        .collect::<std::collections::HashSet<_>>()
                        .len();
                    assert_eq!(textures, if page == Page::Overview { 8 } else { 3 });
                }
            }
        }
    }

    #[test]
    fn details_use_shell_chrome_without_recoloring_metric_series() {
        use crate::theme::{Theme, ThemeMode, srgb_hex_to_linear};
        let mut control = ControlState::new();
        control.dashboard_page = Page::Chart(Metric::Tokens);
        control.report = Some(Box::new(crate::services::agent_metrics::sample_report()));
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let mut theme = Theme::from_mode(mode);
            for custom in [false, true] {
                if custom {
                    theme.accent = srgb_hex_to_linear(0xE0, 0x4B, 0x20, 0.72);
                    theme.bg_elevated = srgb_hex_to_linear(0x57, 0x46, 0x4B, 0.85);
                    theme.bg_surface_high = srgb_hex_to_linear(0x6D, 0x57, 0x63, 0.92);
                }
                let mut f = UiFrame::new(1., &theme, None);
                let series = [panel::tint(&f, ASTRA, 0.96), panel::tint(&f, NEON, 0.96)];
                draw(&mut f, &control, UiLanguage::Ko, [0., 0., 800., 730.], 1.);
                let has_fill = |color| f.capsules.iter().any(|c| c.bg_color == color);
                assert!(has_fill(theme.bg_elevated));
                assert!(has_fill(theme.bg_surface_high));
                assert!(has_fill(theme.accent));
                assert!(series.into_iter().all(has_fill));
                assert!(f.hitboxes.iter().any(|hit| hit.action
                    == ClickAction::DashboardPage(Page::Chart(Metric::Tokens))));
            }
        }
    }

    #[test]
    fn narrow_dashboard_keeps_actions_and_localized_metrics() {
        use crate::theme::{Theme, ThemeMode};
        let theme = Theme::from_mode(ThemeMode::Dark);
        let mut status = Status::default();
        status.codex.context = Some((25000, 100000));
        status.codex.limits.push((300, 80, 999));
        status.activity.push(("Codex", 3));
        for lang in [UiLanguage::Ko, UiLanguage::En] {
            for scale in [1., 2.] {
                let mut f = UiFrame::new(scale, &theme, None);
                thumbnail(
                    &mut f,
                    &status,
                    lang,
                    [0., 0., 72. * scale, 40. * scale],
                    scale,
                );
                assert!(f.texts.iter().any(|t| t.text.contains("Codex")));
                assert!(
                    f.texts
                        .iter()
                        .any(|t| t.text.contains(lang.pick("상세", "Details")))
                );
                assert!(
                    f.hitboxes
                        .iter()
                        .any(|h| h.action == ClickAction::OpenDashboard)
                );
                draw_status(
                    &mut f,
                    &status,
                    lang,
                    [0., 40. * scale, 240. * scale, 320. * scale],
                    1.,
                );
                assert!(
                    f.hitboxes
                        .iter()
                        .any(|h| h.action == ClickAction::CloseDashboard)
                );
                assert!(
                    f.texts
                        .iter()
                        .any(|t| t.text == lang.pick("5시간 잔여", "5h left"))
                );
                assert!(f.texts.iter().any(|t| t.text.starts_with("25%")));
                assert!(f.texts.iter().any(|t| t.text == "80%"));
                assert!(
                    f.texts
                        .iter()
                        .all(|t| t.left >= 0. && t.left + t.width <= 240. * scale + 0.1)
                );
            }
        }
    }

    #[test]
    fn dashboard_distinguishes_unknown_from_synced() {
        let status = Status {
            git: Some(Git {
                all: 3,
                home: Some(Branch {
                    total: 1,
                    ahead: None,
                }),
                neuzot: Some(Branch {
                    total: 2,
                    ahead: Some(0),
                }),
            }),
            ..Status::default()
        };
        for lang in [UiLanguage::Ko, UiLanguage::En] {
            let data = rows(&status, lang);
            assert!(data[1].value.contains("↑—"));
            assert!(data[2].value.contains("↑0"));
            assert!(!data.iter().any(|row| row.percent.is_some()));
        }
    }
}
