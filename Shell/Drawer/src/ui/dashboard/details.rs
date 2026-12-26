//! Native analytics detail views. Visible text and accessibility share one projection.
//! Route tokens, T3 runs, provider windows and API credit have different scopes.
use super::metrics::{model_name, share, short, usd};
use super::panel::{block, ink, tint};
use super::*;
use crate::services::agent_metrics::local_stamp;
use crate::ui::workspace::label_width;

pub(super) const PROVIDERS: [&str; 3] = ["OpenAI", "Google", "OpenCode"];
pub(super) const PLANS: [&str; 3] = ["ChatGPT Pro 100", "Google AI Pro · 5 TB", "OpenCode Go"];

enum Line {
    Title(String, String),
    Group(String, String, Option<usize>),
    Value(String, String, Option<usize>),
    Meter(String, String, usize, Option<f64>),
    Note(String),
    Outcomes(String, [String; 4], Option<usize>),
}

impl Line {
    fn height(&self) -> f32 {
        match self {
            Self::Title(..) => 1.35,
            Self::Group(..) => 1.25,
            Self::Meter(..) => 1.4,
            Self::Note(..) => 0.95,
            _ => 1.,
        }
    }
    fn accessible(self) -> Row {
        match self {
            Self::Title(k, v) | Self::Group(k, v, _) => heading(&k, v),
            Self::Value(k, v, _) | Self::Meter(k, v, ..) => row(&k, v),
            Self::Note(k) => row(&k, String::new()),
            Self::Outcomes(k, counts, _) => row(&k, counts.join(" · ")),
        }
    }
}

pub(super) fn accessible(control: &ControlState, lang: UiLanguage) -> Vec<Row> {
    let mut out = if control.dashboard_page == Page::Usage {
        overview::chart::accessible(control, lang)
    } else {
        vec![]
    };
    out.extend(
        lines(control, lang, control.dashboard_page)
            .into_iter()
            .map(Line::accessible),
    );
    out
}

