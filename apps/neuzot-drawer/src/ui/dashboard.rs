//! Sidebar shortcuts lead to recent tasks and the separate statistics dashboard.
mod activity;
mod git_files;
use crate::state::git_files::Action as GitAction;
mod metrics;
mod panel;
mod plots;
use crate::{
    renderer::IconItem,
    services::agent_metrics::{ASTRA, AgyUsage, Metric, NEON, Report, pigment},
    state::control_state::{ControlState, DashboardPage as Page},
};
pub(crate) use activity::task_label;
pub(crate) use metrics::{accessible, page_title, period};

pub(super) fn draw_page(
    f: &mut UiFrame<'_>,
    areas_px: &mut Areas,
    control: &ControlState,
    lang: UiLanguage,
    rect: [f32; 4],
    ui: f32,
    measurer: &mut dyn super::TextMeasurer,
) {
    if control.git.is_some() {
        return git_files::draw(f, control, lang, rect, ui, measurer);
    }
    match control.dashboard_page {
        Page::Activity => activity::draw(f, control, lang, rect, ui, measurer),
        Page::Status => draw_status(f, areas_px, control, lang, rect, ui, |text, width, size| {
            let span = crate::renderer::TextSpan {
                text: text.into(),
                bold: true,
                italic: false,
                mono: false,
                color: None,
            };
            measurer.measure_rich_text_height(&[span], width, size, 1.25) <= size * 1.25 + 0.1
        }),
        _ => panel::draw(f, control, lang, rect, ui),
    }
}

fn current(control: &ControlState) -> Option<&Report> {
    control
        .report
        .as_deref()
        .filter(|r| r.query.week == control.dashboard_week)
}
use super::{
    ClickAction, TextAlign, UiFrame,
    layout::{Area, Areas},
    workspace::{aligned_label, button},
};
use crate::{
    config::UiLanguage,
    services::sidebar_status::{Repository, Status, Tracking},
};

fn age(minutes: u64, lang: UiLanguage) -> String {
    match minutes {
        0 => lang.pick("방금", "now").to_owned(),
        1..60 => format!("{minutes}{}", lang.pick("분 전", "m ago")),
        60..1440 => format!("{}{}", minutes / 60, lang.pick("시간 전", "h ago")),
        _ => format!("{}{}", minutes / 1440, lang.pick("일 전", "d ago")),
    }
}

fn git_totals(repos: &[Repository]) -> (Option<usize>, Tracking) {
    let changes = repos
        .iter()
        .try_fold(0usize, |n, r| n.checked_add(r.changes?));
    let mut tracking = Tracking::Unset;
    for repo in repos {
        tracking = match (tracking, repo.tracking) {
            (Tracking::Unset, other) | (other, Tracking::Unset) => other,
            (Tracking::Tracked { ahead, behind }, Tracking::Tracked { ahead: a, behind: b }) => {
                let (Some(ahead), Some(behind)) = (ahead.checked_add(a), behind.checked_add(b))
                else {
                    return (changes, Tracking::Unknown);
                };
                Tracking::Tracked { ahead, behind }
            }
            _ => Tracking::Unknown,
        };
    }
    (changes, tracking)
}

fn git_status(changes: Option<usize>, tracking: Tracking, lang: UiLanguage, short: bool) -> String {
    let files = match changes {
        Some(0) => lang.pick("변경 없음", "Clean").to_owned(),
        Some(n) if short => format!("{n}{}", lang.pick("개 변경", " changed")),
        Some(n) if lang == UiLanguage::Ko => format!("파일 {n}개 변경"),
        Some(1) => "1 file changed".into(),
        Some(n) => format!("{n} files changed"),
        None => lang.pick("확인 불가", "Unknown").to_owned(),
    };
    match tracking {
        Tracking::Tracked { ahead, behind } => format!("{files} · ↑{ahead} ↓{behind}"),
        Tracking::Unset => format!("{files} · {}", lang.pick("업스트림 없음", "No upstream")),
        Tracking::Unknown if changes.is_none() => files,
        Tracking::Unknown => format!("{files} · ↑? ↓?"),
    }
}

