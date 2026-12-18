use super::*;
fn sample(left: f64, reset: u64) -> Option<Row> {
    Some(Row {
        remaining: Some(left),
        reset_at: Some(reset),
        ..Default::default()
    })
}
#[test]
fn waits_for_both_and_consumes_muted_recovery() {
    let mut b = Book::default();
    let ok = sample(0.4, 20);
    let empty = sample(0., 10);
    assert!(!b.observe(1, [empty, empty], 1));
    assert!(!b.observe(1, [ok, empty], 2));
    assert!(!b.observe(1, [None, ok], 3));
    assert!(b.observe(1, [ok, ok], 4));
    assert!(!b.observe(1, [ok, ok], 5));
    b.view.alerts = false;
    assert!(!b.observe(1, [empty, ok], 6));
    assert!(!b.observe(1, [ok, ok], 7));
    b.view.alerts = true;
    assert!(!b.observe(1, [ok, ok], 8));
}
#[test]
fn expired_startup_samples_never_trigger_probe_or_replay() {
    let mut b = Book::default();
    let past = sample(0., 1);
    b.observe(1, [past, past], 10);
    assert!(!b.expire(10));
    assert!(b.view.rows[2].pending);
    assert!(!b.observe(1, [sample(3., 20); 2], 11));
    b.observe(0, [sample(0., 12); 2], 11);
    assert!(!b.expire(12));
    assert_eq!(b.view.events(12).len(), 2);
    assert!(b.view.rows[0].remaining.is_none());
}
#[test]
fn codex_timestamp_and_raw_percent_survive_partial_tail() {
    let data=br#"junk
{"type":"event_msg","timestamp":"2026-12-01T00:00:00Z","payload":{"type":"token_count","rate_limits":{"limit_id":"codex","primary":{"window_minutes":300,"used_percent":99.6,"resets_at":1900000000},"secondary":{"window_minutes":10080,"used_percent":100}}}}
{"type":"event_msg","payload":"#;
    let (_, r) = codex::parse(data).unwrap();
    assert!(r[0].unwrap().remaining.unwrap() > 0.);
    assert_eq!(r[1].unwrap().remaining, Some(0.));
    assert_eq!(r[1].unwrap().reset_at, None);
}
