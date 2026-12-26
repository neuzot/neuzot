//! Local estimates for the selected dashboard period. These totals never
//! stand in for an account's current quota cycle.
use super::metrics::{model_name, short, usd};
use super::panel::{Panel, block, tint};
use super::*;
use crate::services::agent_metrics::{local_clock, local_stamp};

pub(super) const PROVIDERS: [&str; 2] = ["Codex", "Antigravity"];

pub(crate) fn cost_offset_label(
    control: &ControlState,
    index: usize,
    lang: UiLanguage,
) -> Option<&'static str> {
    if control.dashboard_page != Page::Chart(Metric::Cost) {
        return None;
    }
    let labels = [
        lang.pick("모델별 비용", "Cost by model"),
        lang.pick("유형별 비용", "Cost by token type"),
        lang.pick("시간별 비용", "Cost by time"),
    ];
    ranges(current(control)?)
        .into_iter()
        .position(|r| r.start == index)
        .map(|i| labels[i])
}

fn bucket_amount(values: &[Option<f64>; 2]) -> Option<f64> {
    Some(values[0]? + values[1]?)
}

pub(super) fn ranges(r: &Report) -> [std::ops::Range<usize>; 3] {
    let n = r.models.len();
    let t = n + r.type_tokens.len();
    [0..n, n..t, t..t + r.cost_trend.len()]
}

pub(super) fn detail(r: &Report, index: usize, lang: UiLanguage) -> Row {
    let [models, types, times] = ranges(r);
    let money = |value: Option<f64>| {
        if r.partial || value.is_none() {
            lang.pick("미확인", "Unknown").into()
        } else {
            usd(value)
        }
    };
    if models.contains(&index) {
        let m = &r.models[index];
        return row(model_name(&m.name, lang), money(m.cost));
    }
    if types.contains(&index) {
        let i = index - types.start;
        let label = [
            lang.pick("입력", "Input"),
            lang.pick("캐시 읽기", "Cache read"),
            lang.pick("캐시 쓰기", "Cache write"),
            lang.pick("출력", "Output"),
        ][i];
        let tokens = short(r.type_tokens[i]);
        return row(
            &format!("{label} · {tokens}"),
            money(r.type_costs.map(|a| a[i])),
        );
    }
    let i = index - times.start;
    let step = r.query.seconds() / times.len() as u64;
    let end = r.now.saturating_sub(step * i as u64);
    row(
        &format!(
            "{} – {}",
            local_stamp(end.saturating_sub(step)),
            local_clock(end)
        ),
        money(bucket_amount(&r.cost_trend[times.len() - 1 - i])),
    )
}

