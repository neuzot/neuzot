use super::*;
use crate::services::agent_metrics::{local_clock, local_stamp};

pub(super) fn agent_name(lane: usize, lang: UiLanguage) -> &'static str {
    if lane == ASTRA {
        lang.pick("아스트라", "Astra")
    } else {
        lang.pick("네온", "Neon")
    }
}

pub(crate) fn period(week: bool, lang: UiLanguage) -> &'static str {
    if week {
        lang.pick("7일", "7d")
    } else {
        lang.pick("24시간", "24h")
    }
}

pub(crate) fn page_title(page: Page, lang: UiLanguage) -> &'static str {
    match page {
        Page::Overview => lang.pick("개요", "Overview"),
        Page::Usage => lang.pick("사용량", "Usage"),
        Page::Quotas(Some(0)) => lang.pick("OpenAI 한도", "OpenAI limits"),
        Page::Quotas(Some(1)) => lang.pick("Google 한도", "Google limits"),
        Page::Quotas(Some(2)) => lang.pick("OpenCode 한도", "OpenCode limits"),
        Page::Quotas(_) => lang.pick("한도", "Limits"),
        Page::Billing => lang.pick("비용", "Cost"),
        Page::Outcomes => lang.pick("활동", "Activity"),
        Page::Local => lang.pick("로컬 그래프", "Local charts"),
        Page::Status => "Git",
        Page::Limits => lang.pick("한도", "Limits"),
        Page::Activity => lang.pick("최근 활동", "Recent activity"),
        Page::Chart(m) => title(m, lang),
    }
}

pub(super) fn title(metric: Metric, lang: UiLanguage) -> &'static str {
    match metric {
        Metric::Tokens => lang.pick("토큰 사용량", "Tokens"),
        Metric::Rate => lang.pick("실시간 처리량", "Throughput"),
        Metric::Cost => lang.pick("API 추정 비용", "Est. API cost"),
        Metric::Share => lang.pick("모델 사용 비율", "Model share"),
        Metric::Runs => lang.pick("실행 이력", "Agent runs"),
        Metric::Hours => lang.pick("시간대별 활동", "Activity"),
    }
}

pub(super) fn unit(m: Metric, r: &Report, lang: UiLanguage) -> &'static str {
    match m {
        Metric::Tokens if r.query.week => lang.pick("3시간당 토큰", "Tokens / 3h"),
        Metric::Tokens => lang.pick("시간당 토큰", "Tokens / h"),
        Metric::Rate => lang.pick("출력 · 60초 평균", "Output · 60s mean"),
        Metric::Cost if r.partial => lang.pick("기록 불완전", "Incomplete records"),
        Metric::Cost if r.models.iter().any(|m| m.cost.is_none()) => {
            lang.pick("일부 단가 없음", "Missing rates")
        }
        Metric::Cost => lang.pick("추정 · USD", "Est. USD"),
        Metric::Share => lang.pick("토큰 기준", "By tokens"),
        Metric::Runs => lang.pick("에이전트별 실행", "Runs by agent"),
        Metric::Hours => lang.pick("7일 · 응답 수", "7d · responses"),
    }
}

pub(super) fn short(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..1_000_000 => format!("{:.1}k", n as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.2}M", n as f64 / 1e6),
        _ => format!("{:.2}B", n as f64 / 1e9),
    }
}

pub(super) fn usd(cost: Option<f64>) -> String {
    match cost {
        None => "—".into(),
        Some(v) if v > 0. && v < 0.01 => "<US$0.01".into(),
        Some(v) => format!("US${v:.2}"),
    }
}

pub(super) fn share(n: u64, total: u64) -> String {
    if total == 0 {
        return "—".into();
    }
    let ratio = 100. * n as f64 / total as f64;
    if n > 0 && ratio < 0.1 {
        return "<0.1%".into();
    }
    if n != total && ratio > 99.9 {
        return ">99.9%".into();
    }
    format!("{ratio:.1}%")
}

