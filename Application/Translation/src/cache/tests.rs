use super::*;
use neuzot_translation::BrowserContext;

fn request() -> TranslateRequest {
    TranslateRequest {
        source_text: "commit".into(),
        mode: "deep".into(),
        target_lang: "ko".into(),
        tone: "default".into(),
        alt_mode: false,
        wiki_mode: true,
        wiki_context: String::new(),
        browser_context: Some(Box::new(BrowserContext {
            before: "git".into(),
            after: "changes".into(),
            ..Default::default()
        })),
        glossary: vec![],
        cli_backend: "agy".into(),
    }
}

#[test]
fn keys_include_context_preferences_glossary_provider_and_model() {
    let mut cache = TranslationCache::default();
    let req = request();
    assert!(cache.begin(1, &req, "agy", "a").is_none());
    cache.finish(1, true, "커밋");
    let mut other = req.clone();
    other.browser_context.as_mut().unwrap().after = "a crime".into();
    for variant in [
        other,
        TranslateRequest {
            browser_context: None,
            ..req.clone()
        },
        TranslateRequest {
            tone: "tech".into(),
            ..req.clone()
        },
        TranslateRequest {
            target_lang: "ja".into(),
            ..req.clone()
        },
        TranslateRequest {
            wiki_context: "Git".into(),
            ..req.clone()
        },
        TranslateRequest {
            glossary: vec![("commit".into(), "저장".into())],
            ..req.clone()
        },
    ] {
        assert!(cache.begin(2, &variant, "agy", "a").is_none());
    }
    assert!(cache.begin(3, &req, "gemini", "a").is_none());
    assert!(cache.begin(4, &req, "agy", "b").is_none());
    assert_eq!(cache.begin(5, &req, "agy", "a").as_deref(), Some("커밋"));
    assert!(cache.pending.is_none());
}

#[test]
fn rejects_cancelled_failed_blank_stale_and_duplicate_completions() {
    let mut cache = TranslationCache::default();
    let req = request();
    assert!(cache.begin(1, &req, "agy", "").is_none());
    cache.cancel();
    cache.finish(1, true, "cancelled");
    assert!(cache.begin(2, &req, "agy", "").is_none());
    cache.finish(2, false, "partial");
    cache.finish(2, true, "late");
    assert!(cache.begin(3, &req, "agy", "").is_none());
    cache.finish(3, true, "  \n");
    assert!(cache.begin(4, &req, "agy", "").is_none());
    assert!(cache.begin(5, &req, "agy", "").is_none());
    cache.finish(4, true, "stale");
    cache.finish(5, true, "complete");
    assert_eq!(cache.begin(6, &req, "agy", "").as_deref(), Some("complete"));
}

#[test]
fn bounded_by_entry_size_and_count_with_fixed_expiration() {
    let mut cache = TranslationCache::default();
    let mut req = request();
    req.source_text = "a".repeat(MAX_BYTES);
    assert!(cache.begin(1, &req, "agy", "").is_none());
    assert!(cache.pending.is_none());
    req.source_text = "short".into();
    assert!(cache.begin(2, &req, "agy", "").is_none());
    cache.finish(2, true, &"가".repeat(MAX_BYTES / 3));
    assert!(cache.entries.is_empty());
    for i in 0..MAX_ENTRIES {
        req.source_text = i.to_string();
        assert!(cache.begin(i as u64, &req, "agy", "").is_none());
        cache.finish(i as u64, true, "ok");
    }
    let created = cache.entries.back().unwrap().created;
    req.source_text = "0".into();
    assert!(cache.begin(100, &req, "agy", "").is_some());
    assert_eq!(cache.entries[0].created, created);
    req.source_text = "new".into();
    assert!(cache.begin(101, &req, "agy", "").is_none());
    cache.finish(101, true, "ok");
    assert_eq!(cache.entries.len(), MAX_ENTRIES);
    req.source_text = "1".into();
    assert!(cache.begin(102, &req, "agy", "").is_none());
    req.source_text = "0".into();
    assert!(cache.begin(103, &req, "agy", "").is_some());
    cache.entries[0].created -= TTL;
    assert!(cache.begin(104, &req, "agy", "").is_none());
}
