use super::*;
use crate::{
    services::agent_metrics::sample_report,
    theme::{Theme, ThemeMode},
};

fn sample() -> ControlState {
    let mut c = ControlState::new();
    let mut r = sample_report();
    r.analytics.series = vec![[1, 2, 3, 4]; 12];
    r.analytics.available = [true; 4];
    r.analytics.read_at = r.now;
    r.analytics.types = [12, 24, 36, 48];
    r.analytics.models = vec![("a".repeat(100), 60), ("b".into(), 40), ("c".into(), 20)];
    r.analytics.runs = Some([[10, 2, 1, 1]; 6]);
    for q in &mut r.analytics.limits {
        q.checked_at = r.now - 60;
        q.reset_at = Some(r.now + 3600);
        q.remaining = Some(83.85);
    }
    r.credit.total = Some(7500);
    r.credit.remaining = Some(989);
    r.credit.expiry = Some("2027-01-12".into());
    r.credit.updated_at = r.now - 100;
    c.report = Some(Box::new(r));
    c
}

#[test]
fn locked_vault_hides_credit_values_and_estimates_never_debit_balance() {
    let mut c = sample();
    c.dashboard_page = Page::Billing;
    let rows = accessible(&c, UiLanguage::En);
    assert!(rows.iter().any(|r| r.value == "$9.89 / $75.00"));
    assert!(rows.iter().any(|r| r.value == "$65.11"));
    assert!(rows.iter().any(|r| r.value == "≈ US$5.00"));
    c.report.as_mut().unwrap().credit.locked = true;
    let rows = accessible(&c, UiLanguage::En);
    assert!(rows.iter().any(|r| r.value == "Vault locked"));
    assert!(
        !rows
            .iter()
            .any(|r| r.value.contains("$9.89") || r.value.contains("2027"))
    );
}

#[test]
fn distinguish_pending_exhausted_missing_and_filtered_quotas() {
    let mut c = sample();
    c.dashboard_page = Page::Quotas(Some(2));
    let r = c.report.as_mut().unwrap();
    r.analytics.limits[6].remaining = None;
    r.analytics.limits[7].remaining = Some(0.);
    r.analytics.limits[8].reset_at = Some(r.now);
    assert_eq!(window(&c, 6).0, None);
    assert_eq!(window(&c, 7).0, Some(0.));
    assert!(window(&c, 8).2);
    assert_eq!(window(&c, 8).0, None);
    let rows = accessible(&c, UiLanguage::Ko);
    assert!(rows.iter().any(|r| r.value == "확인 대기"));
    assert!(!rows.iter().any(|r| r.key.contains("Gemini")));
}

#[test]
fn native_views_keep_controls_and_text_inside_the_panel() {
    let mut c = sample();
    for (lang, mode) in [
        (UiLanguage::Ko, ThemeMode::Dark),
        (UiLanguage::En, ThemeMode::Light),
    ] {
        let theme = Theme::from_mode(mode);
        for page in [
            Page::Usage,
            Page::Quotas(None),
            Page::Quotas(Some(1)),
            Page::Billing,
            Page::Outcomes,
        ] {
            c.dashboard_page = page;
            for (w, h) in [(240., 258.), (324., 456.), (460., 756.), (560., 960.)] {
                let mut f = UiFrame::new(1., &theme, None);
                draw(&mut f, &c, lang, [0., 0., w, h], 1., page);
                assert!(
                    f.texts.iter().all(|t| t.left >= 0.
                        && t.top >= 0.
                        && t.left + t.width <= w + 0.1
                        && t.top + t.height <= h + 0.1),
                    "{page:?} {w}×{h}"
                );
                assert!(f.hitboxes.iter().all(|t| t.x >= 0.
                    && t.y >= 0.
                    && t.x + t.w <= w + 0.1
                    && t.y + t.h <= h + 0.1));
                let target = match page {
                    Page::Usage => Page::Local,
                    Page::Quotas(_) => Page::Limits,
                    Page::Billing => Page::Chart(Metric::Cost),
                    Page::Outcomes => Page::Activity,
                    _ => unreachable!(),
                };
                assert!(
                    f.hitboxes
                        .iter()
                        .any(|hit| hit.action == ClickAction::DashboardPage(target))
                );
            }
        }
    }
}

