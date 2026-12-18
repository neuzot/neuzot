use super::*;
use std::{fs::OpenOptions, io::Write};
pub(super) struct Fixture(pub(super) PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn fixture() -> Fixture {
    let name = format!(
        "drawer-usage-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    );
    let dir = std::env::temp_dir().join(name);
    fs::create_dir(&dir).unwrap();
    Fixture(dir)
}

#[test]
fn append_only_scan_deduplicates_and_prices_without_counting_reasoning_twice() {
    let fixture = fixture();
    let root = fixture.0.join("sessions");
    let path = root.join("2026/12/14/events.jsonl");
    let rates = fixture.0.join("rates.json");
    let no_agy = fixture.0.join("missing");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&rates,r#"{"document":{"test-gpt":{"input_cost_per_token":1,"cache_read_input_token_cost":0.5,"output_cost_per_token":2}}}"#).unwrap();
    let header = r#"{"timestamp":"2026-12-14T12:31:10.037Z","type":"event_msg","payload":{"type":"task_started","turn_id":"x"}}
{"timestamp":"2026-12-14T12:31:11Z","type":"turn_context","payload":{"model":"test-gpt","note":"ignored"}}
{"timestamp":"2026-12-14T12:31:12Z","type":"response_item","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":666}}}}"#;
    let event = r#"{"timestamp":"2026-12-14T12:31:13Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1000,"cached_input_tokens":305,"output_tokens":120,"total_tokens":1120},"last_token_usage":{"input_tokens":100,"cached_input_tokens":30,"output_tokens":60,"reasoning_output_tokens":9,"total_tokens":160}}}}"#;
    let tail = r#"{"timestamp":"2026-12-14T12:31:27Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1100,"cached_input_tokens":350,"output_tokens":150,"total_tokens":1250}}}}"#;
    fs::write(
        &path,
        format!("{header}\n{event}\n{event}\n{}", &tail[..50]),
    )
    .unwrap();
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-14T12:31:40Z")
        .unwrap()
        .timestamp() as u64;
    let mut monitor = Monitor::default();
    let mut sample = || monitor.collect(&root, &no_agy, &rates, Query::default(), now);
    let report = sample();
    assert_eq!(report.tokens(), 160);
    assert_eq!(report.cost(), Some(205.));
    assert_eq!(report.rate[60], 1.);
    assert_eq!(report.agents[ASTRA].model, "test-gpt");
    assert_eq!(report.agents[ASTRA].tokens, 160);
    assert_eq!(report.agents[ASTRA].runs, 1);
    assert_eq!(report.runs[0].lane, ASTRA);
    assert!(!report.agents[NEON].available);
    assert!(report.pictures.charts.iter().all(Option::is_some));
    load_portraits();
    assert!(portrait(ASTRA).is_some() && portrait(NEON).is_some());
    let mut writer = OpenOptions::new().append(true).open(&path).unwrap();
    writeln!(writer, "{}", &tail[50..]).unwrap();
    writeln!(writer,r#"{{"timestamp":"2026-12-14T12:31:30Z","type":"event_msg","payload":{{"type":"task_complete","turn_id":"x"}}}}"#).unwrap();
    for _ in 0..2 {
        let updated = sample();
        assert_eq!(updated.trend.last(), Some(&290));
        assert_eq!(updated.rate[60], 1.5);
        assert_eq!(updated.cost(), Some(342.5));
        assert_eq!(updated.hours().iter().sum::<u32>(), 2);
        assert_eq!(updated.runs[0].end, now - 10);
    }
    fs::write(&path, b"corrupt\n").unwrap();
    assert_eq!(sample().tokens(), 0);
}

#[test]
fn hourly_events_span_local_midnight_and_exclude_the_future() {
    let now = 1_790_000_000;
    let mut report = Report::new(now, Query::default());
    let mut history = History::default();
    for age in [-1i64, 0, 59, 60, 3600, 86400, 86400 * 5, 86400 * 8] {
        history.events.push(Event {
            at: (now as i64 - age) as u64,
            model: "unknown".into(),
            counts: Counts {
                output: 60,
                ..Default::default()
            },
        });
    }
    report.include(
        ASTRA,
        &history,
        &pricing::Prices::default(),
        &mut HashMap::new(),
    );
    report.finish();
    assert_eq!(report.tokens(), 240);
    assert_eq!(report.rate[60], 2.);
    assert_eq!(report.trend[22..], [60, 180]);
    assert_eq!(report.hours().iter().sum::<u32>(), 6);
    assert_eq!(report.heat[1].iter().flatten().sum::<u32>(), 1);
    assert_eq!(report.cost(), None);
    let mut week = Report::new(
        now,
        Query {
            week: true,
            light: true,
        },
    );
    week.include(
        ASTRA,
        &history,
        &pricing::Prices::default(),
        &mut HashMap::new(),
    );
    assert_eq!(week.tokens(), 360);
    assert_eq!(week.trend.len(), 56);
    assert_eq!(week.rate, report.rate);
}

