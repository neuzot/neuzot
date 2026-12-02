use crate::paths;

pub const MAX_TRANSLATE_HISTORY: usize = 50;

pub fn translate_history_path() -> std::path::PathBuf {
    paths::rice_data_file("translate_history.json")
}

pub fn parse_translate_history(
    raw: &str,
) -> Result<Vec<(String, String, String)>, serde_json::Error> {
    let mut items: Vec<(String, String, String)> = serde_json::from_str(raw)?;
    items.truncate(MAX_TRANSLATE_HISTORY);
    Ok(items)
}

pub fn load_translate_history() -> Vec<(String, String, String)> {
    let path = translate_history_path();
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    match parse_translate_history(&raw) {
        Ok(items) => items,
        Err(e) => {
            eprintln!(
                "[translate_store] invalid {}: {e}; using empty history",
                path.display()
            );
            Vec::new()
        }
    }
}

pub fn save_translate_history(history: &[(String, String, String)]) {
    paths::atomic_write_json(&translate_history_path(), history);
}

pub fn glossary_path() -> std::path::PathBuf {
    paths::rice_data_file("glossary.json")
}

pub fn parse_glossary(raw: &str) -> Result<Vec<(String, String)>, serde_json::Error> {
    serde_json::from_str(raw)
}

pub fn load_glossary() -> Vec<(String, String)> {
    let path = glossary_path();
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    match parse_glossary(&raw) {
        Ok(items) => items,
        Err(e) => {
            eprintln!(
                "[translate_store] invalid {}: {e}; using empty glossary",
                path.display()
            );
            Vec::new()
        }
    }
}

pub fn save_glossary(items: &[(String, String)]) {
    paths::atomic_write_json(&glossary_path(), items);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_translate_history_truncates_to_max_and_rejects_invalid_json() {
        let entries: Vec<(String, String, String)> = (0..60)
            .map(|i| (format!("src{i}"), format!("dst{i}"), "en".to_string()))
            .collect();
        let json = serde_json::to_string(&entries).unwrap();
        let parsed = parse_translate_history(&json).unwrap();
        assert_eq!(parsed.len(), MAX_TRANSLATE_HISTORY);
        assert_eq!(parsed[0].0, "src0");
        assert_eq!(parsed[49].0, "src49");

        assert!(parse_translate_history("{not valid json").is_err());
    }

    #[test]
    fn parse_glossary_accepts_valid_and_rejects_invalid_json() {
        let raw = r#"[["term","용어"],["foo","바"]]"#;
        let parsed = parse_glossary(raw).unwrap();
        assert_eq!(
            parsed,
            vec![
                ("term".to_string(), "용어".to_string()),
                ("foo".to_string(), "바".to_string()),
            ]
        );
        assert!(parse_glossary("not-json").is_err());
    }
}