fn lines(control: &ControlState, lang: UiLanguage, page: Page) -> Vec<Line> {
    use Line::*;
    let mut lines = Vec::new();
    let r = current(control);
    let period = period(control.dashboard_week, lang);
    match page {
        Page::Usage => {
            let Some(a) = r.map(|r| &r.analytics).filter(|a| !a.series.is_empty()) else {
                return vec![
                    Title(lang.pick("토큰 사용량", "Tokens").into(), period.into()),
                    Note(
                        if r.is_some() {
                            lang.pick("T3 기록 없음", "No T3 records")
                        } else {
                            lang.pick("집계 중…", "Loading…")
                        }
                        .into(),
                    ),
                ];
            };
            let mut sums = [0u64; 4];
            for bucket in &a.series {
                for (v, n) in sums.iter_mut().zip(bucket) {
                    *v = v.saturating_add(*n);
                }
            }
            let total = a.types.iter().copied().fold(0u64, u64::saturating_add);
            let scope = lang.pick("일부 기록", "Partial");
            lines.push(Group(
                lang.pick("실행 경로", "Routes").into(),
                format!(
                    "{period} · {}{}",
                    short(total),
                    if a.partial {
                        format!(" · {scope}")
                    } else {
                        String::new()
                    }
                ),
                None,
            ));
            for (i, name) in [
                lang.pick("Codex · 구독", "Codex · Plan"),
                "Codex · API",
                "AGY",
                lang.pick("OpenCode · 전체", "OpenCode · All"),
            ]
            .into_iter()
            .enumerate()
            {
                let value = if a.available[i] {
                    short(sums[i])
                } else {
                    "—".into()
                };
                lines.push(Value(name.into(), value, Some([0, 0, 1, 2][i])));
            }
            let cache = share(a.types[1], total);
            lines.push(Group(
                lang.pick("토큰 구성", "Token mix").into(),
                format!("{} {cache}", lang.pick("캐시 읽기", "Cache read")),
                None,
            ));
            for (name, value) in [
                lang.pick("새 입력", "New input"),
                lang.pick("캐시 읽기", "Cache read"),
                lang.pick("캐시 쓰기", "Cache write"),
                lang.pick("출력", "Output"),
            ]
            .into_iter()
            .zip(a.types)
            {
                lines.push(Value(name.into(), short(value), None));
            }
            if !a.models.is_empty() {
                lines.push(Group(
                    lang.pick("상위 모델", "Top models").into(),
                    lang.pick("토큰 기준", "By tokens").into(),
                    None,
                ));
                for (model, n) in a.models.iter().take(3) {
                    lines.push(Value(model_name(model, lang).into(), short(*n), None));
                }
            }
        }
        Page::Quotas(filter) => {
            lines.push(Title(
                lang.pick("남은 한도", "Remaining").into(),
                lang.pick("초기화 시각", "Reset time").into(),
            ));
            let names = [
                lang.pick("Codex · 5시간", "Codex · 5h"),
                lang.pick("Codex · 주간", "Codex · Week"),
                lang.pick("Gemini · 5시간", "Gemini · 5h"),
                lang.pick("Gemini · 주간", "Gemini · Week"),
                lang.pick("Claude/GPT · 5시간", "Claude/GPT · 5h"),
                lang.pick("Claude/GPT · 주간", "Claude/GPT · Week"),
                lang.pick("Go · 세션", "Go · Session"),
                lang.pick("Go · 주간", "Go · Week"),
                lang.pick("Go · 월간", "Go · Month"),
            ];
            for (p, indices) in [0..2, 2..6, 6..9].into_iter().enumerate() {
                if filter.is_some_and(|index| index != p) {
                    continue;
                }
                let seen = control.report.as_deref().and_then(|r| {
                    indices
                        .clone()
                        .map(|i| r.analytics.limits[i].checked_at)
                        .max()
                });
                lines.push(Group(
                    format!("{} · {}", PROVIDERS[p], PLANS[p]),
                    seen.filter(|s| *s > 0).map(local_stamp).unwrap_or_default(),
                    Some(p),
                ));
                for i in indices {
                    let (left, reset, pending) = window(control, i);
                    let value = if pending {
                        lang.pick("확인 대기", "Pending").to_string()
                    } else {
                        let time = reset.map(local_stamp).unwrap_or_else(|| "—".into());
                        let left = left.map(pct).unwrap_or_else(|| "—".into());
                        format!("{time}  {left}")
                    };
                    lines.push(Meter(names[i].into(), value, p, left));
                }
                if filter.is_some() {
                    let text = match p {
                        0 => {
                            lang.pick("Dots는 웹 실행으로 기록", "Dots is tracked as web activity")
                        }
                        1 => lang.pick(
                            "AGY 모델 그룹별 한도 · 웹 제외",
                            "AGY model groups · Web excluded",
                        ),
                        _ => lang.pick(
                            "Go 경로만 집계 · Big Pickle 제외",
                            "Go only · Big Pickle excluded",
                        ),
                    };
                    lines.push(Note(text.into()));
                }
            }
        }
        Page::Billing => {
            let credit = control.report.as_deref().map(|r| &r.credit);
            let locked = credit.is_some_and(|c| c.locked);
            let active = credit.filter(|_| !locked);
            let status = if locked {
                lang.pick("금고 잠김", "Vault locked").into()
            } else if let Some(t) = active.map(|c| c.updated_at).filter(|t| *t > 0) {
                local_stamp(t)
            } else if credit.is_none() {
                "…".into()
            } else {
                lang.pick("확인 필요", "Unavailable").into()
            };
            lines.push(Title(
                lang.pick("비용과 크레딧", "Costs & credits").into(),
                "USD".into(),
            ));
            lines.push(Group(
                lang.pick("OpenAI API 혜택", "OpenAI API grant").into(),
                status,
                Some(2),
            ));
            let balance = active
                .and_then(|c| c.remaining.zip(c.total))
                .filter(|(left, total)| left <= total && *total != 0);
            let money = |n: u64| format!("${}.{:02}", n / 100, n % 100);
            let (amount, ratio, used) = balance.map_or_else(
                || ("—".into(), None, "—".into()),
                |(left, total)| {
                    (
                        format!("{} / {}", money(left), money(total)),
                        Some(100. * left as f64 / total as f64),
                        money(total - left),
                    )
                },
            );
            lines.push(Meter(
                lang.pick("공유 잔액", "Shared balance").into(),
                amount,
                2,
                ratio,
            ));
            lines.push(Value(
                lang.pick("지급액 중 사용", "Credit used").into(),
                used,
                None,
            ));
            lines.push(Value(
                lang.pick("다음 만료", "Next expiry").into(),
                active
                    .and_then(|c| c.expiry.clone())
                    .unwrap_or_else(|| "—".into()),
                None,
            ));
            lines.push(Note(
                lang.pick(
                    "일반 API와 Vanilla가 잔액을 공유해요",
                    "API and Vanilla share this balance",
                )
                .into(),
            ));
            lines.push(Group(
                lang.pick("구독료", "Subscriptions").into(),
                lang.pick("결제 내역 미연결", "No billing data").into(),
                None,
            ));
            for (i, plan) in PLANS.into_iter().enumerate() {
                lines.push(Value(plan.into(), "—".into(), Some(i)));
            }
            lines.push(Group(
                lang.pick("API 단가 환산", "API equivalent").into(),
                if control.dashboard_week {
                    lang.pick("최근 168시간", "Last 168h")
                } else {
                    period
                }
                .into(),
                None,
            ));
            let estimate = r
                .and_then(Report::cost)
                .map_or_else(|| "—".into(), |v| format!("≈ {}", usd(Some(v))));
            lines.push(Value(
                lang.pick("로컬 Codex · AGY", "Local Codex · AGY").into(),
                estimate,
                None,
            ));
            lines.push(Note(
                lang.pick(
                    "추정치 · 실제 청구액과 별도",
                    "Estimate only · Billing unverified",
                )
                .into(),
            ));
        }
        Page::Outcomes => {
            lines.push(Title(
                lang.pick("T3 실행 이력", "T3 activity").into(),
                period.into(),
            ));
            let Some(runs) = r.and_then(|r| r.analytics.runs) else {
                lines.push(Note(
                    lang.pick("T3 실행 기록 미확인", "T3 activity unavailable")
                        .into(),
                ));
                return lines;
            };
            let names = [
                lang.pick("Codex 구독", "Codex plan"),
                "Codex API",
                "Dots",
                "AGY",
                "Gemini Web",
                "OpenCode",
            ];
            let colors = [0, 0, 0, 1, 1, 2];
            lines.push(Group(
                lang.pick("웹 실행", "Web runs").into(),
                lang.pick("완료 / 전체", "Completed / total").into(),
                None,
            ));
            for i in [2, 4] {
                let n = runs[i].iter().copied().fold(0u64, u64::saturating_add);
                let ok = runs[i][0];
                lines.push(Meter(
                    names[i].into(),
                    format!("{ok} / {n}"),
                    colors[i],
                    (n != 0).then(|| 100. * ok as f64 / n as f64),
                ));
            }
            lines.push(Group(
                lang.pick("경로별 결과", "Run outcomes").into(),
                String::new(),
                None,
            ));
            lines.push(Outcomes(
                lang.pick("연결", "Route").into(),
                [
                    lang.pick("완료", "Done"),
                    lang.pick("실패", "Fail"),
                    lang.pick("취소", "Cancel"),
                    lang.pick("중단", "Stop"),
                ]
                .map(str::to_string),
                None,
            ));
            for (i, values) in runs.into_iter().enumerate() {
                lines.push(Outcomes(
                    names[i].into(),
                    values.map(|n| n.to_string()),
                    Some(colors[i]),
                ));
            }
            lines.push(Note(
                lang.pick("T3에서 시작한 요청만 집계", "Only runs started in T3")
                    .into(),
            ));
        }
        _ => {}
    }
    lines
}