impl Panel<'_> {
    pub(super) fn cost_summary(&self, f: &mut UiFrame<'_>, r: &Report, [x, y, w, h]: [f32; 4]) {
        let Self { u, lang, .. } = *self;
        let x = x + 10. * u;
        let w = w - 20. * u;
        let total = r.cost();
        let cap = (h * 0.31).min(47. * u);
        let label = if r.partial {
            lang.pick("기록 불완전", "Incomplete records")
        } else if total.is_none() {
            lang.pick("단가 미확인", "Missing rates")
        } else {
            lang.pick("API 추정치", "API estimate")
        };
        aligned_label(
            f,
            [x, y, w * 0.6, cap],
            &usd(total),
            (cap * 0.55).min(w * 0.075),
            true,
            TextAlign::Left,
        );
        aligned_label(
            f,
            [x + w * 0.6, y, w * 0.4, cap],
            label,
            (cap * 0.4).min(11. * u),
            false,
            TextAlign::Center,
        );
        let line = (h * 0.21).min(23. * u);
        for (i, a) in r.agents.iter().enumerate() {
            let yy = y + cap + line * i as f32;
            let side = (line * 0.32).min(6. * u);
            block(f, [x, yy + (line - side) / 2., side, side], tint(f, i, 1.));
            let size = (line * 0.55).min(11. * u);
            let tokens = if w > 278. * u && a.tokens > 0 {
                format!(" · {} {}", short(a.tokens), lang.pick("토큰", "tokens"))
            } else {
                String::new()
            };
            let amount = if r.partial || a.tokens > 0 && a.cost.is_none() {
                lang.pick("미확인", "Unknown").into()
            } else {
                usd(a.cost)
            };
            let right = (92. * u).min(w * 0.43);
            aligned_label(
                f,
                [x + 10. * u, yy, w - right - 10. * u, line],
                &format!("{}{tokens}", PROVIDERS[i]),
                size,
                false,
                TextAlign::Left,
            );
            aligned_label(
                f,
                [x + w - right, yy, right, line],
                &amount,
                size,
                true,
                TextAlign::Center,
            );
        }
        let top = y + cap + line * 2. + 4. * u;
        let height = y + h - top - 20. * u;
        if height < 16. * u {
            return;
        }
        let peak = r
            .cost_trend
            .iter()
            .filter_map(bucket_amount)
            .fold(0., f64::max);
        if r.partial || peak == 0. {
            aligned_label(
                f,
                [x, top, w, height],
                if total == Some(0.) {
                    lang.pick("비용 없음", "No cost")
                } else {
                    label
                },
                11. * u,
                false,
                TextAlign::Center,
            );
            return;
        }
        let step = w / r.cost_trend.len() as f32;
        for (i, bucket) in r.cost_trend.iter().enumerate() {
            let left = x + i as f32 * step;
            let mut bottom = top + height;
            if bucket_amount(bucket).is_none() {
                block(
                    f,
                    [left, bottom - 2. * u, step * 0.8, 2. * u],
                    f.theme.hairline_border,
                );
                continue;
            }
            for (lane, value) in bucket.iter().enumerate() {
                let bar = (value.unwrap_or_default() / peak) as f32 * height;
                bottom -= bar;
                block(f, [left, bottom, step * 0.8, bar], tint(f, lane, 0.92));
            }
        }
        let bottom = top + height;
        block(f, [x, bottom, w, f.scale], f.theme.hairline_border);
        let step_label = if r.query.week {
            lang.pick("3시간당", "Per 3h")
        } else {
            lang.pick("시간당", "Hourly")
        };
        let time = |t| {
            if r.query.week {
                local_stamp(t)
            } else {
                local_clock(t)
            }
        };
        let caption = format!(
            "{}  –  {}    {step_label}",
            time(r.now.saturating_sub(r.query.seconds())),
            time(r.now)
        );
        aligned_label(
            f,
            [x, bottom, w, 19. * u],
            &caption,
            10. * u,
            false,
            TextAlign::Center,
        );
    }

    pub(super) fn cost_tabs(
        &self,
        f: &mut UiFrame<'_>,
        r: &Report,
        [x, y, w, h]: [f32; 4],
        offset: usize,
    ) {
        let lang = self.lang;
        let labels = [
            lang.pick("모델", "Model"),
            lang.pick("유형", "Type"),
            lang.pick("시간", "Time"),
        ];
        for (i, range) in ranges(r).into_iter().enumerate() {
            button(
                f,
                [x + w * i as f32 / 3., y, w / 3., h],
                labels[i],
                ClickAction::DashboardOffset(range.start),
                (w / 12.).min(11. * self.u),
                range.contains(&offset),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cost_sections_follow_models_and_expose_intervals_as_text() {
        let mut report = crate::services::agent_metrics::sample_report();
        let [models, types, times] = ranges(&report);
        assert_eq!(models, 0..2);
        assert_eq!(types, 2..6);
        assert_eq!(times, 6..30);
        let lang = UiLanguage::Ko;
        assert_eq!(detail(&report, 0, lang).value, "US$2.50");
        assert_eq!(detail(&report, types.start, lang).key, "입력 · 200");
        assert_eq!(detail(&report, times.start, lang).value, "미확인");
        report.cost_trend[23] = [Some(0.002), Some(0.001)];
        assert_eq!(detail(&report, times.start, lang).value, "<US$0.01");
        report.partial = true;
        assert_eq!(detail(&report, times.start, lang).value, "미확인");
    }
}