#[test]
fn corrupt_database_and_unsupported_price_table_do_not_hide_codex_usage() {
    let dir = fixture();
    let night = dir.0.join("sessions/2026/12/15");
    let agy = dir.0.join("conversations");
    fs::create_dir_all(&night).unwrap();
    fs::create_dir_all(&agy).unwrap();
    fs::write(agy.join("invalid.db"), b"corrupt").unwrap();
    let rates = dir.0.join("rates.json");
    fs::write(&rates, "[]").unwrap();
    fs::write(night.join("events.jsonl"), concat!(
        r#"{"type":"turn_context","timestamp":"2026-12-15T12:00:00Z","payload":{"model":"demo"}}"#, "\n",
        r#"{"type":"event_msg","timestamp":"2026-12-15T12:00:01Z","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":900,"output_tokens":60}}}}"#, "\n"
    )).unwrap();
    let now = chrono::DateTime::parse_from_rfc3339("2026-12-15T12:00:04Z")
        .unwrap()
        .timestamp() as u64;
    let report =
        Monitor::default().collect(&dir.0.join("sessions"), &agy, &rates, Query::default(), now);
    assert!(report.partial);
    assert_eq!(report.tokens(), 960);
    assert_eq!(report.rate[60], 1.);
    assert_eq!(report.cost(), None);
    assert!(report.pictures.charts[Metric::Share as usize].is_some());
    assert!(report.pictures.charts[Metric::Cost as usize].is_none());
}

#[test]
fn missing_files_are_not_a_zero_bill_or_activity() {
    let root = fixture();
    let missing = root.0.join("absent");
    let report = Monitor::default().collect(
        &missing,
        &missing,
        &missing,
        Query::default(),
        1_790_000_000,
    );
    assert_eq!(report.cost(), None);
    assert!(report.pictures.charts.iter().all(Option::is_none));
    assert!(report.heat.iter().flatten().all(Option::is_none));
}

#[test]
fn local_cost_separates_providers_and_prices_each_event_before_bucketing() {
    let fixture = fixture();
    let rates = fixture.0.join("rates.json");
    fs::write(&rates,r#"{"document":{"shared":{"input_cost_per_token":1,"cache_read_input_token_cost":0.5,"cache_creation_input_token_cost":2,"output_cost_per_token":3,"output_cost_per_token_above_128k_tokens":5}}}"#).unwrap();
    let mut prices = pricing::Prices::default();
    prices.refresh(&rates);
    let now = 1_790_000_000;
    let mut r = Report::new(now, Query::default());
    let mut seen = HashMap::new();
    let history = |name: &str, age: u64, input: u64| History {
        events: vec![Event {
            at: now - age,
            model: name.into(),
            counts: Counts {
                input,
                read: 4,
                write: 3,
                output: 2,
            },
        }],
        ..Default::default()
    };
    r.include(ASTRA, &history("shared", 3599, 10), &prices, &mut seen);
    r.include(NEON, &history("shared", 3600, 128000), &prices, &mut seen);
    assert_eq!(r.agents[ASTRA].cost, Some(24.));
    assert_eq!(r.agents[NEON].cost, Some(128018.));
    assert_eq!(r.cost_trend[23], [Some(24.), Some(0.)]);
    assert_eq!(r.cost_trend[22], [Some(0.), Some(128018.)]);
    assert_eq!(r.type_tokens, [128010, 8, 6, 4]);
    assert_eq!(r.type_costs, Some([128010., 4., 12., 16.]));
    assert_eq!(r.cost(), Some(128042.));
    r.include(NEON, &history("unpriced", 1, 10), &prices, &mut seen);
    assert_eq!(r.agents[ASTRA].cost, Some(24.));
    assert_eq!(r.agents[NEON].cost, None);
    assert_eq!(r.cost_trend[23], [Some(24.), None]);
    assert_eq!(r.type_costs, None);
    assert_eq!(r.cost(), None);
}
