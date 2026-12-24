use super::*;
use crate::services::agent_metrics::{DAY, analytics::Analytics, local_clock};
use crate::ui::dashboard::metrics::short;

fn sum(v: &[u64]) -> u64 {
    v.iter().copied().fold(0, u64::saturating_add)
}

fn scope(a: &Analytics, selection: Option<usize>) -> [Option<u64>; 3] {
    let rows = selection
        .and_then(|i| a.series.get(i))
        .map_or(a.series.as_slice(), std::slice::from_ref);
    let mut data = [0u64; 3];
    for b in rows {
        for (v, n) in data.iter_mut().zip([sum(&b[..2]), b[2], b[3]]) {
            *v = v.saturating_add(n);
        }
    }
    let [plan, api, agy, go] = a.available;
    let known = [plan || api, agy, go];
    std::array::from_fn(|i| known[i].then_some(data[i]))
}

fn range(r: &Report, i: usize) -> String {
    let end = r.analytics.read_at;
    if r.query.week {
        // Calendar days end at the local snapshot date, including a partial last day.
        let date = crate::services::agent_metrics::local_date(end);
        return date
            .and_then(|d| d.checked_sub_days(chrono::Days::new(6usize.saturating_sub(i) as u64)))
            .map_or_else(|| "—".into(), |d| d.format("%m/%d").to_string());
    }
    let start = end.saturating_sub(DAY).saturating_add(i as u64 * 7200);
    format!("{}–{}", local_clock(start), local_clock(start + 7200))
}

pub(crate) fn bucket_label(c: &ControlState, i: usize, lang: UiLanguage) -> Option<String> {
    let r = current(c)?;
    let n = sum(r.analytics.series.get(i)?);
    Some(format!(
        "{} · {n} {}",
        range(r, i),
        lang.pick("토큰", "tokens")
    ))
}

pub(in crate::ui::dashboard) fn accessible(c: &ControlState, lang: UiLanguage) -> Vec<Row> {
    let title = lang.pick("토큰 사용량", "Tokens");
    let Some(r) = current(c).filter(|r| !r.analytics.series.is_empty()) else {
        return vec![row(
            title,
            if current(c).is_none() { "…" } else { "—" }.into(),
        )];
    };
    let values = scope(&r.analytics, c.dashboard_bucket);
    let label = c
        .dashboard_bucket
        .map_or_else(|| period(c.dashboard_week, lang).into(), |i| range(r, i));
    let mut rows = vec![heading(
        title,
        format!("{label} · {}", sum(&values.map(Option::unwrap_or_default))),
    )];
    for (name, n) in PROVIDERS.iter().zip(values) {
        rows.push(row(name, n.map_or_else(|| "—".into(), |v| v.to_string())));
    }
    rows
}

