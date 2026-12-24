//! Snapshot values (limits and grant) stay visible when switching usage periods.
use super::details::{PLANS, PROVIDERS, pct, window};
use super::panel::{Panel, block, ink, tint};
use super::*;
use crate::services::agent_metrics::local_stamp;
use crate::ui::workspace::label_width;

pub(super) mod chart;
pub(crate) use chart::bucket_label;
pub(super) use chart::trend;

pub(super) fn navigation(
    f: &mut UiFrame<'_>,
    view: &Panel<'_>,
    [x, y, w, h]: [f32; 4],
    vertical: bool,
) {
    let Panel { control, lang, u } = *view;
    let step = if vertical {
        (h / 5.).min(71. * u)
    } else {
        w / 5.
    };
    for (i, (page, glyph)) in Page::MAIN
        .into_iter()
        .zip(["layout-grid", "chart-line", "gauge", "wallet", "activity"])
        .enumerate()
    {
        let [left, top, width, height] = if vertical {
            [x, y + i as f32 * step, w - 10. * u, step - 12. * u]
        } else {
            [x + i as f32 * step + u, y, step - 2. * u, h]
        };
        let action = ClickAction::DashboardPage(page);
        let active = control.dashboard_page.section() == page;
        let hover = f.hover_factor(action, false);
        if active || hover > 0. {
            let mut edge = f.theme.accent;
            edge[3] *= if active { 0.38 } else { 0.1 };
            f.surface(
                left,
                top,
                width,
                height,
                f.radius_sm,
                f.border_w,
                f.theme.bg_surface_high,
                edge,
                0.,
                hover,
            );
            if active {
                let mark = if vertical {
                    [left, top + height * 0.32, 2. * u, height * 0.36]
                } else {
                    [left + width * 0.34, top, width * 0.32, 2. * u]
                };
                block(f, mark, f.theme.accent);
            }
        }
        let size = (height * 0.38).min(19. * u);
        let mid = top + height * 0.5;
        let c = if active {
            f.theme.text_primary
        } else {
            f.theme.text_secondary
        };
        f.lucide_icon(glyph, c, left + (width - size) * 0.5, mid - size + u, size);
        let title = page_title(page, lang);
        aligned_label(
            f,
            [left, mid + 2. * u, width, height * 0.45],
            title,
            git_font_size(title, width, 11. * u),
            active,
            TextAlign::Center,
        );
        f.hitbox_px(left, top, width, height, action);
    }
}

pub(super) fn source(c: &ControlState, lang: UiLanguage) -> String {
    match c.dashboard_page {
        Page::Quotas(_) => {
            return lang
                .pick("연결별 조회 시각 · 현지 시간", "Local check times")
                .into();
        }
        Page::Billing => {
            return lang
                .pick("OpenAI API · 공유 잔액", "OpenAI API · Shared balance")
                .into();
        }
        _ => {}
    }
    let Some(r) = current(c) else {
        return lang.pick("사용량 집계 중…", "Loading usage…").into();
    };
    let a = &r.analytics;
    if a.read_at == 0 {
        return lang.pick("T3 사용량 미확인", "No T3 usage data").into();
    }
    let status = if r.now.saturating_sub(a.read_at) > 3600 {
        lang.pick("이전 기록", "Cached")
    } else if a.partial {
        lang.pick("일부 기록", "Partial")
    } else {
        lang.pick("집계", "As of")
    };
    format!("T3 · {} · {status}", local_stamp(a.read_at))
}

struct Quota {
    name: &'static str,
    value: String,
    left: Option<f64>,
}

fn lowest(c: &ControlState, provider: usize, lang: UiLanguage) -> Quota {
    let mut pending = false;
    let best = [0..2, 2..6, 6..9][provider]
        .clone()
        .filter_map(|i| {
            let (left, reset, waiting) = window(c, i);
            pending |= waiting;
            Some((i, left?, reset.unwrap_or(u64::MAX)))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.2.cmp(&b.2)));
    let Some((i, left, _)) = best else {
        return Quota {
            name: if pending {
                lang.pick("확인 대기", "Pending")
            } else {
                ""
            },
            value: if c.report.is_none() && !pending {
                "…"
            } else {
                "—"
            }
            .into(),
            left: None,
        };
    };
    let name = match i {
        0 => lang.pick("5시간", "5h"),
        1 | 7 => lang.pick("주간", "Week"),
        2 => lang.pick("Gemini 5시간", "Gemini 5h"),
        3 => lang.pick("Gemini 주간", "Gemini week"),
        4 => lang.pick("Claude/GPT 5시간", "Claude/GPT 5h"),
        5 => lang.pick("Claude/GPT 주간", "Claude/GPT week"),
        6 => lang.pick("세션", "Session"),
        _ => lang.pick("월간", "Month"),
    };
    Quota {
        name,
        value: pct(left),
        left: Some(left),
    }
}

