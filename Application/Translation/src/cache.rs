//! Session cache shared by both hosts. Each request owns its own pending
//! entry, including when a second request has the same host generation.
use neuzot_translation::TranslateRequest;
use std::collections::VecDeque;
use std::mem::{size_of, size_of_val};
use std::time::{Duration, Instant};

const MAX_ENTRIES: usize = 96;
pub(super) const MAX_BYTES: usize = 32 * 1024;
const TTL: Duration = Duration::from_secs(15 * 60);

#[derive(PartialEq, Eq)]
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

pub(super) struct Pending {
    key: Key,
    remaining: usize,
}

pub(super) enum Lookup {
    Hit(String),
    Miss(Pending),
    Bypass,
}

#[derive(Default)]
pub(super) struct TranslationCache {
    // Most recently used first. A hit moves the entry without renewing its TTL.
    entries: VecDeque<Entry>,
}

impl TranslationCache {
    pub(super) fn expire(&mut self) {
        self.entries.retain(|e| e.created.elapsed() < TTL);
    }

    pub(super) fn begin(
        &mut self,
        request: &TranslateRequest,
        provider: &str,
        model: &str,
    ) -> Lookup {
        self.expire();
        let Some(remaining) = MAX_BYTES.checked_sub(entry_size(request, provider, model)) else {
            return Lookup::Bypass;
        };
        if let Some(index) = self.entries.iter().position(|e| {
            e.key.provider == provider && e.key.model == model && e.key.request == *request
        }) {
            let hit = self.entries.remove(index).expect("cache index");
            let result = hit.result.clone();
            self.entries.push_front(hit);
            return Lookup::Hit(result);
        }
        Lookup::Miss(Pending {
            key: Key {
                request: request.clone(),
                provider: provider.to_owned(),
                model: model.to_owned(),
            },
            remaining,
        })
    }

    pub(super) fn finish(&mut self, pending: Pending, result: String) {
        if result.len() > pending.remaining || result.trim().is_empty() {
            return;
        }
        self.entries.retain(|e| e.key != pending.key);
        if self.entries.len() == MAX_ENTRIES { self.entries.pop_back(); }
        self.entries.push_front(Entry {
            key: pending.key,
            result,
            created: Instant::now(),
        });
    }
}

#[cfg(test)]
mod tests;
