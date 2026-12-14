//! Session-local popup results. Only a matching successful completion can
//! promote a pending translation into the cache.
use neuzot_shell_common::services::translate_provider::TranslateRequest;
use std::collections::VecDeque;
use std::mem::{size_of, size_of_val};
use std::time::{Duration, Instant};

const MAX_ENTRIES: usize = 96;
const MAX_BYTES: usize = 32 * 1024;
const TTL: Duration = Duration::from_secs(15 * 60);

struct Key {
    request: TranslateRequest,
    provider: String,
    model: String,
}

// Account for the owned copy before cloning a potentially large selection or
// glossary. String::clone copies the text, not spare capacity.
fn entry_size(request: &TranslateRequest, provider: &str, model: &str) -> usize {
    let glossary = size_of_val(request.glossary.as_slice())
        + request
            .glossary
            .iter()
            .map(|(a, b)| a.len() + b.len())
            .sum::<usize>();
    let context = request.browser_context.as_deref().map_or(0, |ctx| {
        size_of_val(ctx)
            + ctx.before.len()
            + ctx.after.len()
            + ctx.role.len()
            + ctx.language.len()
            + ctx.code_language.len()
    });
    size_of::<Entry>()
        + provider.len()
        + model.len()
        + request.source_text.len()
        + request.mode.len()
        + request.target_lang.len()
        + request.tone.len()
        + request.wiki_context.len()
        + request.cli_backend.len()
        + glossary
        + context
}

struct Entry {
    key: Key,
    result: String,
    created: Instant,
}

struct Pending {
    gen_id: u64,
    key: Key,
    remaining: usize,
}

#[derive(Default)]
pub(super) struct TranslationCache {
    // Most recently used first. A hit moves the entry without renewing its TTL.
    entries: VecDeque<Entry>,
    pending: Option<Pending>,
}

impl TranslationCache {
    pub(super) fn begin(
        &mut self,
        gen_id: u64,
        request: &TranslateRequest,
        provider: &str,
        model: &str,
    ) -> Option<String> {
        self.cancel();
        let now = Instant::now();
        self.entries.retain(|e| now.duration_since(e.created) < TTL);
        if request.source_text.trim().is_empty() {
            return None;
        }
        let remaining = MAX_BYTES.checked_sub(entry_size(request, provider, model))?;
        if let Some(index) = self.entries.iter().position(|e| {
            e.key.provider == provider && e.key.model == model && e.key.request == *request
        }) {
            let hit = self.entries.remove(index)?;
            let result = hit.result.clone();
            self.entries.push_front(hit);
            return Some(result);
        }
        self.pending = Some(Pending {
            gen_id,
            key: Key {
                request: request.clone(),
                provider: provider.to_owned(),
                model: model.to_owned(),
            },
            remaining,
        });
        None
    }

    pub(super) fn finish(&mut self, gen_id: u64, ok: bool, result: &str) {
        let Some(pending) = self.pending.take_if(|p| p.gen_id == gen_id) else {
            return;
        };
        if !ok || result.len() > pending.remaining || result.trim().is_empty() {
            return;
        }
        if self.entries.len() == MAX_ENTRIES {
            self.entries.pop_back();
        }
        self.entries.push_front(Entry {
            key: pending.key,
            result: result.to_owned(),
            created: Instant::now(),
        });
    }

    pub(super) fn cancel(&mut self) {
        self.pending = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuzot_shell_common::services::translate_provider::BrowserContext;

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
}
