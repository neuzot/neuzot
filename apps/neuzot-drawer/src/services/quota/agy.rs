//! A single AGY request covers both groups. Unknown buckets never imply zero.
use super::Row;
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
};

pub fn model(home: &Path) -> Option<String> {
    let path = home.join(".gemini/antigravity-cli/settings.json");
    if fs::metadata(&path).ok()?.len() > 1024 * 1024 {
        return None;
    }
    configured_model(&fs::read(path).ok()?)
}
fn configured_model(bytes: &[u8]) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Settings {
        model: String,
    }
    let model = serde_json::from_slice::<Settings>(bytes).ok()?.model;
    (model.len() <= 256 && !model.trim().is_empty() && !model.contains(char::is_control))
        .then_some(model)
}
pub fn read(home: &Path) -> [Option<Row>; 4] {
    if let Ok(out) = Command::new("/usr/bin/timeout")
        .args(["-k", "1", "12"])
        .arg(home.join(".local/bin/agy"))
        .args(["usage", "--json"])
        .env("HOME", home)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        && out.status.success()
    {
        return parse(&out.stdout);
    }
    [None; 4]
}
pub(super) fn parse(bytes: &[u8]) -> [Option<Row>; 4] {
    let mut rows = [None; 4];
    let Ok(v) = serde_json::from_slice::<Value>(bytes) else {
        return rows;
    };
    if v["status"] != "SUCCESS" {
        return rows;
    }
    for group in v["command"]["data"]["groups"]
        .as_array()
        .into_iter()
        .flatten()
    {
        for b in group["buckets"].as_array().into_iter().flatten() {
            let i = match b["id"].as_str() {
                Some("gemini-5h") => 0,
                Some("gemini-weekly") => 1,
                Some("3p-5h") => 2,
                Some("3p-weekly") => 3,
                _ => continue,
            };
            let remaining = b["remaining_fraction"]
                .as_f64()
                .filter(|x| (0.0..=1.).contains(x))
                .map(|x| x * 100.);
            let reset_at = b["reset_time"]
                .as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .and_then(|t| u64::try_from(t.timestamp()).ok())
                .filter(|&t| t > 0 && t <= 253402300739);
            if remaining.is_some() || reset_at.is_some() {
                rows[i] = Some(Row {
                    remaining,
                    reset_at,
                    ..Row::default()
                });
            }
        }
    }
    rows
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_pools_and_missing_fields() {
        let r=parse(br#"{"status":"SUCCESS","command":{"data":{"groups":[
 {"buckets":[{"id":"3p-weekly","remaining_fraction":0},{"id":"3p-5h","remaining_fraction":1.2}]},
 {"buckets":[{"id":"gemini-5h","remaining_fraction":1,"reset_time":"2030-01-01T09:00:00+09:00"},{"id":"gemini-weekly","remaining_fraction":0.004}]}
 ]}}}"#);
        assert_eq!(r[0].unwrap().reset_at, Some(1893456000));
        assert_eq!(r[0].unwrap().remaining, Some(100.));
        assert_eq!(r[1].unwrap().remaining, Some(0.4));
        assert_eq!(r[2], None);
        assert_eq!(r[3].unwrap().remaining, Some(0.));
        assert_eq!(parse(b"broken"), [None; 4]);
        assert_eq!(parse(br#"{"status":"ERROR"}"#), [None; 4]);
        assert_eq!(configured_model(br#"{"model":"bad\nname"}"#), None);
        assert_eq!(configured_model(br#"{"model":" "}"#), None);
        assert_eq!(
            configured_model(br#"{"model":"Gemini (High)"}"#).as_deref(),
            Some("Gemini (High)")
        );
    }
}
