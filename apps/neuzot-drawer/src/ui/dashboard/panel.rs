use super::metrics::{agent_name, short};
use super::*;
use crate::services::agent_metrics::{CODEX, local_clock};

pub(super) struct Panel<'a> {
    pub control: &'a ControlState,
    pub lang: UiLanguage,
    pub u: f32,
}

pub(super) fn tint(f: &UiFrame<'_>, i: usize, alpha: f32) -> [f32; 4] {
    let [r, g, b] = pigment(i, f.theme.is_light > 0.5);
    crate::theme::srgb_hex_to_linear(r, g, b, alpha)
}

pub(super) fn ink(f: &UiFrame<'_>, i: usize) -> glyphon::Color {
    let [r, g, b] = pigment(i, f.theme.is_light > 0.5);
    glyphon::Color::rgb(r, g, b)
}

// Chrome inherits shell overrides; keep tint()/ink() for metric series and status.
fn chrome_accent(f: &UiFrame<'_>, weight: f32) -> [f32; 4] {
    let mut accent = f.theme.accent;
    accent[3] *= weight;
    accent
}

pub(super) fn block(f: &mut UiFrame<'_>, [x, y, w, h]: [f32; 4], color: [f32; 4]) {
    if w > 0. && h > 0. {
        f.surface(x, y, w, h, 0., 0., color, [0.; 4], 0., 0.)
    }
}

pub(super) fn icon(m: Metric) -> &'static str {
    match m {
        Metric::Tokens => "chart-line",
        Metric::Rate => "activity",
        Metric::Cost => "chart-bar",
        Metric::Share => "chart-pie",
        Metric::Runs => "history",
        Metric::Hours => "grid-dots",
    }
}

pub(super) fn icon_button(
    f: &mut UiFrame<'_>,
    rect: [f32; 4],
    glyph: &'static str,
    action: ClickAction,
    active: bool,
    u: f32,
) {
    let [x, y, w, h] = rect;
    let side = (18. * u).min(0.6 * w.min(h));
    let hover = f.hover_factor(action, false);
    let border = if active {
        chrome_accent(f, 0.85)
    } else {
        f.theme.hairline_border
    };
    let fill = if active || hover > 0. {
        f.theme.bg_surface_high
    } else {
        [0.; 4]
    };
    f.surface(x, y, w, h, f.radius_sm, f.border_w, fill, border, 0., hover);
    let col = if active || hover > 0. {
        f.theme.text_primary
    } else {
        f.theme.text_secondary
    };
    f.lucide_icon(glyph, col, x + (w - side) * 0.5, y + (h - side) * 0.5, side);
    if active {
        block(
            f,
            [x + w * 0.36, y + h - 3. * u, w * 0.28, 2. * u],
            chrome_accent(f, 1.),
        );
    }
    f.hitbox_px(x, y, w, h, action);
}