// Never treat a passed reset deadline as evidence of a refreshed allowance.
pub(super) fn window(control: &ControlState, i: usize) -> (Option<f64>, Option<u64>, bool) {
    let report = control.report.as_deref();
    let now = report.map_or_else(
        || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
        },
        |r| r.now,
    );
    let (left, reset, pending) = if let Some(q) = report
        .and_then(|r| r.analytics.limits.get(i))
        .filter(|q| q.checked_at != 0)
    {
        (q.remaining, q.reset_at, false)
    } else if let Some(q) = control.quotas.rows.get(i) {
        (q.remaining, q.reset_at, q.pending)
    } else {
        (None, None, false)
    };
    let pending = pending || reset.is_some_and(|t| t <= now);
    (if pending { None } else { left }, reset, pending)
}

pub(super) fn pct(value: f64) -> String {
    if value > 0. && value < 0.1 {
        "<0.1%".into()
    } else if value > 99.9 && value < 100. {
        ">99.9%".into()
    } else if value.fract() == 0. {
        format!("{value:.0}%")
    } else {
        format!("{value:.1}%")
    }
}

fn render_line(f: &mut UiFrame<'_>, [x, y, w, h]: [f32; 4], u: f32, line: &Line) {
    use Line::*;
    let hr = f.theme.hairline_border;
    let pad = (16. * u).min(w * 0.04);
    let left = x + pad;
    let width = w - pad * 2.;
    let size = (if width < 296. * u { 11. } else { 13. } * u).min(h * 0.66);
    let small = (11. * u).min(size);
    let (key, value, accent) = match line {
        Title(k, v) => (k, v, None),
        Group(k, v, p) | Value(k, v, p) => (k, v, *p),
        Meter(k, v, p, _) => (k, v, Some(*p)),
        Note(t) => {
            aligned_label(f, [left, y, width, h], t, small, false, TextAlign::Left);
            return;
        }
        Outcomes(k, cells, p) => {
            let col = width * 0.145;
            let name_w = width - 4. * col;
            let pad = if let Some(p) = *p {
                block(
                    f,
                    [left, y + h / 2. - 3. * u, 6. * u, 6. * u],
                    tint(f, p, 1.),
                );
                11. * u
            } else {
                0.
            };
            aligned_label(
                f,
                [left + pad, y, name_w - pad, h],
                k,
                small,
                p.is_some(),
                TextAlign::Left,
            );
            for (i, cell) in cells.iter().enumerate() {
                let font = small.min((col - 1.) / (cell.chars().count().max(1) as f32 * 0.67));
                aligned_label(
                    f,
                    [left + name_w + col * i as f32, y, col, h],
                    cell,
                    font,
                    p.is_some(),
                    TextAlign::Right,
                );
                if i == 1 && p.is_some() && cell != "0" {
                    let c = ink(f, 2);
                    f.texts.last_mut().unwrap().color = c;
                }
            }
            block(f, [left, y + h - f.scale, width, f.scale], hr);
            return;
        }
    };
    let title = matches!(line, Title(..));
    let header = matches!(line, Group(..));
    let meter = matches!(line, Meter(..));
    if header {
        block(f, [x, y, w, f.scale], hr);
    }
    let inset = if let (Value(..), Some(p)) = (line, accent) {
        block(
            f,
            [left, y + h / 2. - 3. * u, 6. * u, 6. * u],
            tint(f, p, 1.),
        );
        11. * u
    } else {
        0.
    };
    let font = if title {
        (16. * u).min(h * 0.6)
    } else if header {
        (14. * u).min(h * 0.6)
    } else {
        size
    };
    let value_size = if title || header {
        small
    } else if meter && width < 290. * u {
        small.min(10. * u)
    } else {
        size
    };
    let value_w = if value.is_empty() {
        0.
    } else {
        (label_width(value, value_size) + 2. * u).min(width * 0.64)
    };
    let key_w = (width - inset - value_w - 5. * u).max(0.);
    let font = font
        .min(key_w / (label_width(key, 1.) + 0.1))
        .max(small.min(10. * u));
    let text_h = if meter { 0.8 * h } else { h };
    aligned_label(
        f,
        [left + inset, y, key_w, text_h],
        key,
        font,
        title || header,
        TextAlign::Left,
    );
    if let (true, Some(p)) = (header, accent) {
        let c = ink(f, p);
        f.texts.last_mut().unwrap().color = c;
    }
    if value_w > 0. {
        aligned_label(
            f,
            [left + width - value_w, y, value_w, text_h],
            value,
            value_size,
            !title && !header,
            TextAlign::Right,
        );
        if let Meter(_, _, p, Some(_)) = line {
            let c = ink(f, *p);
            f.texts.last_mut().unwrap().color = c;
        }
    }
    if let Meter(_, _, p, Some(val)) = line {
        let bh = (5. * u).min(0.095 * h);
        let by = y + h * 0.85;
        block(f, [left, by, width, bh], hr);
        block(
            f,
            [left, by, width * (*val as f32 / 100.).clamp(0., 1.), bh],
            tint(f, *p, 0.94),
        );
    }
}