fn git_thumbnail(repos: &[Repository]) -> String {
    if repos.is_empty() {
        return "Git —".into();
    }
    let (changes, tracking) = git_totals(repos);
    let files = changes.map_or_else(|| "?".into(), |n| n.to_string());
    match tracking {
        Tracking::Tracked { ahead, behind } => format!("Git Δ{files} ↑{ahead}↓{behind}"),
        Tracking::Unset => format!("Git Δ{files} ↑—↓—"),
        Tracking::Unknown => format!("Git Δ{files} ↑?↓?"),
    }
}

fn git_units(text: &str) -> f32 {
    text.chars().map(|c| if c.is_ascii() { 2 } else { 3 }).sum::<u32>() as f32
}

fn git_font_size(text: &str, width: f32, size: f32) -> f32 {
    // Use the same character budget as aligned_label, keeping the trailing counts visible.
    size.min(3. * width / (git_units(text) + 0.1))
}

fn git_target(
    f: &mut UiFrame<'_>, [x, y, w, h]: [f32; 4], repo: Option<usize>, incoming: bool,
) {
    let action = ClickAction::Git(GitAction::Open(repo, incoming));
    f.menu_highlight([x, y, w, h], action, false, false, 1.);
    f.hitbox_px(x, y, w, h, action);
}