pub(in crate::ui::dashboard) fn trend(
    f: &mut UiFrame<'_>,
    c: &ControlState,
    lang: UiLanguage,
    [x, y, w, h]: [f32; 4],
    u: f32,
) {
    let pad = (16. * u).min(w * 0.04);
    let left = x + pad;
    let width = w - pad * 2.;
    let header = (h * 0.19).min(39. * u);
    let number = (h * 0.235).min(46. * u);
    let legend = (h * 0.25).min(59. * u);
    let ticks = (h * 0.11).min(22. * u);
    let top = y + header + number;
    let bottom = y + h - legend - ticks;
    let title = lang.pick("토큰 사용량", "Tokens");
    let size = (header * 0.64).min(17. * u);
    f.lucide_icon(
        "chart-line",
        ink(f, 0),
        left,
        y + (header - size) * 0.5,
        size,
    );
    aligned_label(
        f,
        [left + size + 5. * u, y, width * 0.46, header],
        title,
        (header * 0.53).min(14. * u),
        true,
        TextAlign::Left,
    );
    if c.dashboard_page == Page::Overview {
        link(f, [x + w * 0.58, y, w * 0.42, header], Page::Usage, u);
        aligned_label(
            f,
            [x + w * 0.58, y, w * 0.42 - 23. * u, header],
            lang.pick("경로별 분석", "By route"),
            (header * 0.48).min(12. * u),
            false,
            TextAlign::Right,
        );
    }
    let Some(r) = current(c).filter(|r| !r.analytics.series.is_empty()) else {
        let msg = if current(c).is_some() {
            lang.pick("T3 사용량 기록 없음", "No T3 usage data")
        } else {
            lang.pick("집계 중…", "Loading…")
        };
        aligned_label(
            f,
            [left, y + header, width, h - header],
            msg,
            12. * u,
            false,
            TextAlign::Center,
        );
        return;
    };
    let a = &r.analytics;
    let selected = c.dashboard_bucket.filter(|&i| i < a.series.len());
    let values = scope(a, selected);
    let total = short(sum(&values.map(Option::unwrap_or_default)));
    let subtitle = if let Some(i) = selected {
        if c.dashboard_page == Page::Usage {
            button(
                f,
                [left + width * 0.55, y, width * 0.45, header],
                lang.pick("전체 기간", "Full period"),
                ClickAction::DashboardPage(Page::Usage),
                11. * u,
                false,
            );
        }
        range(r, i)
    } else if c.dashboard_week {
        format!("{} – {}", range(r, 0), range(r, 6))
    } else {
        format!(
            "{} · {}",
            period(false, lang),
            lang.pick("2시간 단위", "2h bins")
        )
    };
    let fs = git_font_size(&total, width * 0.49, (number * 0.66).min(29. * u));
    aligned_label(
        f,
        [left, y + header, width * 0.49, number],
        &total,
        fs,
        true,
        TextAlign::Left,
    );
    aligned_label(
        f,
        [left + width * 0.49, y + header, width * 0.51, number],
        &subtitle,
        git_font_size(&subtitle, width * 0.51, 11. * u),
        false,
        TextAlign::Right,
    );
    let peak = a
        .series
        .iter()
        .map(|b| sum(b))
        .max()
        .unwrap_or_default()
        .max(1) as f32;
    let step = width / a.series.len() as f32;
    let bw = (step * 0.56).min(34. * u);
    let height = bottom - top;
    for i in 0..=3 {
        block(
            f,
            [left, top + height * i as f32 / 3., width, f.scale],
            f.theme.hairline_border,
        );
    }
    for (i, b) in a.series.iter().enumerate() {
        let active = selected == Some(i);
        let bx = left + i as f32 * step;
        let action = ClickAction::DashboardBucket(i);
        if active || f.is_hovered(action) {
            let mut color = f.theme.accent;
            color[3] *= if active { 0.14 } else { 0.06 };
            block(f, [bx, top, step, height + ticks], color);
        }
        f.hitbox_px(bx, top, step, height + ticks, action);
        let mut base = bottom;
        for (p, n) in [sum(&b[..2]), b[2], b[3]].into_iter().enumerate() {
            let bar = height * n as f32 / peak;
            base -= bar;
            block(
                f,
                [bx + (step - bw) * 0.5, base, bw, bar],
                tint(
                    f,
                    p,
                    if selected.is_none() || active {
                        0.94
                    } else {
                        0.44
                    },
                ),
            );
        }
        if c.dashboard_week || i % 2 == 0 {
            let label = range(r, i);
            let tick = if c.dashboard_week {
                if i == 0 && step > 37. * u {
                    &label
                } else {
                    label.rsplit('/').next().unwrap_or("—")
                }
            } else {
                label.split(':').next().unwrap_or("—")
            };
            aligned_label(
                f,
                [bx, bottom, step, ticks],
                tick,
                git_font_size(tick, step, 10.5 * u).min(ticks * 0.65),
                active,
                TextAlign::Center,
            );
        }
    }
    for (p, v) in values.into_iter().enumerate() {
        let col = width / 3.;
        let lx = left + p as f32 * col;
        let ly = y + h - legend;
        let inset = if p == 0 { 0. } else { 7. * u };
        if p > 0 {
            block(
                f,
                [lx, ly + legend * 0.13, f.scale, legend * 0.74],
                f.theme.hairline_border,
            )
        }
        block(
            f,
            [lx + inset, ly + legend * 0.24 - 3. * u, 6. * u, 6. * u],
            tint(f, p, 1.),
        );
        let indent = inset + 10. * u;
        let label = PROVIDERS[p];
        let text = v.map_or_else(|| "—".into(), short);
        aligned_label(
            f,
            [lx + indent, ly, col - indent, legend * 0.48],
            label,
            git_font_size(label, col - indent, 11. * u).min(legend * 0.29),
            false,
            TextAlign::Left,
        );
        aligned_label(
            f,
            [lx + indent, ly + legend * 0.45, col - indent, legend * 0.5],
            &text,
            git_font_size(&text, col - indent, 15. * u).min(legend * 0.32),
            true,
            TextAlign::Left,
        );
        let color = ink(f, p);
        f.texts.last_mut().unwrap().color = color;
    }
}