fn choices(
    f: &mut UiFrame<'_>,
    [x, y, w, h]: [f32; 4],
    u: f32,
    current: Page,
    options: &[(Page, &str)],
) {
    let cell = w / options.len() as f32;
    for (i, &(page, name)) in options.iter().enumerate() {
        let active = page == current;
        let rect = [x + i as f32 * cell + u, y, cell - 2. * u, h];
        if active {
            f.surface(
                rect[0],
                rect[1],
                rect[2],
                rect[3],
                f.radius_sm,
                0.,
                f.theme.bg_surface_high,
                [0.; 4],
                0.,
                0.,
            );
        }
        let font = (12. * u)
            .min((cell - 4. * u) / (label_width(name, 1.) + 0.1))
            .min(h * 0.65);
        button(
            f,
            rect,
            name,
            ClickAction::DashboardPage(page),
            font,
            active,
        );
    }
}

pub(super) fn draw(
    f: &mut UiFrame<'_>,
    control: &ControlState,
    lang: UiLanguage,
    [x, y, w, h]: [f32; 4],
    u: f32,
    page: Page,
) {
    let u = u.min(w / 250.).min(h / 295.);
    let bar = (h * 0.1).clamp(26. * u, 38. * u);
    let data = lines(control, lang, page);
    let units = data.iter().map(Line::height).sum::<f32>().max(1.);
    let mut top = y;
    if matches!(page, Page::Quotas(_)) {
        choices(
            f,
            [x, top, w, bar],
            u,
            page,
            &[
                (Page::Quotas(None), lang.pick("전체", "All")),
                (Page::Quotas(Some(0)), PROVIDERS[0]),
                (Page::Quotas(Some(1)), PROVIDERS[1]),
                (Page::Quotas(Some(2)), PROVIDERS[2]),
            ],
        );
        top += bar;
    }
    if page == Page::Usage
        && h - bar >= (170. + units * 18.) * u
        && current(control).is_some_and(|r| !r.analytics.series.is_empty())
    {
        let chart = (0.34 * h).clamp(170. * u, 280. * u);
        overview::trend(f, control, lang, [x, top, w, chart], u);
        top += chart;
    }
    let line = ((y + h - top - bar - 8. * u) / units).min(43. * u);
    top += 4. * u;
    for item in data {
        let height = item.height() * line;
        render_line(f, [x, top, w, height], u, &item);
        top += height;
    }
    let bottom = (top + 4. * u).min(y + h - bar);
    block(f, [x, bottom, w, f.scale], f.theme.hairline_border);
    let rect = [x, bottom, w, bar];
    match page {
        Page::Usage => choices(
            f,
            rect,
            u,
            page,
            &[
                (Page::Local, lang.pick("로컬 차트", "Charts")),
                (Page::Chart(Metric::Tokens), lang.pick("토큰", "Tokens")),
                (Page::Chart(Metric::Rate), lang.pick("처리량", "Rate")),
                (Page::Chart(Metric::Share), lang.pick("모델 비율", "Share")),
            ],
        ),
        Page::Quotas(_) => choices(
            f,
            rect,
            u,
            page,
            &[(
                Page::Limits,
                lang.pick("회복 알림 및 캘린더 ›", "Recovery alerts & calendar ›"),
            )],
        ),
        Page::Billing => choices(
            f,
            rect,
            u,
            page,
            &[(
                Page::Chart(Metric::Cost),
                lang.pick("로컬 API 추정 비용 상세 ›", "Local API estimates ›"),
            )],
        ),
        Page::Outcomes => choices(
            f,
            rect,
            u,
            page,
            &[
                (
                    Page::Chart(Metric::Runs),
                    lang.pick("로컬 실행", "Local runs"),
                ),
                (Page::Chart(Metric::Hours), lang.pick("시간대", "By hour")),
                (Page::Activity, lang.pick("최근 작업", "Recent tasks")),
            ],
        ),
        _ => {}
    }
}

#[cfg(test)]
mod tests;
