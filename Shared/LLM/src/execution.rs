//! Translate CLI protocols into display text. Never expose tool payloads,
//! reasoning events or raw JSON frames as assistant output.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{io::ErrorKind, time::Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LlmError {
    Credentials,
    UnknownProvider,
    Spawn(ErrorKind),
    Wait(ErrorKind),
    Exit(Option<i32>),
    Stderr(String),
    OutputLimit,
    OutputRead(ErrorKind),
    InputInterrupted,
    InvalidJson,
    TurnFailed,
    MissingAck,
    ExtraResult,
    Incomplete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    Chunk(String),
    /// Redacted CLI diagnostics, including provider errors carried in JSON.
    /// These may contain a login challenge and never form part of the answer.
    Stderr(String),
    Done {
        error: Option<LlmError>,
        report: Report,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub reasoning: Option<u64>,
    pub cache_read: Option<u64>,
    pub first_ms: Option<u64>,
    pub elapsed_ms: u64,
    pub retries: u8,
    pub turns: usize,
    pub local_cache: bool,
}

impl Report {
    fn usage(&mut self, v: &Value) {
        // AGY 1.6.1 reports session totals on each result, including the
        // earlier ACK turns. Never add overlapping usage snapshots.
        self.input = v["input_tokens"].as_u64();
        self.output = v["output_tokens"].as_u64();
        self.reasoning = v["reasoning_output_tokens"]
            .as_u64()
            .or_else(|| v["thinking_tokens"].as_u64());
        self.cache_read = v["cached_input_tokens"]
            .as_u64()
            .or_else(|| v["cache_read_tokens"].as_u64());
        self.turns += 1;
    }
}

pub(crate) struct Decoder {
    provider: &'static str,
    started: Instant,
    pending: String,
    report: Report,
    failed: Option<LlmError>,
    diagnostic: Option<String>,
    complete: bool,
    received: bool,
    context_turns: usize,
}

impl Decoder {
    pub(crate) fn new(provider: &'static str, context_turns: usize) -> Self {
        Self {
            provider,
            started: Instant::now(),
            pending: String::new(),
            report: Report::default(),
            failed: None,
            diagnostic: None,
            complete: !matches!(provider, "agy" | "codex"),
            received: false,
            context_turns,
        }
    }

    pub(crate) fn take_diagnostic(&mut self) -> Option<String> {
        self.diagnostic.take()
    }

    fn turn_failed(&mut self, detail: &Value) {
        if self.failed.is_none() {
            self.failed = Some(LlmError::TurnFailed);
            self.diagnostic = detail.as_str().map(str::to_owned);
        }
    }

    pub(crate) fn ingest(&mut self, chunk: &str, last: bool) -> Vec<String> {
        let mut pieces = vec![];
        if !matches!(self.provider, "agy" | "codex") {
            self.answer(chunk, &mut pieces);
            return pieces;
        }
        self.pending.push_str(chunk);
        while let Some(end) = self
            .pending
            .find('\n')
            .or_else(|| (last && !self.pending.is_empty()).then_some(self.pending.len()))
        {
            let line = self
                .pending
                .drain(..(end + 1).min(self.pending.len()))
                .collect::<String>();
            if line.trim().is_empty() {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                self.failed.get_or_insert(LlmError::InvalidJson);
                continue;
            };
            match self.provider {
                "codex" => match v["type"].as_str().unwrap_or_default() {
                    "item.completed" if v["item"]["type"] == "agent_message" => {
                        if let Some(text) = v["item"]["text"].as_str() {
                            if self.received {
                                pieces.push("\n".into());
                            }
                            self.answer(text, &mut pieces);
                        }
                    }
                    "turn.completed" => {
                        self.complete = true;
                        self.report.usage(&v["usage"]);
                        self.actual(&v);
                    }
                    "turn.started" | "thread.started" => self.actual(&v),
                    "turn.failed" => self.turn_failed(&v["error"]["message"]),
                    _ => {}
                },
                "agy" => match v["event"].as_str().unwrap_or_default() {
                    // The final result in AGY 1.6 can carry usage only.
                    "init" => self.actual(&v["init"]),
                    "step_update"
                        if self.context_turns == 0
                            && !self.complete
                            && self.failed.is_none()
                            && v["step_update"]["step_type"] == "agent_response" =>
                    {
                        if let Some(text) = v["step_update"]["text_delta"].as_str() {
                            self.answer(text, &mut pieces);
                        }
                    }
                    "result" => {
                        let result = &v["result"];
                        if self.complete {
                            self.failed.get_or_insert(LlmError::ExtraResult);
                            continue;
                        }
                        self.report.usage(&result["usage"]);
                        self.actual(result);
                        let ok = result["status"] == "SUCCESS";
                        if !ok {
                            self.turn_failed(&result["error"]);
                        }
                        if self.context_turns > 0 {
                            self.context_turns -= 1;
                            if self.failed.is_none()
                                && result["response"].as_str().map(str::trim) != Some("ACK")
                            {
                                self.failed = Some(LlmError::MissingAck);
                            }
                            continue;
                        }
                        self.complete = ok;
                        if self.failed.is_none()
                            && !self.received
                            && let Some(text) = result["response"].as_str()
                        {
                            self.answer(text, &mut pieces);
                        }
                    }
                    _ => {}
                },
                _ => unreachable!(),
            }
        }
        pieces
    }

    fn actual(&mut self, v: &Value) {
        let label = |k: &str| {
            v[k].as_str()
                .filter(|v| !v.is_empty() && v.len() <= 128 && !v.contains(char::is_control))
                .map(str::to_string)
        };
        if let Some(id) = label("model") {
            if self.report.model.as_ref().is_some_and(|old| old != &id) {
                self.report.effort = None;
            }
            self.report.model = Some(id);
        }
        if let Some(e) = label("reasoning_effort").or_else(|| label("effort")) {
            self.report.effort = Some(e);
        }
    }

    fn answer(&mut self, text: &str, out: &mut Vec<String>) {
        if !text.is_empty() {
            if !text.trim().is_empty() {
                self.received = true;
                self.report
                    .first_ms
                    .get_or_insert(self.started.elapsed().as_millis() as u64);
            }
            out.push(text.to_string());
        }
    }

    pub(crate) fn finish(
        mut self,
        error: Option<LlmError>,
        retries: u8,
    ) -> (Option<LlmError>, Report) {
        self.report.elapsed_ms = self.started.elapsed().as_millis() as u64;
        self.report.retries = retries;
        let incomplete = !self.complete || !self.received;
        // A provider failure frame explains a nonzero exit more precisely
        // than its status or unrelated stderr. Keep transport errors distinct.
        let error = match error {
            None | Some(LlmError::Exit(_) | LlmError::Stderr(_)) => self.failed.or(error),
            other => other,
        }
        .or(incomplete.then_some(LlmError::Incomplete));
        (error, self.report)
    }
}

#[cfg(test)]
mod tests;