pub(super) fn thumbnail(
    f: &mut UiFrame<'_>,
    areas_px: &mut Areas,
    data: &Status,
    lang: UiLanguage,
    [x, y, w, h]: [f32; 4],
    s: f32,
) {
    let action = ClickAction::OpenDashboard;
    let wide = w >= 100. * s;
    let target = if wide { 48. * s } else { w };
    let left = if wide { w - target } else { w };
    let activity_h = (24. * s).min(if wide { h } else { h - 27. * s });
    let activity = ClickAction::OpenActivity;
    f.menu_highlight([x, y, left, activity_h], activity, false, false, 1.);
    f.hitbox_px(x, y, left, activity_h, activity);
    let inset = if wide { 0. } else { (h + activity_h) * 0.5 };
    let detail = lang.pick("상세", "Details");
    let mut border = f.theme.hairline_border;
    border[3] *= 0.7;
    f.surface(x, y, w, f.scale, 0., 0., border, [0.; 4], 0., 0.);
    button(
        f,
        [x + w - target, y + inset, target, h - inset],
        if wide { detail } else { "" },
        action,
        11. * s,
        false,
    );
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
    let mut git = git_thumbnail(&data.git);
    if git_font_size(&git, left, 10. * s) < 9. * s {
        git.retain(|c| c != ' ');
    }
    let git = if git_font_size(&git, left, 10. * s) < 8. * f.scale {
        git.trim_start_matches("Git")
    } else {
        &git
    };
    let git_size = git_font_size(git, left, 10. * s).max(8. * f.scale);
    let align = if wide { TextAlign::Left } else { TextAlign::Center };
    let arrow = if left >= 54. * s { 12. * s } else { 0. };
    aligned_label(f, [x, y, left - arrow, activity_h], &recent, 11. * s, true, align);
    if arrow > 0. {
        f.lucide_icon("chevron-right", f.theme.text_secondary, x + left - arrow,
            y + (activity_h - arrow) * 0.5, arrow);
    }
    let top = y + activity_h;
    let line = (h - activity_h) / if wide { 1. } else { 2. };
    let git_rect = [x, top, left, line];
    areas_px.push((Area::GitSummary, git_rect));
    if let Some(split) = git.find('↓') {
        let (prefix, incoming) = git.split_at(split);
        let width = ((git_units(git) + 0.1) * git_size / 3.).min(left);
        let start = if wide { x } else { x + (left - width) * 0.5 };
        let cut = width * git_units(prefix) / git_units(git);
        let suffix = [start + cut, top, width - cut, line];
        let hit = (left - (start - x) - cut).max(24. * f.scale).min(left * 0.5);
        git_target(f, [x, top, left - hit, line], None, false);
        git_target(f, [x + left - hit, top, hit, line], None, true);
        aligned_label(f, [start, top, cut, line], prefix,
            git_font_size(prefix, cut, git_size), false, TextAlign::Left);
        aligned_label(f, suffix, incoming, git_font_size(incoming, suffix[2], git_size), false, TextAlign::Left);
    } else {
        git_target(f, git_rect, None, false);
        aligned_label(f, git_rect, git, git_size, false, align);
    }
    if !wide {
        aligned_label(f, [x, top + line, w, line], detail, 11. * s, true, align);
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

fn status_rows(control: &ControlState, lang: UiLanguage, short: bool) -> Vec<Row> {
    let data = &control.status;
    let total = if data.git.is_empty() {
        "—".into()
    } else {
        match git_totals(&data.git) {
            (Some(n), Tracking::Tracked { ahead, behind }) if lang == UiLanguage::Ko => {
                format!("미커밋{n} ↑미푸시{ahead} ↓미수신{behind}")
            }
            (Some(n), Tracking::Tracked { ahead, behind }) if !short => {
                format!("Δ{n} files ↑{ahead} ahead ↓{behind} behind")
            }
            (changes, tracking) => git_status(changes, tracking, lang, short),
        }
    };
    let mut rows = vec![heading("Git", total)];
    for repo in &data.git {
        rows.push(row(
            repo.name.as_deref().unwrap_or(lang.pick("홈", "Home")),
            git_status(repo.changes, repo.tracking, lang, short),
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
    let pending = AgyUsage {
        loading: true,
        ..AgyUsage::default()
    };
    let agy = control.report.as_ref().map_or(&pending, |r| &r.agy);
    let missing = if agy.loading { "…" } else { "—" };
    let model = agy.model.as_deref().unwrap_or_else(|| {
        if agy.loading {
            lang.pick("조회 중…", "Loading…")
        } else {
            "—"
        }
    });
    rows.push(heading("AGY", model.into()));
    rows.push(row(
        lang.pick("잔여량", "Remaining"),
        lang.pick("5시간  /  주간", "5h  /  Week").into(),
    ));
    let percent = |n: Option<u8>| n.map_or_else(|| missing.to_owned(), |n| format!("{n}%"));
    for (name, limits) in [("Gemini", &agy.gemini), ("Claude/GPT", &agy.third_party)] {
        rows.push(row(
            name,
            format!(
                "{}  /  {}",
                percent(limits.five_hours),
                percent(limits.weekly)
            ),
        ));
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
    areas_px: &mut Areas,
    control: &ControlState,
    lang: UiLanguage,
    [x, y, w, h]: [f32; 4],
    ui: f32,
    mut fits: impl FnMut(&str, f32, f32) -> bool,
) {
    let scale = f.scale;
    let data = &control.status;
    let mut rows = status_rows(control, lang, w < 300. * scale);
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
    // Reserve each section's divider gap and the existing bottom inset.
    let gaps = rows.iter().filter(|r| r.header).count() as f32 * 0.3 + 0.1;
    let capacity = ((h - head) / (12.5 * scale) - gaps).floor().max(0.) as usize;
    let non_git = rows.len() - data.git.len();
    let visible = capacity.saturating_sub(non_git).min(data.git.len());
    if visible < data.git.len() {
        rows.drain(visible + 1..=data.git.len());
        let more = data.git.len() - visible;
        rows[0].key = format!("Git · +{more}{}", lang.pick("개", " more"));
    }
    let line = ((h - head) / (rows.len() as f32 + gaps)).clamp(12.5 * scale, 45. * unit);
    let size = (13. * unit).min(line * 0.64).max(10. * scale);
    let mut top = y + head;
    for (index, item) in rows.into_iter().enumerate() {
        if item.header {
            top += line * 0.3;
        }
        if top + line > y + h + 0.1 {
            break;
        }
        if item.header {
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
        let pad = 8. * unit;
        let value_size = if index <= visible {
            areas_px.push((Area::GitStatusRow, [x, top, w, line]));
            git_target(f, [x, top, w, line], index.checked_sub(1), false);
            git_font_size(&item.value, w * 0.60 - pad, size).max(8. * scale)
        } else {
            size
        };
        aligned_label(
            f,
            [x + pad, top, w * 0.4 - pad, line],
            &item.key,
            size,
            item.header,
            TextAlign::Left,
        );
        let left = x + w * 0.40;
        let width = w * 0.60 - pad;
        if index <= visible && let Some(split) = item.value.find('↓') {
            let (prefix, incoming) = item.value.split_at(split);
            let cut = (git_units(prefix) * value_size / 3.)
                .min(width * git_units(prefix) / git_units(&item.value));
            let area = [left + cut, top, width - cut + pad, line];
            git_target(f, area, index.checked_sub(1), true);
            aligned_label(f, [left, top, cut, line], prefix.trim_end(),
                git_font_size(prefix.trim_end(), cut, value_size), true, TextAlign::Left);
            aligned_label(f, area, incoming, git_font_size(incoming, area[2], value_size), true, TextAlign::Left);
        } else {
            aligned_label(f, [left, top, width, line], &item.value, value_size, true, TextAlign::Left);
        }
        // Check the bold heading against the actual glyphs. Narrow model IDs
        // can fit in full even when the character budget would abbreviate them.
        if item.header && index > visible {
            let label = f.texts.last_mut().unwrap();
            if fits(&item.value, label.width, label.font_size) {
                label.text = item.value;
            } else {
                while label.text != "…" && !fits(&label.text, label.width, label.font_size) {
                    if label.text.ends_with('…') {
                        label.text.pop();
                    }
                    label.text.pop();
                    label.text.push('…');
                }
            }
        }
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

    #[test]
    fn overview_pairs_astra_with_gpt_and_neon_with_agy() {
        use crate::theme::{Theme, ThemeMode};
        let theme = Theme::from_mode(ThemeMode::Dark);
        let control = ControlState::new();
        for (lang, astra, neon) in [
            (UiLanguage::Ko, "아스트라 · GPT", "네온 · AGY"),
            (UiLanguage::En, "Astra · GPT", "Neon · AGY"),
        ] {
            let mut frame = UiFrame::new(1., &theme, None);
            panel::draw(&mut frame, &control, lang, [0., 0., 800., 730.], 1.);
            for name in [astra, neon] {
                assert!(frame.texts.iter().any(|t| t.text == name), "{name}");
            }
        }
    }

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
                    panel::draw(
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
                panel::draw(&mut f, &control, UiLanguage::Ko, [0., 0., 800., 730.], 1.);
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
        let mut control = ControlState::new();
        control.dashboard_page = Page::Status;
        let mut report = crate::services::agent_metrics::sample_report();
        report.agy.model = Some("W".repeat(48));
        report.agy.gemini.five_hours = Some(100);
        report.agy.gemini.weekly = Some(63);
        report.agy.third_party.five_hours = Some(0);
        control.report = Some(Box::new(report));
        let status = &mut control.status;
        status.codex.context = Some((25000, 100000));
        status.codex.limits.push((300, 80, 999));
        status.activity.push(("Codex", 3));
        status.git.push(Repository {
            name: None,
            changes: Some(2),
            tracking: Tracking::Tracked { ahead: 3, behind: 1 },
            ..Repository::default()
        });
        for i in 0..5 {
            status.git.push(Repository {
                name: Some(format!("project-{i}-{}", "긴이름".repeat(10))),
                changes: Some(0),
                tracking: Tracking::Unset,
                ..Repository::default()
            });
        }
        for lang in [UiLanguage::Ko, UiLanguage::En] {
            for scale in [1., 2.] {
                let mut f = UiFrame::new(scale, &theme, None);
                let mut areas = Areas::new();
                thumbnail(
                    &mut f,
                    &mut areas,
                    &control.status,
                    lang,
                    [0., 0., 72. * scale, 40. * scale],
                    scale,
                );
                assert!(f.texts.iter().any(|t| t.text.contains("Codex")));
                assert!(f.texts.windows(2).any(|pair| pair[0].text == "GitΔ2↑3" && pair[1].text == "↓1"));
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
                    &mut areas,
                    &control,
                    lang,
                    [0., 40. * scale, 240. * scale, 320. * scale],
                    1.,
                    |text, width, size| text.chars().count() as f32 * size <= width,
                );
                assert_eq!(areas.iter().filter(|(a, _)| matches!(a, Area::GitStatusRow)).count(), 7);
                assert!(f.texts.iter().any(|t| t.text == lang.pick("홈", "Home")));
                assert!(f.texts.iter().any(|t| t.text.starts_with("project-4") && t.text.ends_with('…')));
                assert!(f.texts.iter().any(|t| t.text.ends_with(lang.pick("업스트림 없음", "No upstream"))));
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
                assert!(f.texts.iter().any(|t| t.text == "AGY"));
                assert!(f.texts.iter().any(|t| t.text == lang.pick("5시간  /  주간", "5h  /  Week")));
                assert!(f.texts.iter().any(|t| t.text == "100%  /  63%"));
                assert!(f.texts.iter().any(|t| t.text == "Claude/GPT"));
                assert!(f.texts.iter().any(|t| t.text == "0%  /  —"));
                let model = f.texts.iter().find(|t| t.text.starts_with("WW")).unwrap();
                assert!(model.text.ends_with('…'));
                assert!(model.text.chars().count() as f32 * model.font_size <= model.width);
                let full = accessible(&control, lang);
                assert!(full.iter().any(|r| r.key == "AGY" && r.value == "W".repeat(48)));
                assert!(full.iter().any(|r| r.key == "Gemini" && r.value == "100%  /  63%"));
                assert!(f.texts.iter().any(|t| t.text == lang.pick("최근 활동", "Activity")));
                assert!(f.texts.iter().all(|t| t.top + t.height <= 360. * scale + 0.1));
                assert!(
                    f.texts
                        .iter()
                        .all(|t| t.left >= 0. && t.left + t.width <= 240. * scale + 0.1)
                );
            }
        }
    }

    #[test]
    fn git_rows_keep_local_changes_and_upstream_counts_independent() {
        for lang in [UiLanguage::Ko, UiLanguage::En] {
            let mut control = ControlState::new();
            assert_eq!(status_rows(&control, lang, false)[0].value, "—");
            control.status.git = vec![
                Repository {
                    name: None,
                    changes: Some(2),
                    tracking: Tracking::Tracked { ahead: 3, behind: 0 },
                    ..Repository::default()
                },
                Repository {
                    name: Some("offline".into()),
                    changes: Some(4),
                    tracking: Tracking::Unset,
                    ..Repository::default()
                },
                Repository {
                    name: Some("同步".into()),
                    changes: Some(0),
                    tracking: Tracking::Tracked { ahead: 0, behind: 1 },
                    ..Repository::default()
                },
            ];
            let data = status_rows(&control, lang, false);
            assert_eq!(data[0].value, lang.pick("미커밋6 ↑미푸시3 ↓미수신1", "Δ6 files ↑3 ahead ↓1 behind"));
            assert_eq!(data[1].key, lang.pick("홈", "Home"));
            assert_eq!(data[2].key, "offline");
            assert_eq!(
                data[2].value,
                lang.pick("파일 4개 변경 · 업스트림 없음", "4 files changed · No upstream")
            );
            assert_eq!(data[3].key, "同步");
            assert_eq!(data[3].value, lang.pick("변경 없음 · ↑0 ↓1", "Clean · ↑0 ↓1"));
            assert!(!data.iter().any(|row| row.percent.is_some()));
            control.status.git[2].tracking = Tracking::Unknown;
            assert!(status_rows(&control, lang, false)[3].value.ends_with("↑? ↓?"));
            control.status.git[2].changes = None;
            assert_eq!(status_rows(&control, lang, false)[3].value, lang.pick("확인 불가", "Unknown"));
        }
    }

    #[test]
    fn many_projects_leave_space_for_limits_and_activity() {
        use crate::theme::{Theme, ThemeMode};
        let theme = Theme::from_mode(ThemeMode::Light);
        let mut control = ControlState::new();
        control.status = Status {
            git: (0..100)
                .map(|i| Repository {
                    name: Some(format!("repo-{i}")),
                    changes: Some(1),
                    tracking: Tracking::Tracked { ahead: 1, behind: 0 },
                    ..Repository::default()
                })
                .collect(),
            activity: vec![("Recent", 1)],
            ..Status::default()
        };
        let mut frame = UiFrame::new(1., &theme, None);
        draw_status(
            &mut frame,
            &mut Areas::new(),
            &control,
            UiLanguage::En,
            [0., 0., 320., 320.],
            1.,
            |_, _, _| true,
        );
        assert!(frame.texts.iter().any(|t| t.text.contains("↑100 ahead")));
        assert!(frame.texts.iter().any(|t| t.text == "↓0 behind"));
        assert!(frame.texts.iter().any(|t| t.text.contains("more")));
        assert!(frame.texts.iter().any(|t| t.text == "Week left"));
        assert!(frame.texts.iter().any(|t| t.text == "Loading…"));
        assert!(frame.texts.iter().any(|t| t.text == "…  /  …"));
        assert!(frame.texts.iter().any(|t| t.text == "Claude/GPT"));
        assert!(frame.texts.iter().any(|t| t.text == "Recent"));
        assert!(frame.texts.iter().all(|t| t.top + t.height <= 320.1));
    }
}
