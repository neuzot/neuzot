//! Incremental Codex JSONL reader. Only model, time and usage survive parsing.
use super::{Counts, Event, History, Run, model_name};
use chrono::DateTime;
use serde::Deserialize;
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
};

#[derive(Default)]
pub(super) struct Cursor {
    pub offset: u64,
    model: String,
    previous: Option<Usage>,
    current: Option<usize>,
}

#[derive(Deserialize)]
struct Record<'a> {
    timestamp: &'a str,
    #[serde(rename = "type")]
    kind: &'a str,
    #[serde(borrow)]
    payload: Payload<'a>,
}

#[derive(Deserialize)]
struct Payload<'a> {
    #[serde(rename = "type")]
    kind: Option<&'a str>,
    model: Option<&'a str>,
    turn_id: Option<&'a str>,
    info: Option<Info>,
}

#[derive(Deserialize)]
struct Info {
    total_token_usage: Option<Usage>,
    last_token_usage: Option<Usage>,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(default)]
struct Usage {
    input_tokens: u64,
    cached_input_tokens: u64,
    cache_write_input_tokens: u64,
    output_tokens: u64,
    total_tokens: u64,
}

impl Usage {
    fn delta(self, old: Self) -> Option<Self> {
        Some(Self {
            input_tokens: self.input_tokens.checked_sub(old.input_tokens)?,
            cached_input_tokens: self
                .cached_input_tokens
                .checked_sub(old.cached_input_tokens)?,
            cache_write_input_tokens: self
                .cache_write_input_tokens
                .checked_sub(old.cache_write_input_tokens)?,
            output_tokens: self.output_tokens.checked_sub(old.output_tokens)?,
            total_tokens: self.total_tokens.checked_sub(old.total_tokens)?,
        })
    }

    fn counts(self) -> Option<Counts> {
        // Cached input and reasoning output are already included by Codex.
        let read = self.cached_input_tokens;
        let write = self.cache_write_input_tokens;
        let input = self.input_tokens.checked_sub(read)?.checked_sub(write)?;
        let output = self.output_tokens;
        let counts = Counts {
            input,
            read,
            write,
            output,
        };
        (counts.valid() && (self.total_tokens == 0 || counts.total() == self.total_tokens))
            .then_some(counts)
    }
}

impl Cursor {
    fn usage(&mut self, info: Info) -> Option<Counts> {
        let Some(total) = info.total_token_usage else {
            return info.last_token_usage?.counts();
        };
        let previous = self.previous.replace(total);
        // A resumed or forked thread may inherit usage from outside this log.
        match previous.and_then(|old| total.delta(old)) {
            Some(delta) => delta.counts(),
            None => info.last_token_usage.unwrap_or(total).counts(),
        }
    }

    fn line(&mut self, data: &[u8], history: &mut History) {
        // Reject large response items before deserializing their contents.
        let head = &data[..data.len().min(192)];
        let has = |s: &[u8]| head.windows(s.len()).any(|v| v == s);
        if !has(b"\"turn_context\"")
            && !has(b"\"token_count\"")
            && !has(b"\"task_")
            && !has(b"\"turn_aborted\"")
        {
            return;
        }
        let Ok(record) = serde_json::from_slice::<Record<'_>>(data) else {
            return;
        };
        let p = record.payload;
        if record.kind == "turn_context" {
            self.model = model_name(p.model.unwrap_or_default());
            return;
        }
        if record.kind != "event_msg" {
            return;
        }
        let Some(at) = DateTime::parse_from_rfc3339(record.timestamp)
            .ok()
            .and_then(|t| u64::try_from(t.timestamp()).ok())
        else {
            return;
        };
        match p.kind {
            Some("task_started") => {
                let id = p
                    .turn_id
                    .filter(|id| id.len() <= 64 && !id.is_empty())
                    .map(str::to_owned);
                self.current = Some(history.runs.len());
                history.runs.push(Run {
                    start: at,
                    end: at,
                    id,
                });
            }
            Some("task_complete" | "turn_aborted") => {
                if let Some(i) = self.current.take() {
                    history.runs[i].end = at.max(history.runs[i].start);
                }
            }
            Some("token_count") => {
                if let Some(i) = self.current {
                    history.runs[i].end = history.runs[i].end.max(at);
                }
                if let Some(counts) = p.info.and_then(|info| self.usage(info)) {
                    history.events.push(Event {
                        at,
                        model: self.model.clone(),
                        counts,
                    });
                }
            }
            _ => {}
        }
    }

    pub fn read(&mut self, path: &Path, size: u64, history: &mut History) -> io::Result<()> {
        let mut file = File::open(path)?;
        file.seek(SeekFrom::Start(self.offset))?;
        let mut reader =
            BufReader::with_capacity(64 * 1024, file.take(size.saturating_sub(self.offset)));
        let mut line = Vec::new();
        loop {
            line.clear();
            let bytes = reader
                .by_ref()
                .take(1024 * 1024)
                .read_until(b'\n', &mut line)?;
            if bytes == 0 {
                break;
            }
            if !line.ends_with(b"\n") {
                // Skip giant transcript records. Retry a partially written line next time.
                if self.offset + bytes as u64 == size {
                    break;
                }
                self.offset += bytes as u64 + reader.skip_until(b'\n')? as u64;
                continue;
            }
            self.offset += bytes as u64;
            self.line(&line, history);
        }
        Ok(())
    }
}
