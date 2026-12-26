use super::super::tests::fixture;
use super::*;

fn scope() -> usage::Scope {
    usage::Scope {
        roots: [
            vec!["/profiles/other".into()],
            vec!["/profiles/openai-api".into()],
            vec!["a".into(), "b".into()],
            vec!["a".into(), "b".into()],
        ],
        expects_files: [true; 4],
    }
}

#[test]
fn rolling_day_routes_and_merges_linked_replicas_without_counting_reasoning() {
    let dir = fixture();
    let base = &dir.0;
    fs::write(
        base.join("usage-scan-cache-v18.json"),
        r#"{
        "version":18, "models":["gpt"], "files":{
          "/profiles/openai-api/foo":{"p":"codex","r":[
            [13600000,0,0,1,2,3,4,4,"a",null,0,null],
            [100000000,0,0,100,0,0,0,0,"b",null,0,null]]},
          "/profiles/other/foo":{"p":"codex","r":[
            [13599999,0,0,100,0,0,0,0,"c",null,0,null],
            [99999999,0,0,10,0,0,0,0,"d",null,0,null]]}}}"#,
    )
    .unwrap();
    fs::write(
        base.join("usage-antigravity-cache-v1.json"),
        r#"{
        "version":1, "strings":["unknown","gemini"], "databases":{
            "a":{"c":[[90000000,0,0,1,0,0,2,0,null,10,1,1,["x"]],
                      [90000000,0,0,0,8,2,0,0,null,10,1,1,["y"]]]},
            "b":{"c":[[13600001,1,0,3,8,0,1,1,null,10,4,2,["x","y"]]]}}}"#,
    )
    .unwrap();
    fs::write(
        base.join("usage-opencode-cache-v1.json"),
        r#"{
        "version":1,"strings":["model"],"databases":{
            "a":{"r":[[99999999,0,null,0,1,1,1,1,1,null,"d"]]}}}"#,
    )
    .unwrap();
    let mut scans = Default::default();
    let day = records::day(base, &mut scans, 100_000_000, &scope());
    assert!(!day.partial);
    assert_eq!(day.available, [true; 4]);
    assert_eq!(day.series.len(), 12);
    assert_eq!(day.series[0], [0, 10, 15, 0]);
    assert_eq!(day.series[11], [10, 0, 0, 4]);
    assert_eq!(day.types, [15, 11, 6, 7]);
    assert_eq!(day.models[0], ("gpt".into(), 20));
    assert_eq!(day.models[1], ("gemini".into(), 15));
    fs::remove_file(base.join("usage-antigravity-cache-v1.json")).unwrap();
    let day = records::day(base, &mut scans, 100_000_000, &scope());
    assert!(day.partial);
    assert_eq!(day.available, [true, true, false, true]);
    assert_eq!(day.series[0][2], 0);
}

#[test]
fn rolling_day_merges_request_keys_across_files_but_keeps_unkeyed_rows() {
    let dir = fixture();
    let base = &dir.0;
    fs::write(
        base.join("usage-scan-cache-v18.json"),
        r#"{"version":18, "models":["gpt"], "files":{
          "/profiles/other/a":{"p":"codex","r":[
            [13600000,0,0,4,2,5,1,0,"x",null,0,null],
            [13600000,0,0,1,0,0,0,0,null,null,0,null]]},
          "/profiles/other/b":{"p":"codex","r":[
            [13600000,0,0,2,8,3,7,0,"x",null,0,null],
            [13600000,0,0,1,0,0,0,0,null,null,0,null]]},
          "/profiles/other-inactive/b":{"p":"codex","r":[
            [13600000,0,0,500,0,0,0,0,"z",null,0,null]]}}}"#,
    )
    .unwrap();
    fs::write(
        base.join("usage-opencode-cache-v1.json"),
        r#"{"version":1,"strings":["model"],"databases":{
            "a":{"r":[[13600000,0,null,0,3,1,0,0,0,null,"x"]]},
            "b":{"r":[[13600000,0,null,0,1,5,0,0,0,null,"x"]]}}}"#,
    )
    .unwrap();
    let day = records::day(base, &mut Default::default(), 100_000_000, &scope());
    assert_eq!(day.available, [true, false, false, true]);
    assert_eq!(day.series[0], [26, 0, 0, 8]);
    assert_eq!(day.types, [9, 13, 5, 7]);
}

#[test]
fn calendar_week_crosses_year_and_excludes_unrelated_days() {
    let rows = ["2025-12-28", "2025-12-29", "2026-01-04", "2026-01-05"].map(|day| {
        serde_json::json!({
            "day":day, "provider":"codex", "model":"gpt", "sourcePath":"/openai-api/foo",
            "totals":{"uncachedInputTokens":1,"cachedInputTokens":2,"cacheCreationTokens":3,
                      "outputTokens":4,"reasoningTokens":3}
        })
    });
    let bytes = serde_json::to_vec(&serde_json::json!({
        "version":1,"entries":[{"summary":{
            "contractVersion":6,"readAt":"2026-01-04T07:00:00.123Z",
            "sinceDay":"2025-12-01","untilDay":"2026-01-04","sources":[
                {"fingerprint":{"provider":"codex","resolvedHomePath":"/openai-api/foo"},
                 "status":"ok","scannedFiles":1,"skippedFiles":0,"malformedRecords":0}
            ],"buckets":rows
        }}]
    }))
    .unwrap();
    let week = usage::decode(&bytes).unwrap().week;
    assert_eq!(week.available, [false, true, false, false]);
    assert_eq!(week.series.len(), 7);
    assert_eq!(week.series[0][1], 10);
    assert_eq!(week.series[6][1], 10);
    assert_eq!(week.types, [2, 4, 6, 8]);
}