fn balance(c: &ControlState, lang: UiLanguage) -> String {
    let Some(r) = c.report.as_deref() else {
        return "…".into();
    };
    if r.credit.locked {
        return lang.pick("금고 잠김", "Vault locked").into();
    }
    match r.credit.remaining.zip(r.credit.total) {
        Some((left, total)) => format!(
            "${}.{:02} / ${}.{:02}",
            left / 100,
            left % 100,
            total / 100,
            total % 100
        ),
        None => "—".into(),
    }
}

fn web(c: &ControlState, lang: UiLanguage) -> String {
    let Some(r) = current(c) else {
        return "…".into();
    };
    let Some(runs) = r.analytics.runs else {
        return "—".into();
    };
    let count = |i: usize| runs[i].into_iter().sum::<u64>();
    let unit = lang.pick("회", "");
    format!("Dots {}{unit}   Gemini Web {}{unit}", count(2), count(4))
}

pub(super) fn accessible(c: &ControlState, lang: UiLanguage) -> Vec<Row> {
    let mut out = vec![heading(lang.pick("남은 한도", "Remaining"), String::new())];
    for (p, name) in PROVIDERS.iter().enumerate() {
        let q = lowest(c, p, lang);
        out.push(row(name, format!("{} · {} {}", PLANS[p], q.name, q.value)));
    }
    out.push(row(
        lang.pick("API 혜택 크레딧", "API grant"),
        balance(c, lang),
    ));
    out.extend(chart::accessible(c, lang));
    out.push(row(lang.pick("웹 실행", "Web runs"), web(c, lang)));
    out.push(row("T3", source(c, lang)));
    out
}

fn link(f: &mut UiFrame<'_>, rect: [f32; 4], page: Page, u: f32) {
    let [x, y, w, h] = rect;
    let action = ClickAction::DashboardPage(page);
    f.menu_highlight(rect, action, false, false, 1.);
    f.hitbox_px(x, y, w, h, action);
    f.lucide_icon(
        "chevron-right",
        f.theme.text_secondary,
        x + w - 19. * u,
        y + h * 0.5 - 7. * u,
        14. * u,
    );
}

fn provider(f: &mut UiFrame<'_>, view: &Panel<'_>, p: usize, rect: [f32; 4]) {
    let Panel { control, lang, u } = *view;
    let [x, y, w, h] = rect;
    link(f, rect, Page::Quotas(Some(p)), u);
    let size = (h * 0.87).min(78. * u).min(w * 0.165);
    let px = x + 8. * u;
    let py = y + (h - size) * 0.5;
    if let Some(pic) = crate::services::agent_metrics::portrait(p) {
        f.icons
            .push(IconItem::raster(pic, [px, py, size, size], 1., [0.; 2]));
    } else {
        let side = size * 0.66;
        let offset = (size - side) * 0.5;
        f.surface(
            px + offset,
            py + offset,
            side,
            side,
            f.radius_md,
            f.border_w,
            tint(f, p, 0.1),
            tint(f, p, 0.45),
            0.,
            0.,
        );
        f.lucide_icon(
            if p == 2 { "terminal" } else { "activity" },
            ink(f, p),
            px + size * 0.29,
            py + size * 0.29,
            size * 0.42,
        );
    }
    let start = px + size + 5. * u;
    let right = x + w - 24. * u;
    let width = (right - start) * 0.46;
    let left = right - width;
    let name_w = left - start - 5. * u;
    let line = (h * 0.42).min(23. * u);
    let mid = y + h * 0.5;
    let col = ink(f, p);
    aligned_label(
        f,
        [start, mid - line, name_w, line],
        PROVIDERS[p],
        (line * 0.72).min(16. * u),
        true,
        TextAlign::Left,
    );
    f.texts.last_mut().unwrap().color = col;
    let plan = if p == 1 && name_w < 125. * u {
        "Google AI Pro"
    } else {
        PLANS[p]
    };
    aligned_label(
        f,
        [start, mid, name_w, line],
        plan,
        git_font_size(plan, name_w, 11.5 * u).min(line * 0.67),
        false,
        TextAlign::Left,
    );
    let q = lowest(control, p, lang);
    let font = (line * 0.7).min(15. * u);
    let value_w = label_width(&q.value, font) + 3. * u;
    let scope_w = width - value_w;
    let scope_font = git_font_size(q.name, scope_w, 11. * u);
    if scope_font < 9. * u {
        aligned_label(
            f,
            [left, mid - line, width, line * 0.82],
            q.name,
            git_font_size(q.name, width, 10. * u),
            false,
            TextAlign::Right,
        );
        aligned_label(
            f,
            [left, mid - line * 0.22, width, line * 0.85],
            &q.value,
            font * 0.91,
            true,
            TextAlign::Right,
        );
    } else {
        aligned_label(
            f,
            [left, mid - line, scope_w, line],
            q.name,
            scope_font,
            false,
            TextAlign::Left,
        );
        aligned_label(
            f,
            [left, mid - line, value_w + scope_w, line],
            &q.value,
            font,
            true,
            TextAlign::Right,
        );
    }
    f.texts.last_mut().unwrap().color = col;
    let segments = 16;
    let step = width / segments as f32;
    for j in 0..segments {
        let amount = (q.left.unwrap_or_default() as f32 * 0.16 - j as f32).clamp(0., 1.);
        let bar = [
            left + j as f32 * step,
            mid + line * 0.64,
            step - 1.5 * u,
            (line * 0.26).max(2. * u),
        ];
        block(f, bar, tint(f, p, 0.15));
        block(
            f,
            [bar[0], bar[1], bar[2] * amount, bar[3]],
            tint(f, p, 0.95),
        );
    }
}

