use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value as JsonValue, json};
use zbus::zvariant::OwnedValue;

const MAX_LOG_BYTES: u64 = 1024 * 1024;

/// Returns sorted `(key, dbus_signature)` pairs for every key in `options`
/// not present in `known_keys`.
pub fn find_unsupported_options(
    options: &HashMap<String, OwnedValue>,
    known_keys: &[&str],
) -> Vec<(String, String)> {
    let mut unsupported: Vec<(String, String)> = options
        .iter()
        .filter(|(k, _)| !known_keys.iter().any(|known| *known == k.as_str()))
        .map(|(k, v)| (k.clone(), v.value_signature().to_string()))
        .collect();
    unsupported.sort_by(|a, b| a.0.cmp(&b.0));
    unsupported
}

fn edgecase_log_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local").join("state"))
        })?;
    Some(base.join("neuzot").join("portal-edgecases.jsonl"))
}

fn append_jsonl(line: &str) -> Option<PathBuf> {
    let path = edgecase_log_path()?;
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(meta) = fs::metadata(&path)
        && meta.len() >= MAX_LOG_BYTES
    {
        let backup = path.with_extension("jsonl.prev");
        let _ = fs::rename(&path, backup);
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{line}");
        return Some(path);
    }
    None
}

pub fn log_edgecase(
    conn: Option<&zbus::Connection>,
    event: &str,
    app_id: &str,
    method: &str,
    detail: JsonValue,
) {
    let ts_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let normalized_app = if app_id.is_empty() { "unknown" } else { app_id };
    let record = json!({
        "ts_ms": ts_ms,
        "event": event,
        "app_id": normalized_app,
        "method": method,
        "detail": detail,
    });
    let line = record.to_string();
    eprintln!("[neuzot-portal:edgecase] {line}");
    if let Some(path) = append_jsonl(&line)
        && let Some(c) = conn
    {
        crate::store_client::mirror_edgecase_to_store(
            c.clone(),
            path,
            event.to_string(),
            normalized_app.to_string(),
        );
    }
}

pub fn audit_options(
    conn: &zbus::Connection,
    app_id: &str,
    method: &str,
    options: &HashMap<String, OwnedValue>,
    known_keys: &[&str],
) {
    let unsupported = find_unsupported_options(options, known_keys);
    if unsupported.is_empty() {
        return;
    }
    let keys: Vec<JsonValue> = unsupported
        .into_iter()
        .map(|(k, sig)| json!({ "key": k, "signature": sig }))
        .collect();
    log_edgecase(
        Some(conn),
        "unsupported_options",
        app_id,
        method,
        json!({ "options": keys }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::Value;

    #[test]
    fn detects_unsupported_option_keys_and_signatures() {
        let mut opts: HashMap<String, OwnedValue> = HashMap::new();
        opts.insert(
            "multiple".into(),
            OwnedValue::try_from(Value::from(true)).unwrap(),
        );
        opts.insert(
            "modal".into(),
            OwnedValue::try_from(Value::from(true)).unwrap(),
        );
        opts.insert(
            "accept_label".into(),
            OwnedValue::try_from(Value::from("Upload")).unwrap(),
        );

        let found = find_unsupported_options(&opts, &["directory", "multiple", "current_folder"]);
        assert_eq!(
            found,
            vec![
                ("accept_label".to_string(), "s".to_string()),
                ("modal".to_string(), "b".to_string()),
            ]
        );
    }
}
