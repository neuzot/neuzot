use super::*;

fn red() -> Color {
    Color::rgba(1., 0., 0., 1.)
}
fn pair() -> [ModelValue; 2] {
    [
        ModelValue {
            value: 1.,
            color: red(),
        },
        ModelValue {
            value: 2.,
            color: Color::rgba(0., 1., 0., 1.),
        },
    ]
}
fn alpha(p: &Pixmap, x: u32, y: u32) -> u8 {
    p.pixel(x, y).unwrap().alpha()
}

#[test]
fn sparkline_has_gaps_and_handles_single_samples() {
    let mut p = Pixmap::new(100, 40).unwrap();
    sparkline::draw(&mut p, &[2., 2., f64::NAN, 2., 2.], red());
    assert!(alpha(&p, 10, 20) > 0);
    assert_eq!(alpha(&p, 50, 20), 0);
    sparkline::draw(&mut p, &[0.], red());
    assert!(alpha(&p, 50, 20) > 0);
    assert_eq!(alpha(&p, 10, 20), 0);
}

#[test]
fn area_uses_zero_baseline_and_replaces_previous_window() {
    let mut p = Pixmap::new(100, 40).unwrap();
    area::draw(&mut p, &[0., 10.], red());
    assert_eq!(alpha(&p, 10, 10), 0);
    assert!((1..100).contains(&alpha(&p, 80, 30)));
    let image = raster(&p).unwrap();
    assert_eq!((image.width(), image.height()), (100, 40));
    area::draw(&mut p, &[0., 0.], red());
    assert_eq!(alpha(&p, 80, 30), 0);
}

#[test]
fn costs_preserve_row_order_and_ratio() {
    let mut p = Pixmap::new(100, 40).unwrap();
    bar::draw(&mut p, &pair());
    assert!(alpha(&p, 49, 10) > 0);
    assert_eq!(alpha(&p, 51, 10), 0);
    assert!(alpha(&p, 99, 30) > 0);
}

#[test]
fn donut_starts_at_top_and_keeps_center_clear() {
    let mut p = Pixmap::new(120, 100).unwrap();
    donut::draw(&mut p, &pair());
    assert_eq!(alpha(&p, 60, 50), 0);
    assert_eq!(p.pixel(102, 50).unwrap().red(), 255);
    assert_eq!(p.pixel(60, 92).unwrap().green(), 255);
    donut::draw(&mut p, &pair()[..1]);
    assert_eq!(p.pixel(60, 92).unwrap().red(), 255);
}

#[test]
fn subpixel_runs_remain_visible_at_fractional_and_trailing_edges() {
    let mut p = Pixmap::new(400, 100).unwrap();
    let run = |start, end| timeline::Run {
        lane: 0,
        start,
        end: Some(end),
        color: red(),
    };
    timeline::draw(
        &mut p,
        0..86_400,
        2,
        &[run(42, 258), run(1_000, 1_001), run(86_399, 86_400)],
    );
    assert_eq!(alpha(&p, 0, 25), 255);
    assert_eq!(alpha(&p, 5, 25), 255);
    assert_eq!(alpha(&p, 399, 25), 255);
    assert_eq!(alpha(&p, 399, 75), 0);
}

#[test]
fn runs_clip_before_converting_large_timestamps() {
    let mut p = Pixmap::new(100, 40).unwrap();
    let t = u64::MAX - 100;
    let run = timeline::Run {
        lane: 0,
        start: t - 10,
        end: Some(t + 20),
        color: red(),
    };
    timeline::draw(
        &mut p,
        t..t + 100,
        2,
        &[
            run,
            timeline::Run {
                lane: 1,
                start: t + 70,
                end: None,
                ..run
            },
        ],
    );
    assert!(alpha(&p, 0, 10) > 0);
    assert_eq!(alpha(&p, 21, 10), 0);
    assert_eq!(alpha(&p, 69, 30), 0);
    assert!(alpha(&p, 99, 30) > 0);
}

#[test]
fn heatmap_separates_missing_idle_and_peak_hours() {
    let mut p = Pixmap::new(240, 20).unwrap();
    let mut day = [None; 24];
    day[1] = Some(0);
    day[23] = Some(100);
    heatmap::draw(&mut p, &[day], red());
    assert_eq!(alpha(&p, 5, 10), 0);
    assert!((1..50).contains(&alpha(&p, 15, 10)));
    assert_eq!(alpha(&p, 235, 10), 255);
}

#[test]
fn empty_inputs_clear_reused_buffers() {
    let mut p = Pixmap::new(1, 1).unwrap();
    let bad = ModelValue {
        value: f64::INFINITY,
        color: red(),
    };
    for i in 0..6 {
        p.fill(tiny_skia::Color::WHITE);
        match i {
            0 => sparkline::draw(&mut p, &[], red()),
            1 => area::draw(&mut p, &[-1.], red()),
            2 => bar::draw(&mut p, &[bad]),
            3 => donut::draw(&mut p, &[bad]),
            4 => timeline::draw(&mut p, 0..0, 0, &[]),
            _ => heatmap::draw(&mut p, &[], red()),
        }
        assert_eq!(alpha(&p, 0, 0), 0);
    }
}
