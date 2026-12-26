//! Quota views only format the observer's snapshot. A deadline is not proof of recovery.
use super::*;
use crate::services::{
    agent_metrics::local_stamp,
    quota::{Command, Snapshot},
};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn quota_label(command: Command, lang: UiLanguage) -> &'static str {
    match command {
        Command::Refresh => lang.pick("새로고침", "Refresh"),
        Command::Alerts(true) => lang.pick("회복 알림 켜기", "Enable recovery alerts"),
        Command::Alerts(false) => lang.pick("회복 알림 끄기", "Disable recovery alerts"),
        Command::Connect => lang.pick("Google 연결", "Connect Google"),
        Command::Disconnect => lang.pick("Google 연결 해제", "Disconnect Google"),
    }
}

fn google_status(value: &str, lang: UiLanguage) -> &str {
    let en = match value {
        "" | "연결 안 됨" => return lang.pick("연결 안 됨", "Not connected"),
        "인증 중" => "Signing in",
        "연결됨" => "Connected",
        "연결됨 · 재시도 대기" => "Connected · retry pending",
        "연결됨 · 다시 연결 필요" => "Connected · reconnect required",
        "OAuth 설정 필요" => "OAuth setup required",
        "인증 실패" => "Sign-in failed",
        "키링 확인 필요" => "Check keyring",
        "연결 실패" => "Connection failed",
        _ => value,
    };
    lang.pick(value, en)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn name(i: usize, lang: UiLanguage) -> String {
    let group = ["Codex", "Gemini", "Claude/GPT"][i / 2];
    let period = if i.is_multiple_of(2) {
        lang.pick("5시간", "5h")
    } else {
        lang.pick("주간", "Weekly")
    };
    format!("{group} {period}")
}

fn duration(seconds: u64, lang: UiLanguage) -> String {
    let minutes = seconds.div_ceil(60);
    let (d, h, m) = (
        lang.pick("일", "d"),
        lang.pick("시간", "h"),
        lang.pick("분", "m"),
    );
    match minutes {
        0..60 => format!("{minutes}{m}"),
        60..1440 => format!("{}{h} {}{m}", minutes / 60, minutes % 60),
        _ => format!("{}{d} {}{h}", minutes / 1440, (minutes % 1440) / 60),
    }
}

fn percent(value: Option<f64>, lang: UiLanguage) -> String {
    match value {
        Some(v) if v > 0. && v < 1. => "<1%".into(),
        Some(v) if v > 99. && v < 100. => ">99%".into(),
        Some(v) => format!("{v:.0}%"),
        None => lang.pick("미확인", "Unknown").into(),
    }
}

fn cost(value: Option<f64>, lang: UiLanguage) -> String {
    match value {
        Some(v) if v > 0. && v < 0.01 => "<US$0.01".into(),
        Some(v) => format!("US${v:.2}"),
        None => lang.pick("미확인", "Unknown").into(),
    }
}

struct Entry {
    label: String,
    time: String,
    cost: String,
}

fn entries(data: &Snapshot, lang: UiLanguage, at: u64) -> impl Iterator<Item = Entry> {
    data.rows.iter().enumerate().map(move |(i, r)| {
        let pending = r.pending || r.reset_at.is_some_and(|t| t <= at);
        let time = match r.reset_at {
            _ if pending => lang.pick("확인 대기", "Pending confirmation").into(),
            Some(t) => format!("{} · {}", local_stamp(t), duration(t - at, lang)),
            None => lang.pick("예정 시각 없음", "No reset time").into(),
        };
        let left = if pending { None } else { r.remaining };
        Entry {
            label: format!("{} · {}", name(i, lang), percent(left, lang)),
            time,
            cost: if i.is_multiple_of(2) {
                "—".into()
            } else {
                cost(if pending { None } else { r.cost_usd }, lang)
            },
        }
    })
}

fn summary_lines(data: &Snapshot, lang: UiLanguage, at: u64, two: bool, wide: bool) -> Vec<String> {
    let mut upcoming = Vec::with_capacity(6);
    let mut pending = 0;
    for (i, r) in data.rows.iter().enumerate() {
        if r.pending || r.reset_at.is_some_and(|t| t <= at) {
            pending += 1;
        } else if let Some(t) = r.reset_at {
            upcoming.push((t, i));
        }
    }
    upcoming.sort_unstable();
    let count = if two && pending == 0 { 2 } else { 1 };
    let mut lines: Vec<_> = upcoming
        .into_iter()
        .take(count)
        .map(|(t, i)| {
            let when = duration(t - at, lang);
            let group = name(i, lang);
            if wide {
                format!("{group} · {} · {when}", local_stamp(t))
            } else {
                format!("{group} · {when}")
            }
        })
        .collect();
    if pending > 0 {
        let waiting = if lang == UiLanguage::Ko {
            format!("확인 대기 {pending}건")
        } else {
            format!("{pending} pending")
        };
        if !two && let Some(line) = lines.first_mut() {
            line.push_str(" · ");
            line.push_str(&waiting);
        } else {
            lines.push(waiting);
        }
    }
    if lines.is_empty() {
        lines.push(lang.pick("예정 시각 없음", "No reset time").into());
    }
    lines
}

pub(crate) fn quota_summary(control: &ControlState, lang: UiLanguage) -> String {
    format!(
        "{} · {}",
        page_title(Page::Limits, lang),
        summary_lines(&control.quotas, lang, now(), true, true).join(" · ")
    )
}

pub(super) fn summary(
    f: &mut UiFrame<'_>,
    control: &ControlState,
    lang: UiLanguage,
    [x, y, w, h]: [f32; 4],
    u: f32,
) -> f32 {
    // Keep each of the three chart rows above the tiny chart threshold when possible.
    let lines = summary_lines(
        &control.quotas,
        lang,
        now(),
        h >= (3. * 89. + 48.) * u,
        w >= 410. * u,
    );
    let height = (if lines.len() == 2 { 48. } else { 30. } * u).min(h * 0.2);
    let action = ClickAction::DashboardPage(Page::Limits);
    f.menu_highlight([x, y, w, height], action, false, false, 1.);
    f.hitbox_px(x, y, w, height, action);
    let pad = 8. * u;
    let key = 52. * u;
    aligned_label(
        f,
        [x + pad, y, key - pad, height],
        page_title(Page::Limits, lang),
        11. * u,
        true,
        TextAlign::Left,
    );
    let line_h = height / lines.len() as f32;
    let width = (w - key - 24. * u).max(1.);
    for (i, text) in lines.iter().enumerate() {
        aligned_label(
            f,
            [x + key, y + i as f32 * line_h, width, line_h],
            text,
            git_font_size(text, width, 11.5 * u),
            i == 0,
            TextAlign::Left,
        );
    }
    f.lucide_icon(
        "chevron-right",
        f.theme.text_secondary,
        x + w - 21. * u,
        y + height * 0.5 - 7. * u,
        14. * u,
    );
    panel::block(
        f,
        [x, y + height - f.scale, w, f.scale],
        f.theme.hairline_border,
    );
    height
}

pub(super) fn accessible(control: &ControlState, lang: UiLanguage) -> Vec<Row> {
    let data = &control.quotas;
    let mut rows = vec![heading(
        page_title(Page::Limits, lang),
        lang.pick(
            "잔여 · 초기화 예정 · 7일 API 추정치",
            "Remaining · reset time · 7d API estimate",
        )
        .into(),
    )];
    rows.extend(
        entries(data, lang, now()).map(|e| row(&e.label, format!("{} · {}", e.time, e.cost))),
    );
    rows.push(row(
        "Google Calendar",
        google_status(&data.google, lang).into(),
    ));
    rows
}

pub(super) fn draw(
    f: &mut UiFrame<'_>,
    control: &ControlState,
    lang: UiLanguage,
    [x, y, w, h]: [f32; 4],
    ui: f32,
) {
    let data = &control.quotas;
    let u = (f.scale * ui).min(w / 292.).min(h / 376.);
    let head = 36. * u;
    let pad = 8. * u;
    let side = 80. * u;
    button(
        f,
        [x, y, side, head],
        lang.pick("‹ 개요", "‹ Overview"),
        ClickAction::DashboardPage(Page::Overview),
        12. * u,
        false,
    );
    aligned_label(
        f,
        [x + side, y, w - 2. * side, head],
        page_title(Page::Limits, lang),
        15. * u,
        true,
        TextAlign::Center,
    );
    button(
        f,
        [x + w - side, y, side, head],
        quota_label(Command::Refresh, lang),
        ClickAction::Quota(Command::Refresh),
        12. * u,
        false,
    );
    let caption = 26. * u;
    let line = ((h - head - caption - 70. * u) / 6.).min(92. * u);
    let left = x + pad;
    let width = w - 2. * pad;
    let split = width * 0.61;
    let right = left + split;
    let amount = width - split;
    let tag = lang.pick("잔여 · 초기화 예정", "Remaining · reset time");
    let estimate = lang.pick("7일 API 추정치", "7d API estimate");
    aligned_label(
        f,
        [left, y + head, split, caption],
        tag,
        11. * u,
        false,
        TextAlign::Left,
    );
    aligned_label(
        f,
        [right, y + head, amount, caption],
        estimate,
        git_font_size(estimate, amount, 11. * u),
        false,
        TextAlign::Center,
    );
    let top = y + head + caption;
    for (i, e) in entries(data, lang, now()).enumerate() {
        let yy = top + i as f32 * line;
        panel::block(f, [x, yy, w, f.scale], f.theme.hairline_border);
        aligned_label(
            f,
            [left, yy, split, line * 0.55],
            &e.label,
            git_font_size(&e.label, split, 13. * u),
            true,
            TextAlign::Left,
        );
        aligned_label(
            f,
            [left, yy + line * 0.49, split, line * 0.46],
            &e.time,
            git_font_size(&e.time, split, 11. * u),
            false,
            TextAlign::Left,
        );
        aligned_label(
            f,
            [right, yy, amount, line],
            &e.cost,
            git_font_size(&e.cost, amount, 13. * u),
            true,
            TextAlign::Center,
        );
    }
    let yy = top + 6. * line;
    panel::block(f, [x, yy, w, f.scale], f.theme.hairline_border);
    let alerts = if data.alerts {
        lang.pick("회복 알림 켬", "Recovery alerts on")
    } else {
        lang.pick("회복 알림 끔", "Recovery alerts off")
    };
    let connected = data.google.starts_with("연결됨") || data.google.starts_with("인증 중");
    let cmd = if connected {
        Command::Disconnect
    } else {
        Command::Connect
    };
    let half = w * 0.5;
    button(
        f,
        [x, yy, half, head],
        alerts,
        ClickAction::Quota(Command::Alerts(!data.alerts)),
        11. * u,
        data.alerts,
    );
    button(
        f,
        [x + half, yy, half, head],
        quota_label(cmd, lang),
        ClickAction::Quota(cmd),
        11. * u,
        false,
    );
    let setup = data.google == "OAuth 설정 필요";
    let status = format!("Google Calendar · {}", google_status(&data.google, lang));
    if setup {
        let path = "~/.config/neuzot/google-calendar-client.json";
        aligned_label(
            f,
            [left, yy + head + 16. * u, width, 16. * u],
            path,
            git_font_size(path, width, 11. * u),
            false,
            TextAlign::Center,
        );
    }
    aligned_label(
        f,
        [
            left,
            yy + head,
            width,
            if setup { 16. * u } else { 28. * u },
        ],
        &status,
        git_font_size(&status, width, 11. * u),
        false,
        TextAlign::Center,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Theme, ThemeMode};

    #[test]
    fn next_reset_and_pending_count_survive_short_overviews() {
        let mut data = Snapshot::default();
        let lang = UiLanguage::Ko;
        assert_eq!(
            summary_lines(&data, lang, 0, true, false),
            ["예정 시각 없음"]
        );
        data.rows[1].reset_at = Some(181);
        data.rows[0].reset_at = Some(121);
        data.rows[3].reset_at = Some(61);
        assert_eq!(
            summary_lines(&data, lang, 1, true, false),
            ["Gemini 주간 · 1분", "Codex 5시간 · 2분"]
        );
        assert_eq!(
            summary_lines(&data, lang, 1, false, false),
            ["Gemini 주간 · 1분"]
        );
        assert_eq!(
            summary_lines(&data, lang, 61, true, false),
            ["Codex 5시간 · 1분", "확인 대기 1건"]
        );
        assert_eq!(
            summary_lines(&data, lang, 121, false, false),
            ["Codex 주간 · 1분 · 확인 대기 2건"]
        );
        assert_eq!(
            summary_lines(&data, lang, 181, true, false),
            ["확인 대기 3건"]
        );
    }
    #[test]
    fn pending_resets_hide_previous_cost_and_available_fraction() {
        let mut data = Snapshot::default();
        data.rows[0].remaining = Some(0.4);
        data.rows[0].cost_usd = Some(9.);
        data.rows[0].reset_at = Some(100);
        data.rows[1].remaining = Some(12.);
        data.rows[1].cost_usd = Some(0.);
        data.rows[1].reset_at = Some(100);
        let read = |t, idx| entries(&data, UiLanguage::Ko, t).nth(idx).unwrap();
        assert_eq!(read(99, 0).label, "Codex 5시간 · <1%");
        assert_eq!(read(99, 0).cost, "—");
        assert_eq!(read(100, 0).cost, "—");
        assert_eq!(read(100, 0).time, "확인 대기");
        assert_eq!(read(100, 0).label, "Codex 5시간 · 미확인");
        assert_eq!(read(99, 1).cost, "US$0.00");
        assert_eq!(read(100, 1).cost, "미확인");
        assert_eq!(read(100, 1).time, "확인 대기");
    }
    #[test]
    fn limits_are_available_without_a_report_at_both_sizes() {
        let mut c = ControlState::new();
        c.dashboard_page = Page::Local;
        for r in &mut c.quotas.rows {
            r.reset_at = Some(now() + 60000);
            r.remaining = Some(0.4);
        }
        for (w, h, scale, ui, two) in [(240., 320., 1., 1., false), (324., 640., 2., 1.1, true)] {
            for (mode, lang, status, command) in [
                (
                    ThemeMode::Light,
                    UiLanguage::En,
                    "인증 중",
                    Command::Disconnect,
                ),
                (
                    ThemeMode::Dark,
                    UiLanguage::Ko,
                    "OAuth 설정 필요",
                    Command::Connect,
                ),
            ] {
                c.quotas.google = status.into();
                let theme = Theme::from_mode(mode);
                let mut view = UiFrame::new(scale, &theme, None);
                let rect = [0., 0., w * scale, h * scale];
                panel::draw(&mut view, &c, lang, rect, ui);
                assert!(
                    view.hitboxes
                        .iter()
                        .any(|h| h.action == ClickAction::DashboardPage(Page::Limits))
                );
                assert_eq!(
                    view.texts
                        .iter()
                        .any(|t| t.text.starts_with(&name(1, lang))),
                    two
                );
                let mut f = UiFrame::new(scale, &theme, None);
                draw(&mut f, &c, lang, rect, ui);
                assert!(
                    f.hitboxes
                        .iter()
                        .any(|h| h.action == ClickAction::Quota(command))
                );
                assert!(
                    f.hitboxes
                        .iter()
                        .any(|h| h.action == ClickAction::Quota(Command::Alerts(!c.quotas.alerts)))
                );
                assert!(f.texts.iter().all(|t| t.top >= 0.
                    && t.top + t.height <= h * scale + 0.1
                    && t.left >= 0.
                    && t.left + t.width <= w * scale + 0.1));
                assert_eq!(
                    f.texts.iter().filter(|t| t.text.ends_with("<1%")).count(),
                    6
                );
                assert!(f.texts.iter().all(|t| !t.text.contains('…')));
            }
        }
    }

    #[test]
    fn multi_day_duration_formats_remaining_hours() {
        assert_eq!(duration(44 * 60, UiLanguage::Ko), "44분");
        assert_eq!(duration(2 * 3600, UiLanguage::Ko), "2시간 0분");
        assert_eq!(duration(86_400, UiLanguage::Ko), "1일 0시간");
        assert_eq!(duration(3 * 86_400 + 801 * 60, UiLanguage::Ko), "3일 13시간");
        assert_eq!(duration(3 * 86_400 + 801 * 60, UiLanguage::En), "3d 13h");
        assert_eq!(duration(86_400 + 1024 * 60, UiLanguage::Ko), "1일 17시간");
    }
}