#[test]
fn availability_follows_active_sources_even_if_scan_files_are_unchanged() {
    let dir = fixture();
    let base = dir.0.join("userdata");
    fs::create_dir(&base).unwrap();
    fs::write(
        base.join("usage-scan-cache-v18.json"),
        r#"{"version":18, "models":["gpt"], "files":{
            "/profiles/plan/a":{"p":"codex","r":[]},
            "/profiles/openai-api/a":{"p":"codex","r":[
                [13600000,0,0,7,0,0,0,0,"x",null,0,null]]}}}"#,
    )
    .unwrap();
    let mut cache = Cache {
        root: dir.0.clone(),
        ..Default::default()
    };
    for (status, expected) in [("ok", true), ("missing", false)] {
        let source = |provider: &str, path: &str, status: &str| {
            serde_json::json!({
                "fingerprint":{"provider":provider,"resolvedHomePath":path},
                "status":status,"scannedFiles":1,"skippedFiles":0,"malformedRecords":0
            })
        };
        let bytes = serde_json::to_vec(&serde_json::json!({
            "version":1,"entries":[{"summary":{
                "contractVersion":6,"readAt":"1970-01-02T03:46:40.000Z",
                "sinceDay":"1969-12-20","untilDay":"1970-01-02",
                "sources":[source("codex", "/profiles/plan", "ok"),
                           source("codex", "/profiles/openai-api", status),
                           source("opencode", "/opencode", "ok")],
                "buckets":[{"day":"1970-01-01","provider":"codex","model":"gpt",
                    "sourcePath":"/profiles/openai-api","totals":{"uncachedInputTokens":7,
                    "cachedInputTokens":0,"cacheCreationTokens":0,"outputTokens":0}}]
            }}]
        }))
        .unwrap();
        fs::write(base.join("usage-summary-cache-v1.json"), bytes).unwrap();
        let day = cache.read(false, 100_000);
        let week = cache.read(true, 100_000);
        assert_eq!(day.available, [true, expected, false, false]);
        assert_eq!(week.available, [true, expected, false, true]);
        assert_eq!(day.types[0], if expected { 7 } else { 0 });
        assert_eq!(day.types, week.types);
    }
    fs::remove_file(base.join("usage-scan-cache-v18.json")).unwrap();
    let day = cache.read(false, 100_000);
    assert_eq!(day.available, [false; 4]);
    assert!(day.series.is_empty());
}

#[test]
fn resets_invalidate_even_unchanged_limits_and_unknown_is_not_zero() {
    let dir = fixture();
    let root = dir.0.clone();
    let base = root.join("caches");
    fs::create_dir(&base).unwrap();
    fs::write(
        base.join("codex.json"),
        r#"{
        "status":"ready","usageLimits":{"checkedAt":"2026-01-01T00:00:00Z",
        "windows":[{"id":"primary","kind":"weekly","usedPercent":100,
                    "resetsAt":"2026-01-02T00:00:00Z"}]}}"#,
    )
    .unwrap();
    let mut cache = Cache {
        root,
        ..Cache::default()
    };
    let reset = millis("2026-01-02T00:00:00Z").unwrap() / 1000;
    let before = cache.read(false, reset - 1);
    assert!(before.series.is_empty() && before.runs.is_none());
    assert_eq!(before.limits[0].remaining, None);
    assert_eq!(before.limits[1].remaining, Some(0.0));
    assert_eq!(cache.read(false, reset).limits[1].remaining, None);
}

#[test]
fn t3_runs_exclude_live_rollback_and_end_boundary() {
    let dir = fixture();
    let path = dir.0.join("statev2.sqlite");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TABLE orchestration_v2_projection_runs(
                       provider_instance_id TEXT, requested_at TEXT, status TEXT);
        INSERT INTO orchestration_v2_projection_runs VALUES
          ('codex-api-vanilla','2026-01-01T00:00:00.123Z','completed'),
          ('codex','2026-01-01T00:00:00.122Z','completed'),
          ('openai-dots','2026-01-01T01:00:00.001Z','failed'),
          ('gemini-web-local','2026-01-01T02:00:00.000Z','cancelled'),
          ('opencode','2026-01-01T03:00:00.000Z','interrupted'),
          ('codex','2026-01-01T03:00:00.000Z','running'),
          ('codex','2026-01-01T03:00:00.000Z','rolled_back'),
          ('codex','2026-01-02T00:00:00.123Z','completed');",
    )
    .unwrap();
    let runs = read_runs(&path, false, millis("2026-01-02T00:00:00.123Z").unwrap()).unwrap();
    assert_eq!(runs[0], [0; 4]);
    assert_eq!([runs[1][0], runs[2][1], runs[4][2], runs[5][3]], [1; 4]);
}

#[test]
#[ignore = "reads the current user's T3 analytics snapshots"]
fn local_analytics() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    for week in [false, true] {
        let data = read(&super::super::AgentPaths::current().t3, week, now);
        let routes: [u64; 4] = std::array::from_fn(|i| data.series.iter().map(|r| r[i]).sum());
        eprintln!(
            "week={week} as_of={} partial={} available={:?} routes={routes:?} types={:?} runs={:?} remaining={:?}",
            data.read_at,
            data.partial,
            data.available,
            data.types,
            data.runs,
            data.limits.map(|l| l.remaining)
        );
        assert_eq!(data.series.len(), if week { 7 } else { 12 });
        assert_eq!(data.types.iter().sum::<u64>(), routes.iter().sum::<u64>());
    }
}