impl Panel<'_> {
    fn heading(&self, f: &mut UiFrame<'_>, [x, y, w, h]: [f32; 4]) {
        let Self { control, lang, u } = *self;
        let back = h.min(w / 7.);
        icon_button(
            f,
            [x, y, back, h],
            "chevron-left",
            ClickAction::CloseDashboard,
            false,
            u,
        );
        let pw = (50. * u).min(w * 0.17);
        let wide = w >= 340. * u;
        let title = if wide {
            lang.pick("에이전트 대시보드", "Agent dashboard")
        } else {
            lang.pick("에이전트", "Agents")
        };
        aligned_label(
            f,
            [x + back + 8. * u, y, w - back * 2. - pw * 2. - 16. * u, h],
            title,
            if wide { 16. * u } else { 13. * u },
            true,
            TextAlign::Left,
        );
        let right = x + w - back;
        for (i, week) in [false, true].into_iter().enumerate() {
            button(
                f,
                [right - 5. * u - (2 - i) as f32 * pw, y, pw, h],
                period(week, lang),
                ClickAction::DashboardPeriod(week),
                11. * u,
                week == control.dashboard_week,
            );
        }
        icon_button(
            f,
            [right, y, back, h],
            "git-branch",
            ClickAction::DashboardPage(Page::Status),
            false,
            u,
        );
    }

    fn agent(&self, f: &mut UiFrame<'_>, lane: usize, [x, y, w, h]: [f32; 4]) {
        let Self { control, lang, u } = *self;
        let report = current(control);
        let stats = report.map(|r| &r.agents[lane]);
        let name = agent_name(lane, lang);
        let backend = if lane == CODEX { "GPT" } else { "AGY" };
        let compact = w < 225. * u;
        let pix = h
            .min(if compact { w * 0.49 } else { w * 0.48 })
            .min(142. * u);
        let px = x + 3. * u;
        // Both approved 256px cutouts keep their native padding. Align their feet.
        let py = y + (h - pix) * 0.5 + if lane == NEON { -13. } else { 10. } * pix / 256.;
        if let Some(pic) = crate::services::agent_metrics::portrait(lane) {
            f.icons
                .push(IconItem::raster(pic, [px, py, pix, pix], 1., [0.; 2]));
        }
        let left = px + pix + 2. * u;
        let width = (x + w - left - 6. * u).max(1.);
        let label = if width < 96. * u {
            name.into()
        } else {
            format!("{name} · {backend}")
        };
        let line = (h / 5.).min(23. * u);
        let model = stats
            .filter(|s| !s.model.is_empty())
            .map_or(backend, |s| s.model.as_str());
        let room = width / (10. * u) >= model.chars().count() as f32 * 0.67;
        let show_model = h >= 82. * u && (model != backend || width < 96. * u);
        let top = y + h * 0.5 - line * if show_model { 1.85 } else { 1.35 };
        let size = if compact { 11. } else { 14. };
        aligned_label(
            f,
            [left, top, width, line],
            &label,
            size * u,
            true,
            TextAlign::Left,
        );
        let color = ink(f, lane);
        f.texts.last_mut().unwrap().color = color;
        if show_model {
            aligned_label(
                f,
                [left, top + line, width, line],
                if room { model } else { backend },
                10. * u,
                false,
                TextAlign::Left,
            );
        }
        let row = top + line * if show_model { 2. } else { 1. };
        let value = match stats {
            Some(a) if a.available && a.tokens != 0 => short(a.tokens),
            Some(a) if a.available => "0".to_string(),
            Some(_) => "—".to_string(),
            None => "…".to_string(),
        };
        let amount = if compact || width < 100. * u {
            value
        } else {
            format!("{value} {}", lang.pick("토큰", "tokens"))
        };
        aligned_label(
            f,
            [left, row, width, line],
            &amount,
            if compact { 10. * u } else { 12. * u },
            true,
            TextAlign::Left,
        );
        let ratio = report
            .filter(|r| r.tokens() > 0)
            .map_or(0., |r| r.agents[lane].tokens as f32 / r.tokens() as f32);
        let step = (width / 12.).min(10. * u);
        for i in 0..12 {
            let c = if (i as f32) < (ratio * 12.).round().max(if ratio > 0. { 1. } else { 0. }) {
                tint(f, lane, 0.96)
            } else {
                tint(f, lane, 0.16)
            };
            block(
                f,
                [
                    left + i as f32 * step,
                    row + line + u,
                    step * 0.67,
                    step.min(5. * u),
                ],
                c,
            );
        }
    }

    fn navigation(&self, f: &mut UiFrame<'_>, [x, y, w, h]: [f32; 4], vertical: bool) {
        let Self { control, u, .. } = *self;
        let count = 7.;
        for i in 0..7 {
            let (page, glyph) = if i == 0 {
                (Page::Overview, "layout-grid")
            } else {
                let m = Metric::ALL[i - 1];
                (Page::Chart(m), icon(m))
            };
            let active = control.dashboard_page == page;
            let rect = if vertical {
                let side = (w - 22. * u).min(h / count - 5. * u);
                let cy = y + (i as f32 + 0.5) * h / count;
                let gap = w - side;
                for j in 0..3 {
                    block(
                        f,
                        [
                            x + side + gap * (j as f32 + 0.2) / 3.,
                            cy,
                            gap / 6.,
                            f.scale,
                        ],
                        if active {
                            chrome_accent(f, 0.85)
                        } else {
                            f.theme.hairline_border
                        },
                    );
                }
                [x, cy - side / 2., side, side]
            } else {
                let cell = w / count;
                [x + i as f32 * cell + u, y, cell - 2. * u, h]
            };
            icon_button(f, rect, glyph, ClickAction::DashboardPage(page), active, u);
        }
    }

    fn footer(&self, f: &mut UiFrame<'_>, [x, y, w, h]: [f32; 4]) {
        let Self { control, lang, u } = *self;
        let report = current(control);
        let label = if let Some(r) = report {
            let msg = if r.partial {
                lang.pick("일부 기록 누락", "Partial data")
            } else if r.agents.iter().all(|a| !a.available) {
                lang.pick("로컬 기록 없음", "No local data")
            } else {
                lang.pick("5초 갱신", "5s refresh")
            };
            format!("{}  ·  {msg}", local_clock(r.now))
        } else {
            lang.pick("사용량 집계 중…", "Loading usage…").into()
        };
        let color = if report.is_some_and(|r| r.partial) {
            tint(f, 2, 1.)
        } else {
            tint(f, 1, 1.)
        };
        block(
            f,
            [x + 4. * u, y + (h - 5. * u) * 0.5, 5. * u, 5. * u],
            color,
        );
        aligned_label(
            f,
            [x + 15. * u, y, w * 0.6 - 15. * u, h],
            &label,
            10. * u,
            false,
            TextAlign::Left,
        );
        let ww = (110. * u).min(w * 0.40);
        button(
            f,
            [x + w - ww, y, ww, h],
            page_title(Page::Status, lang),
            ClickAction::DashboardPage(Page::Status),
            11. * u,
            false,
        );
    }
}

