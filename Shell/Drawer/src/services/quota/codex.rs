//! Extract only typed token-count observations. Ignore file mtime for ordering.
use super::Row;
use crate::services::sidebar_status::codex_logs;
use serde_json::Value;
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

pub type Sample = (i64, [Option<Row>; 2]);
pub fn latest(root: &Path) -> Option<Sample> {
    let mut paths = codex_logs(root)
        .filter_map(|p| Some((fs::symlink_metadata(&p).ok()?.modified().ok()?, p)))
        .collect::<Vec<_>>();
    paths.sort_unstable_by_key(|p| std::cmp::Reverse(p.0));
    paths
        .iter()
        .take(12)
        .filter_map(|(_, p)| read(p))
        .max_by_key(|s| s.0)
}
pub fn read(path: &Path) -> Option<Sample> {
    let m = fs::symlink_metadata(path).ok()?;
    if !m.is_file() {
        return None;
    }
    let mut f = fs::File::open(path).ok()?;
    f.seek(SeekFrom::Start(m.len().saturating_sub(524288)))
        .ok()?;
    let mut tail = Vec::new();
    f.take(524288).read_to_end(&mut tail).ok()?;
    parse(&tail)
}
pub(super) fn parse(tail: &[u8]) -> Option<Sample> {
    tail.rsplit(|&c| c == b'\n')
        .filter_map(|line| {
            if !line
                .get(..line.len().min(256))?
                .windows(13)
                .any(|w| w == b"\"token_count\"")
            {
                return None;
            }
            let v: Value = serde_json::from_slice(line).ok()?;
            let p = &v["payload"];
            let rates = &p["rate_limits"];
            if v["type"] != "event_msg"
                || p["type"] != "token_count"
                || rates["limit_id"] != "codex"
            {
                return None;
            }
            let stamp = chrono::DateTime::parse_from_rfc3339(v["timestamp"].as_str()?)
                .ok()?
                .timestamp_millis();
            let mut rows = [None; 2];
            for key in ["primary", "secondary"] {
                let w = &rates[key];
                let i = match w["window_minutes"].as_u64() {
                    Some(300) => 0,
                    Some(10080) => 1,
                    _ => continue,
                };
                let remaining = w["used_percent"]
                    .as_f64()
                    .filter(|v| (0.0..=100.).contains(v))
                    .map(|v| 100. - v);
                let reset_at = w["resets_at"]
                    .as_u64()
                    .filter(|&t| t > 0 && t <= 253402300739);
                if remaining.is_some() || reset_at.is_some() {
                    rows[i] = Some(Row {
                        remaining,
                        reset_at,
                        ..Row::default()
                    });
                }
            }
            rows.iter().any(Option::is_some).then_some((stamp, rows))
        })
        .max_by_key(|s| s.0)
}