fn strip(f: &mut UiFrame<'_>, view: &Panel<'_>, rect: [f32; 4], grant: bool) {
    let Panel { control, lang, u } = *view;
    let [x, y, w, h] = rect;
    let (name, value, icon, p, target) = if grant {
        (
            lang.pick("API 혜택 크레딧", "API grant"),
            balance(control, lang),
            "gift",
            2,
            Page::Billing,
        )
    } else {
        (
            lang.pick("웹 실행", "Web runs"),
            web(control, lang),
            "globe",
            1,
            Page::Outcomes,
        )
    };
    if grant {
        f.surface(
            x,
            y,
            w,
            h,
            f.radius_sm,
            f.border_w,
            tint(f, p, 0.065),
            tint(f, p, 0.17),
            0.,
            0.,
        )
    }
    link(f, rect, target, u);
    let side = (h * 0.53).min(17. * u);
    let pad = 10. * u;
    f.lucide_icon(icon, ink(f, p), x + pad, y + (h - side) * 0.5, side);
    let left = x + side + pad + 6. * u;
    let width = x + w - left - 23. * u;
    let size = (h * 0.45).min(13. * u);
    let name_w = label_width(name, size) + 4. * u;
    aligned_label(f, [left, y, name_w, h], name, size, true, TextAlign::Left);
    let val_w = width - name_w;
    let val_size =
        git_font_size(&value, val_w, if grant { 14. * u } else { 12. * u }).min(h * 0.52);
    aligned_label(
        f,
        [left + name_w, y, val_w, h],
        &value,
        val_size,
        grant,
        TextAlign::Right,
    );
    if grant {
        let c = ink(f, 2);
        f.texts.last_mut().unwrap().color = c;
        if let Some(date) = control
            .report
            .as_deref()
            .filter(|r| !r.credit.locked)
            .and_then(|r| r.credit.expiry.as_deref())
        {
            let date = format!(
                "{} {}",
                date.get(5..).unwrap_or(date).replace('-', "/"),
                lang.pick("만료", "exp.")
            );
            let room = val_w - label_width(&value, val_size) - 8. * u;
            if room >= label_width(&date, 11. * u) {
                aligned_label(
                    f,
                    [left + name_w, y, room, h],
                    &date,
                    11. * u,
                    false,
                    TextAlign::Center,
                );
            }
        }
    }
}

pub(super) fn draw(f: &mut UiFrame<'_>, view: &Panel<'_>, [x, y, w, h]: [f32; 4]) {
    let Panel { control, lang, u } = *view;
    let head = (h * 0.075).min(44. * u);
    let row_h = (h * 0.129).min(112. * u);
    let credit = (h * 0.08).min(59. * u);
    let web_h = (h * 0.088).min(62. * u);
    let pad = (16. * u).min(0.04 * w);
    let title = lang.pick("남은 한도", "Remaining limits");
    aligned_label(
        f,
        [x + pad, y, w * 0.6, head],
        title,
        (head * 0.54).min(15. * u),
        true,
        TextAlign::Left,
    );
    link(f, [x + w * 0.6, y, w * 0.4, head], Page::Quotas(None), u);
    aligned_label(
        f,
        [x + w * 0.6, y, w * 0.4 - 22. * u, head],
        lang.pick("전체 한도", "All limits"),
        (head * 0.5).min(12. * u),
        false,
        TextAlign::Right,
    );
    let mut top = y + head;
    let hr = f.theme.hairline_border;
    for p in 0..3 {
        if p > 0 {
            block(f, [x + pad, top, w - 2. * pad, f.scale], hr)
        }
        provider(f, view, p, [x, top, w, row_h]);
        top += row_h;
        if p == 0 {
            strip(f, view, [x + pad, top, w - pad * 2., credit * 0.83], true);
            top += credit;
        }
    }
    let bottom = y + h - web_h;
    block(f, [x, top, w, f.scale], hr);
    trend(f, control, lang, [x, top, w, bottom - top], u);
    block(f, [x, bottom, w, f.scale], hr);
    strip(f, view, [x, bottom, w, web_h], false);
}