pub(super) fn draw(
    f: &mut UiFrame<'_>,
    control: &ControlState,
    lang: UiLanguage,
    [x, y, w, h]: [f32; 4],
    ui: f32,
) {
    let u = (f.scale * ui)
        .min(w / 300.)
        .min(h / 390.)
        .max(0.8 * f.scale);
    let view = Panel { control, lang, u };
    let vertical = w >= 460. * u && h >= 470. * u;
    let rail = if vertical { 62. * u } else { 0. };
    let header = (34. * u).min(h * 0.12);
    let foot = if h >= 395. * u { 32. * u } else { 0. };
    let nav = if vertical {
        0.
    } else {
        (36. * u).min(h * 0.12)
    };
    let gap = 8. * u;
    let top = y + header + gap;
    let left = x + rail;
    let width = w - rail;
    let height = (h - header - nav - foot - gap * 2.).clamp(0., 960. * u);
    let hero = (height * 0.21).min(168. * u).min(width * 0.38);
    view.heading(f, [x, y, w, header]);
    let border = f.theme.hairline_border;
    f.surface(
        left,
        top,
        width,
        height,
        f.radius_md,
        f.border_w,
        f.theme.bg_elevated,
        border,
        0.,
        0.,
    );
    if vertical {
        view.navigation(f, [x, top, rail, height], true);
    } else {
        view.navigation(f, [x, top + height + gap, w, nav], false);
    }
    if hero >= 48. * u {
        block(
            f,
            [left + width * 0.5, top + hero * 0.15, f.scale, hero * 0.7],
            border,
        );
        for lane in [ASTRA, NEON] {
            view.agent(
                f,
                lane,
                [left + lane as f32 * width * 0.5, top, width * 0.5, hero],
            );
        }
        block(f, [left, top + hero, width, f.scale], border);
    }
    let body = [left, top + hero, width, height - hero];
    match control.dashboard_page {
        Page::Overview => {
            let [left, top, width, height] = body;
            let used = limits::summary(f, control, lang, body, u);
            view.overview(f, [left, top + used, width, height - used]);
        }
        Page::Chart(m) => view.detail(f, m, body),
        Page::Status | Page::Activity | Page::Limits => unreachable!(),
    }
    if foot > 0. {
        view.footer(f, [x, top + height + gap + nav, w, foot]);
    }
}