pub(super) fn value(m: Metric, r: &Report, lang: UiLanguage) -> String {
    let empty = || "—".to_owned();
    match m {
        Metric::Tokens if !r.models.is_empty() => short(r.tokens()),
        Metric::Rate if !r.models.is_empty() => format!("{:.1} t/s", r.rate[60]),
        Metric::Cost => usd(r.cost()),
        Metric::Share => r
            .models
            .first()
            .map_or_else(empty, |v| share(v.tokens, r.tokens())),
        Metric::Runs if r.agents.iter().any(|a| a.available) => {
            format!("{}{}", r.runs.len(), lang.pick("회", ""))
        }
        Metric::Hours => r
            .hours()
            .iter()
            .enumerate()
            .filter(|(_, v)| **v > 0)
            .max_by_key(|(_, v)| **v)
            .map_or_else(empty, |(hour, _)| format!("{hour:02}:00")),
        _ => empty(),
    }
}

pub(super) fn model_name(name: &str, lang: UiLanguage) -> &str {
    if name.is_empty() {
        lang.pick("미확인 모델", "Unknown model")
    } else {
        name
    }
}

/// Defer string formatting to the current page, even with thousands of turns.
pub(super) fn detail_rows(
    m: Metric,
    r: &Report,
    lang: UiLanguage,
) -> impl ExactSizeIterator<Item = Row> {
    let count = match m {
        Metric::Tokens => r.trend.len(),
        Metric::Rate => r.rate.len(),
        Metric::Cost if !r.models.is_empty() => cost::ranges(r)[2].end,
        Metric::Cost | Metric::Share => r.models.len(),
        Metric::Runs => r.runs.len(),
        Metric::Hours => 24,
    };
    let hours = (m == Metric::Hours).then(|| r.hours());
    (0..count).map(move |i| match m {
        Metric::Tokens => {
            let step = r.query.seconds() / count as u64;
            let end = r.now.saturating_sub(i as u64 * step);
            let start = end.saturating_sub(step);
            row(
                &format!("{} – {}", local_stamp(start), local_clock(end)),
                r.trend[count - 1 - i].to_string(),
            )
        }
        Metric::Rate => {
            let t = r.now.saturating_sub(5 * i as u64);
            row(
                &format!("{}:{:02}", local_clock(t), t % 60),
                format!("{:.2} t/s", r.rate[count - 1 - i]),
            )
        }
        Metric::Cost => cost::detail(r, i, lang),
        Metric::Share => {
            let v = &r.models[i];
            row(
                model_name(&v.name, lang),
                format!("{} · {}", share(v.tokens, r.tokens()), short(v.tokens)),
            )
        }
        Metric::Runs => {
            let v = &r.runs[i];
            row(
                &format!("{} · {}", agent_name(v.lane, lang), local_stamp(v.start)),
                local_stamp(v.end),
            )
        }
        Metric::Hours => row(
            &format!("{i:02}:00 – {i:02}:59"),
            hours.unwrap()[i].to_string(),
        ),
    })
}

pub(crate) fn accessible(control: &ControlState, lang: UiLanguage) -> Vec<Row> {
    let page = control.dashboard_page;
    match page {
        Page::Overview => return overview::accessible(control, lang),
        Page::Usage | Page::Quotas(_) | Page::Billing | Page::Outcomes => {
            return details::accessible(control, lang);
        }
        _ => {}
    }
    if page == Page::Activity {
        return activity::accessible(control, lang);
    }
    if page == Page::Limits {
        return limits::accessible(control, lang);
    }
    if page == Page::Status {
        return status_rows(control, lang, false);
    }
    let Some(report) = current(control) else {
        return vec![heading(lang.pick("집계 중", "Loading"), String::new())];
    };
    let mut items = vec![heading(
        page_title(page, lang),
        period(report.query.week, lang).into(),
    )];
    for (i, a) in report.agents.iter().enumerate() {
        let record = if a.available {
            format!("{} · {}", a.model, a.tokens)
        } else {
            lang.pick("기록 없음", "Unavailable").into()
        };
        items.push(row(agent_name(i, lang), record));
    }
    for m in Metric::ALL {
        items.push(row(
            title(m, lang),
            format!("{} · {}", value(m, report, lang), unit(m, report, lang)),
        ));
    }
    if page == Page::Chart(Metric::Cost) {
        for (lane, a) in report.agents.iter().enumerate() {
            items.push(row(
                cost::PROVIDERS[lane],
                if report.partial || a.cost.is_none() {
                    lang.pick("미확인", "Unknown").into()
                } else {
                    usd(a.cost)
                },
            ));
        }
        items.extend(detail_rows(Metric::Cost, report, lang));
    } else if let Page::Chart(m) = page {
        items.extend(
            detail_rows(m, report, lang)
                .skip(control.dashboard_offset)
                .take(12),
        );
    }
    items
}