#[test]
fn overview_scopes_selected_bars_and_keeps_snapshots_independent() {
    let mut c = sample();
    let lang = UiLanguage::Ko;
    let r = c.report.as_mut().unwrap();
    r.analytics.limits[6].remaining = Some(100.);
    r.analytics.limits[7].remaining = Some(100.);
    r.analytics.limits[8].remaining = Some(53.);
    let rows = overview::accessible(&c, lang);
    assert!(
        rows.iter()
            .any(|r| r.key == "OpenCode" && r.value.contains("월간 53%"))
    );
    assert!(rows.iter().any(|r| r.key == "OpenAI" && r.value == "36"));
    assert!(
        rows.iter()
            .any(|r| r.key == "토큰 사용량" && r.value.ends_with("· 120"))
    );
    c.dashboard_bucket = Some(1);
    let rows = overview::accessible(&c, lang);
    assert!(
        rows.iter()
            .any(|r| r.key == "토큰 사용량" && r.value.ends_with("· 10"))
    );
    assert!(rows.iter().any(|r| r.key == "OpenAI" && r.value == "3"));
    c.dashboard_week = true;
    let rows = overview::accessible(&c, lang);
    assert!(rows.iter().any(|r| r.value == "$9.89 / $75.00"));
    assert!(rows.iter().any(|r| r.value.contains("월간 53%")));
    assert!(
        rows.iter()
            .any(|r| r.key == "토큰 사용량" && r.value == "…")
    );
}

#[test]
fn native_analytics_tabs_fit_both_navigation_layouts() {
    let mut c = sample();
    for (lang, mode) in [
        (UiLanguage::Ko, ThemeMode::Dark),
        (UiLanguage::En, ThemeMode::Light),
    ] {
        let theme = Theme::from_mode(mode);
        for (w, h, scale, ui) in [
            (240., 320., 1., 1.),
            (324., 640., 2., 1.1),
            (460., 470., 1., 1.),
            (1012., 1850., 1., 1.8),
        ] {
            for page in Page::MAIN {
                c.dashboard_page = page;
                let mut f = UiFrame::new(scale, &theme, None);
                panel::draw(&mut f, &c, lang, [0., 0., w * scale, h * scale], ui);
                for item in &f.texts {
                    assert!(
                        item.left >= 0.
                            && item.top >= 0.
                            && item.left + item.width <= w * scale + 0.1
                            && item.top + item.height <= h * scale + 0.1
                            && item.font_size > 0.,
                        "{page:?} {w}×{h} {}",
                        item.text
                    );
                }
                for b in &f.hitboxes {
                    assert!(
                        b.x >= 0.
                            && b.y >= 0.
                            && b.x + b.w <= w + 0.1
                            && b.y + b.h <= h + 0.1
                            && b.w > 0.
                            && b.h > 0.,
                        "{page:?} {w}×{h} {:?}",
                        b.action
                    );
                }
                let has = |a| f.hitboxes.iter().any(|b| b.action == a);
                for dest in Page::MAIN {
                    assert!(has(ClickAction::DashboardPage(dest)));
                }
                let periods = matches!(page, Page::Overview | Page::Usage | Page::Outcomes);
                assert_eq!(has(ClickAction::DashboardPeriod(true)), periods);
                if page == Page::Overview {
                    for p in 0..3 {
                        assert!(has(ClickAction::DashboardPage(Page::Quotas(Some(p)))))
                    }
                    for i in 0..12 {
                        assert!(has(ClickAction::DashboardBucket(i)))
                    }
                    for name in PROVIDERS {
                        assert!(f.texts.iter().any(|t| t.text == name));
                    }
                }
            }
        }
    }
}
