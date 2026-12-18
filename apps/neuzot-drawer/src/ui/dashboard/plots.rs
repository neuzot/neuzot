use super::metrics::{agent_name, detail_rows, model_name, share, title, unit, usd, value};
use super::panel::{Panel, block, icon, icon_button, ink, tint};
use super::*;
use crate::services::agent_metrics::local_stamp;

fn chart_color(m: Metric) -> usize {
    match m {
        Metric::Tokens | Metric::Hours => 0,
        Metric::Rate | Metric::Runs => 1,
        Metric::Share | Metric::Cost => 2,
    }
}

impl Panel<'_> {
    pub(super) fn overview(&self, f: &mut UiFrame<'_>, [x, y, w, h]: [f32; 4]) {
        let cw = w * 0.5;
        let ch = h / 3.;
        block(f, [x + cw, y, f.scale, h], f.theme.hairline_border);
        for row in 1..3 {
            block(
                f,
                [x, y + ch * row as f32, w, f.scale],
                f.theme.hairline_border,
            );
        }
        for (i, m) in Metric::ALL.into_iter().enumerate() {
            let cell = [x + cw * (i % 2) as f32, y + ch * (i / 2) as f32, cw, ch];
            let action = ClickAction::DashboardPage(Page::Chart(m));
            let hover = f.hover_factor(action, false);
            if hover > 0. {
                block(f, cell, tint(f, chart_color(m), 0.06 * hover));
            }
            self.graph(f, m, cell, false);
            f.hitbox_px(cell[0], cell[1], cw, ch, action);
        }
    }

    fn graph(&self, f: &mut UiFrame<'_>, m: Metric, [x, y, w, h]: [f32; 4], detail: bool) {
        let Self { u, lang, control } = *self;
        let tiny = h < 89. * u || w < 118. * u;
        let compact = h < 150. * u || w < 170. * u;
        let pad = (if compact { 8. } else { 13. } * u).min(h * 0.08);
        let left = x + pad;
        let width = w - 2. * pad;
        let cap = (if compact { 17. } else { 23. } * u).min(h * 0.24);
        let side = cap * 0.75;
        let color = chart_color(m);
        f.lucide_icon(icon(m), ink(f, color), left, y + pad + cap * 0.125, side);
        let fs = if compact { 10.5 } else { 12. };
        aligned_label(
            f,
            [left + side + 4. * u, y + pad, width - side - 4. * u, cap],
            title(m, lang),
            fs * u,
            true,
            TextAlign::Left,
        );
        let Some(report) = current(control) else {
            aligned_label(
                f,
                [left, y + h * 0.45, width, cap],
                lang.pick("집계 중…", "Loading…"),
                fs * u,
                false,
                TextAlign::Center,
            );
            return;
        };
        let big = if tiny {
            14.
        } else if compact {
            17.
        } else if detail {
            25.
        } else {
            21.
        };
        let labelh = (big * 1.46 * u).min(h * 0.27);
        let number = value(m, report, lang);
        let main = match m {
            Metric::Cost if number != "—" => format!("≈{number}"),
            Metric::Hours if number != "—" && !tiny => {
                format!("{} {number}", lang.pick("최다", "Peak"))
            }
            _ => number,
        };
        let font = (big * u)
            .min(width / (main.chars().count() as f32 * 0.7).max(1.))
            .min(labelh * 0.74);
        let top = y + pad + cap;
        aligned_label(
            f,
            [left, top, width, labelh],
            &main,
            font,
            true,
            TextAlign::Left,
        );
        let full = h > 178. * u;
        let footer = if tiny {
            0.
        } else if full && !matches!(m, Metric::Cost | Metric::Share) {
            39. * u
        } else {
            18. * u
        };
        let plot_y = top + labelh + pad * 0.3;
        let ph = (y + h - footer - pad - plot_y).max(0.);
        let mut rect = [left, plot_y, width, ph];
        if m == Metric::Hours && ph >= 98. * u && width >= 180. * u && report.heat[0][0].is_some() {
            // Older dates at the top, local 00:00 on the left.
            rect[0] += 38. * u;
            rect[2] -= 38. * u;
            for day in 0..7 {
                let stamp = report.today - chrono::Days::new(6 - day);
                aligned_label(
                    f,
                    [left, plot_y + day as f32 * ph / 7., 38. * u, ph / 7.],
                    &stamp.format("%m/%d").to_string(),
                    9.5 * u,
                    false,
                    TextAlign::Left,
                );
            }
        }
        if ph > 0.
            && let Some(pic) = &report.pictures.charts[m as usize]
        {
            match m {
                Metric::Share => self.share_chart(f, report, rect, pic),
                Metric::Cost
                    if !detail
                        && !report.models.is_empty()
                        && ph / report.models.len() as f32 >= 21. * u
                        && width > 158. * u =>
                {
                    let row_h = ph / report.models.len() as f32;
                    for (i, model) in report.models.iter().enumerate() {
                        let line_h = row_h.min(39. * u);
                        let yy = plot_y + row_h * i as f32 + (row_h - line_h) * 0.5;
                        let name = model_name(&model.name, lang);
                        let name_w = width - 54. * u;
                        self.model_label(f, [left, yy, name_w, line_h * 0.62], name, 10.5);
                        aligned_label(
                            f,
                            [left + name_w, yy, 54. * u, line_h * 0.62],
                            &usd(model.cost),
                            10.5 * u,
                            true,
                            TextAlign::Center,
                        );
                        let bounds = [left, yy + line_h * 0.64, width, line_h * 0.31];
                        block(
                            f,
                            [left, bounds[1] + bounds[3] * 0.16, width, bounds[3] * 0.68],
                            tint(f, model.color, 0.075),
                        );
                        f.icons
                            .push(IconItem::plot_row(pic, bounds, i, report.models.len()));
                    }
                }
                _ => {
                    if matches!(m, Metric::Rate | Metric::Tokens) {
                        for line in 1..=3 {
                            block(
                                f,
                                [left, plot_y + ph * line as f32 / 3., width, f.scale],
                                tint(f, color, 0.115),
                            );
                        }
                    }
                    if m == Metric::Runs {
                        for lane in [ASTRA, NEON] {
                            block(
                                f,
                                [
                                    left,
                                    plot_y + ph * (lane as f32 + 0.15) * 0.5,
                                    width,
                                    ph * 0.35,
                                ],
                                tint(f, lane, 0.045),
                            );
                        }
                    }
                    f.icons.push(IconItem::plot(pic, rect));
                }
            }
        } else if ph > 13. * u {
            let msg = if m == Metric::Cost && !report.models.is_empty() {
                if report.cost() == Some(0.) {
                    lang.pick("비용 없음", "No cost")
                } else {
                    lang.pick("단가 없음", "Unpriced")
                }
            } else {
                lang.pick("기록 없음", "No records")
            };
            aligned_label(
                f,
                [left, plot_y, width, ph],
                msg,
                10. * u,
                false,
                TextAlign::Center,
            );
        }
        if footer > 0. {
            let base = y + h - footer - pad;
            if footer > 30. * u {
                self.legend(f, report, m, [rect[0], base, rect[2], footer * 0.5]);
            }
            let lh = footer.min(19. * u);
            let description = if m == Metric::Share
                && !detail
                && width <= 155. * u
                && let Some(model) = report.models.first()
            {
                model_name(&model.name, lang)
            } else {
                unit(m, report, lang)
            };
            aligned_label(
                f,
                [left, base + footer - lh, width, lh],
                description,
                10. * u,
                false,
                TextAlign::Left,
            );
        }
    }

    fn model_label(&self, f: &mut UiFrame<'_>, [x, y, w, h]: [f32; 4], label: &str, size: f32) {
        let u = self.u;
        let fs = 1.48 * w / label.chars().count().max(1) as f32;
        // Preserve qualifiers such as "-tiered-high" on a second line.
        if fs < 9. * u && label.is_ascii() && h >= 22. * u {
            let usable = (1.48 * w / (8.5 * u)) as usize;
            let split = label
                .match_indices(['-', '_', '/'])
                .map(|(i, _)| i + 1)
                .filter(|i| *i <= usable && label.len() - i <= usable)
                .min_by_key(|i| i.abs_diff(label.len() / 2));
            if let Some(index) = split {
                for (i, part) in [&label[..index], &label[index..]].into_iter().enumerate() {
                    aligned_label(
                        f,
                        [x, y + i as f32 * h * 0.5, w, h * 0.5],
                        part,
                        8.5 * u,
                        false,
                        TextAlign::Left,
                    );
                }
                return;
            }
        }
        aligned_label(
            f,
            [x, y, w, h],
            label,
            fs.clamp(8.5 * u, size * u),
            false,
            TextAlign::Left,
        );
    }

    fn share_chart(
        &self,
        f: &mut UiFrame<'_>,
        r: &Report,
        [x, y, w, h]: [f32; 4],
        pic: &crate::renderer::RasterImage,
    ) {
        let Self { u, lang, .. } = *self;
        if w < 155. * u || h < 54. * u {
            f.icons
                .push(IconItem::raster(pic, [x, y, w, h], 1., [0.; 2]));
            return;
        }
        let size = (w * 0.4).min(h);
        f.icons.push(IconItem::raster(
            pic,
            [x, y + (h - size) * 0.5, size, size],
            1.,
            [0.; 2],
        ));
        let detailed = w - size > 174. * u;
        let count = r
            .models
            .len()
            .min((h / (if detailed { 21. } else { 17. } * u)) as usize)
            .min(6);
        let line = (h / count.max(1) as f32).min(24. * u);
        for (i, model) in r.models.iter().take(count).enumerate() {
            let left = x + size + 9. * u;
            let top = y + (h - count as f32 * line) * 0.5 + line * i as f32;
            let label = model_name(&model.name, lang);
            let sw = if detailed { 52. * u } else { 0. };
            let width = w - size - 18. * u - sw;
            block(
                f,
                [left, top + line * 0.38, 5. * u, 5. * u],
                tint(f, model.color, 1.),
            );
            self.model_label(f, [left + 9. * u, top, width, line], label, 10.5);
            if detailed {
                aligned_label(
                    f,
                    [x + w - sw, top, sw, line],
                    &share(model.tokens, r.tokens()),
                    10.5 * u,
                    true,
                    TextAlign::Center,
                );
            }
        }
    }

    fn legend(&self, f: &mut UiFrame<'_>, r: &Report, m: Metric, [x, y, w, h]: [f32; 4]) {
        let Self { u, lang, .. } = *self;
        let text = match m {
            Metric::Tokens => format!(
                "{}  –  {}",
                local_stamp(r.now.saturating_sub(r.query.seconds())),
                local_stamp(r.now)
            ),
            Metric::Rate => lang.pick("최근 5분", "Last 5 min").into(),
            Metric::Cost | Metric::Share => return,
            Metric::Hours => {
                for hr in [0, 6, 12, 18] {
                    aligned_label(
                        f,
                        [x + w * hr as f32 / 24., y, w / 4., h],
                        &format!("{hr:02}"),
                        10. * u,
                        false,
                        TextAlign::Left,
                    );
                }
                return;
            }
            Metric::Runs => {
                for (i, agent) in r.agents.iter().enumerate() {
                    let xx = x + w * 0.5 * i as f32;
                    block(
                        f,
                        [xx, y + (h - 5. * u) * 0.5, 5. * u, 5. * u],
                        tint(f, i, 1.),
                    );
                    aligned_label(
                        f,
                        [xx + 9. * u, y, w * 0.5 - 9. * u, h],
                        &format!("{} {}", agent_name(i, lang), agent.runs),
                        10. * u,
                        false,
                        TextAlign::Left,
                    );
                }
                return;
            }
        };
        aligned_label(f, [x, y, w, h], &text, 10. * u, false, TextAlign::Left);
    }

    pub(super) fn detail(&self, f: &mut UiFrame<'_>, m: Metric, [x, y, w, h]: [f32; 4]) {
        let Self { u, lang, control } = *self;
        let graph = (h * 0.49).min(296. * u);
        let cost_report = current(control).filter(|r| m == Metric::Cost && !r.models.is_empty());
        if let Some(r) = cost_report {
            self.cost_summary(f, r, [x, y, w, graph]);
        } else {
            self.graph(f, m, [x, y, w, graph], true);
        }
        let Some(report) = current(control) else {
            return;
        };
        let pad = 12. * u;
        let top = y + graph;
        block(f, [x, top, w, f.scale], f.theme.hairline_border);
        let data = detail_rows(m, report, lang);
        let total = data.len();
        if total == 0 {
            aligned_label(
                f,
                [x, top, w, h - graph],
                lang.pick("기록 없음", "No records"),
                12. * u,
                false,
                TextAlign::Center,
            );
            return;
        }
        let count = (((h - graph - 38. * u) / (28. * u)).floor() as usize).clamp(1, 12);
        let offset = control.dashboard_offset.min(total - 1);
        let section = cost_report
            .and_then(|r| cost::ranges(r).into_iter().find(|s| s.contains(&offset)))
            .unwrap_or(0..total);
        let page = (offset - section.start) / count;
        let start = section.start + page * count;
        let stop = (start + count).min(section.end);
        let line = ((h - graph - 38. * u) / count as f32).clamp(0., 37. * u);
        let pages = section.len() > count;
        let mut label = match m {
            Metric::Tokens => format!("{}  {}", report.tokens(), lang.pick("토큰", "tokens")),
            Metric::Rate => lang.pick("출력 토큰/초", "Output tokens/s").into(),
            Metric::Cost => lang
                .pick("로컬 단가 · 추정 USD", "Local rates · est. USD")
                .into(),
            Metric::Share => lang.pick("모델별 토큰", "Tokens by model").into(),
            Metric::Runs => lang.pick("시작 – 마지막 기록", "Start – last event").into(),
            Metric::Hours => format!(
                "{}  –  {}",
                (report.today - chrono::Days::new(6)).format("%m/%d"),
                report.today.format("%m/%d")
            ),
        };
        let controls = if pages { 137. * u } else { 0. };
        if pages && w < 335. * u {
            label = title(m, lang).into()
        }
        if cost_report.is_none() {
            aligned_label(
                f,
                [x + pad, top, w - pad - controls, 36. * u],
                &label,
                11. * u,
                true,
                TextAlign::Left,
            );
        }
        if pages {
            let right = x + w - pad;
            let b = 28. * u;
            if start > section.start {
                icon_button(
                    f,
                    [right - 4. * b, top + 4. * u, b, b],
                    "chevron-left",
                    ClickAction::DashboardOffset(start.saturating_sub(count)),
                    false,
                    u,
                );
            }
            aligned_label(
                f,
                [right - 3. * b, top, b * 2., 36. * u],
                &format!("{}/{}", page + 1, section.len().div_ceil(count)),
                10. * u,
                false,
                TextAlign::Center,
            );
            if stop < section.end {
                icon_button(
                    f,
                    [right - b, top + 4. * u, b, b],
                    "chevron-right",
                    ClickAction::DashboardOffset(stop),
                    false,
                    u,
                );
            }
        }
        if let Some(r) = cost_report {
            let right = if pages { 124. * u } else { pad };
            self.cost_tabs(
                f,
                r,
                [x + 4. * u, top + 3. * u, w - right - 4. * u, 30. * u],
                offset,
            );
        }
        for (index, item) in data.enumerate().take(stop).skip(start) {
            let row_y = top + 36. * u + (index - start) as f32 * line;
            if line < 13. * u {
                break;
            }
            let color = match m {
                Metric::Cost | Metric::Share => report.models.get(index).map(|m| m.color),
                Metric::Runs => Some(report.runs[index].lane),
                _ => None,
            };
            let mut left = x + pad;
            if let Some(i) = color {
                block(
                    f,
                    [left, row_y + (line - 6. * u) * 0.5, 6. * u, 6. * u],
                    tint(f, i, 1.),
                );
                left += 11. * u;
            }
            let value_width = match m {
                Metric::Cost => 85. * u,
                Metric::Share => 105. * u,
                _ => (w * 0.38).min(145. * u),
            };
            let divider = x + w - pad - value_width;
            let size = if w >= 340. * u { 12. } else { 10. };
            let key_rect = [left, row_y, divider - left, line];
            if matches!(m, Metric::Cost | Metric::Share) && index < report.models.len() {
                self.model_label(f, key_rect, &item.key, size);
            } else {
                aligned_label(f, key_rect, &item.key, size * u, false, TextAlign::Left);
            }
            aligned_label(
                f,
                [divider, row_y, value_width, line],
                &item.value,
                size * u,
                true,
                TextAlign::Center,
            );
            if index + 1 < stop {
                block(
                    f,
                    [x + pad, row_y + line, w - 2. * pad, f.scale],
                    f.theme.hairline_border,
                );
            }
        }
    }
}
