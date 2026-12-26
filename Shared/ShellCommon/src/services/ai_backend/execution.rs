//! Translate CLI protocols into display text. Never expose tool payloads,
//! reasoning events or raw JSON frames as assistant output.
use super::{AiEvent, PromptInput, Sender, policy::Selection};
use crate::{
    config::UiLanguage,
    services::process::{CommandSpec, ProviderEnv, spawn_tracked_command},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    sync::{Arc, Mutex, atomic::AtomicU32},
    time::Instant,
};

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
    // AGY encodes effort in the variant ID. Only reuse a catalogued level
    // when the CLI confirms that exact variant, never from the request alone.
    fn confirmed_effort(&self, requested: &Selection) -> Option<&str> {
        self.effort.as_deref().or_else(|| {
            let id = self.model.as_deref()?;
            let level = requested.effort?.suffix();
            (requested.provider == "agy"
                && requested.model.as_deref() == Some(id)
                && id.rsplit_once('-')?.1 == level)
                .then_some(level)
        })
    }

    pub fn summary(&self, requested: &Selection, lang: UiLanguage) -> String {
        let model = self
            .model
            .as_deref()
            .unwrap_or(lang.pick("미확인", "Unknown"));
        let effort = self.confirmed_effort(requested);
        let status = if self.local_cache {
            lang.pick("캐시", "Cache")
        } else if self.model.is_none() {
            lang.pick("요청", "Requested")
        } else {
            lang.pick("사용", "Used")
        };
        let id = if self.model.is_none() {
            requested.label()
        } else if requested.provider == "agy"
            && effort.is_some_and(|e| model.rsplit_once('-').is_some_and(|(_, s)| s == e))
        {
            model.to_owned()
        } else {
            format!(
                "{model} · {}",
                effort.unwrap_or(lang.pick("미확인", "Unknown"))
            )
        };
        format!("{status} {id} · {:.2}s", self.elapsed_ms as f64 / 1000.0)
    }

    pub fn details(&self, requested: &Selection, lang: UiLanguage) -> String {
        let unknown = lang.pick("미확인", "Unknown");
        let method = |fixed| {
            if fixed {
                lang.pick("직접", "manual")
            } else {
                lang.pick("자동", "automatic")
            }
        };
        let number = |n: Option<u64>| n.map_or_else(|| unknown.to_string(), |x| x.to_string());
        let actual = self.model.as_deref().unwrap_or(unknown);
        let effort = self.confirmed_effort(requested).unwrap_or(unknown);
        let cache = if self.local_cache {
            lang.pick("로컬 적중", "local hit").to_string()
        } else {
            number(self.cache_read)
        };
        let turns = if self.turns > 1 {
            format!(" · {} {}", lang.pick("모델 응답", "Turns"), self.turns)
        } else {
            String::new()
        };
        format!(
            "{} · {}{turns}\n{} {}\n{} {} · {} / {}\n{} {actual} · {effort}\n{} {} / {} · {} {}\n{} {cache} · {} {}\n{} {} ms · {} {} ms\n{} {unknown} · {} {unknown}",
            requested.provider,
            requested.task.label(lang),
            lang.pick("선택 이유", "Reason"),
            requested.reason(lang),
            lang.pick("요청", "Request"),
            requested.label(),
            method(requested.model_fixed),
            method(requested.effort_fixed),
            lang.pick("실제", "Actual"),
            lang.pick("입력 / 출력", "In / out"),
            number(self.input),
            number(self.output),
            lang.pick("추론", "Reasoning"),
            number(self.reasoning),
            lang.pick("캐시 읽기", "Cache read"),
            lang.pick("재시도", "Retries"),
            self.retries,
            lang.pick("첫 응답", "First"),
            number(self.first_ms),
            lang.pick("완료", "Total"),
            self.elapsed_ms,
            lang.pick("API 추정 비용", "API estimate"),
            lang.pick("한도 소모", "Quota")
        )
    }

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

struct Decoder {
    provider: &'static str,
    started: Instant,
    pending: String,
    report: Report,
    failed: Option<String>,
    complete: bool,
    received: bool,
    context_turns: usize,
}

impl Decoder {
    fn new(provider: &'static str) -> Self {
        Self {
            provider,
            started: Instant::now(),
            pending: String::new(),
            report: Report::default(),
            failed: None,
            complete: !matches!(provider, "agy" | "codex"),
            received: false,
            context_turns: 0,
        }
    }

    fn ingest(&mut self, chunk: &str, last: bool) -> Vec<String> {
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
                self.failed = Some("Invalid CLI JSON response".into());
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
                    "turn.failed" => {
                        self.failed = Some(
                            v["error"]["message"]
                                .as_str()
                                .unwrap_or("Codex turn failed")
                                .to_string(),
                        )
                    }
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
                            self.failed = Some("Unexpected extra AGY result".into());
                            continue;
                        }
                        self.report.usage(&result["usage"]);
                        self.actual(result);
                        let ok = result["status"] == "SUCCESS";
                        if !ok && self.failed.is_none() {
                            self.failed = Some(
                                result["error"]
                                    .as_str()
                                    .unwrap_or("AGY request failed")
                                    .to_string(),
                            );
                        }
                        if self.context_turns > 0 {
                            self.context_turns -= 1;
                            if self.failed.is_none()
                                && result["response"].as_str().map(str::trim) != Some("ACK")
                            {
                                self.failed = Some(UiLanguage::current().pick(
                                    "AGY에서 나눈 자료의 수신을 확인하지 못했습니다. 파일을 나눠서 요청하세요.",
                                    "AGY did not acknowledge the input. Send fewer files at a time.",
                                ).into());
                            }
                            continue;
                        }
                        self.complete = ok;
                        if (self.failed.is_none() || (!ok && self.report.turns == 1))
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

    fn finish(
        &mut self,
        ok: bool,
        err: Option<String>,
        retries: u8,
    ) -> (bool, Option<String>, Report) {
        self.report.elapsed_ms = self.started.elapsed().as_millis() as u64;
        self.report.retries = retries;
        let success = ok && self.failed.is_none() && self.complete && self.received;
        let error = (!success).then(|| {
            self.failed.take().or(err).unwrap_or_else(|| {
                UiLanguage::current()
                    .pick(
                        "응답이 비어 있거나 중간에 끊겼습니다.",
                        "Empty or incomplete response.",
                    )
                    .into()
            })
        });
        (success, error, self.report.clone())
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Sink {
    Chat(u64),
    Translation(u64),
}

impl Sink {
    fn chunk(self, text: String) -> AiEvent {
        match self {
            Self::Chat(gen_id) => AiEvent::ChatChunk { gen_id, text },
            Self::Translation(gen_id) => AiEvent::TranslateChunk { gen_id, text },
        }
    }
    pub(crate) fn done(self, ok: bool, err: Option<String>, report: Report) -> AiEvent {
        match self {
            Self::Chat(gen_id) => AiEvent::ChatDone {
                gen_id,
                ok,
                err,
                report,
            },
            Self::Translation(gen_id) => AiEvent::TranslateDone {
                gen_id,
                ok,
                err,
                report,
            },
        }
    }
}

pub(crate) fn run(
    sink: Sink,
    spec: CommandSpec,
    provider: &'static str,
    env: ProviderEnv,
    pid: Arc<AtomicU32>,
    input: PromptInput,
    tx: Sender<AiEvent>,
) {
    let state = Arc::new(Mutex::new(Decoder {
        context_turns: input.context_turns,
        ..Decoder::new(provider)
    }));
    let output = state.clone();
    let tx_chunk = tx.clone();
    let tx_err = tx.clone();
    spawn_tracked_command(
        spec,
        env.secrets_path,
        Some(provider),
        "CLI",
        pid,
        input.stdin,
        move |data| {
            for part in output.lock().unwrap().ingest(&data, false) {
                let _ = tx_chunk.send(sink.chunk(part));
            }
        },
        Some(move |text| {
            if let Sink::Chat(gen_id) = sink {
                let _ = tx_err.send(AiEvent::ChatStderr { gen_id, text });
            }
        }),
        move |ok, err, retries| {
            let mut decoder = state.lock().unwrap();
            for part in decoder.ingest("", true) {
                let _ = tx.send(sink.chunk(part));
            }
            let (ok, err, report) = decoder.finish(ok, err, retries);
            let _ = tx.send(sink.done(ok, err, report));
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structured_output_excludes_tool_calls_and_preserves_zero_usage() {
        let mut d = Decoder::new("codex");
        let json = concat!(
            "{\"type\":\"item.completed\",\"item\":{\"type\":\"command_execution\",\"text\":\"secret tool result\"}}\n",
            "{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"ok\"}}\n",
            "{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":43,\"cached_input_tokens\":0,\"output_tokens\":5}}"
        );
        let chunks = json
            .as_bytes()
            .chunks(5)
            .flat_map(|c| d.ingest(std::str::from_utf8(c).unwrap(), false))
            .collect::<String>();
        assert_eq!(chunks, "ok");
        assert!(d.ingest("", true).is_empty());
        let (ok, _, report) = d.finish(true, None, 0);
        assert!(ok);
        assert_eq!(report.model, None);
        assert_eq!(report.cache_read, Some(0));
        assert_eq!(report.input, Some(43));
        assert_eq!(report.output, Some(5));
        assert_eq!(report.reasoning, None);
    }

    #[test]
    fn only_the_final_turn_is_visible_and_cumulative_usage_is_not_doubled() {
        let mut d = Decoder {
            context_turns: 1,
            ..Decoder::new("agy")
        };
        let ack = r#"{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"ACK"}}
{"event":"result","result":{"status":"SUCCESS","response":"ACK\n","usage":{"input_tokens":50,"output_tokens":5,"cache_read_tokens":0}}}
"#;
        assert!(d.ingest(ack, false).is_empty());
        assert!(d.report.first_ms.is_none());
        assert!(!d.complete);
        let body = r#"{"event":"result","result":{"status":"SUCCESS","response":"done","usage":{"input_tokens":70,"output_tokens":10,"thinking_tokens":4,"cache_read_tokens":40}}}"#;
        assert_eq!(d.ingest(body, true), ["done"]);
        let (ok, _, report) = d.finish(true, None, 0);
        assert!(ok);
        assert_eq!(report.turns, 2);
        assert_eq!(report.input, Some(70));
        assert_eq!(report.output, Some(10));
        assert_eq!(report.cache_read, Some(40));
        assert_eq!(report.reasoning, Some(4));
        assert_eq!(report.retries, 0);
    }

    #[test]
    fn invalid_or_incomplete_split_request_never_reports_success() {
        let ack = r#"{"event":"result","result":{"status":"SUCCESS","response":"ACK"}}"#;
        for stream in [
            ack.to_owned(),
            format!(
                "{}\n{ack}",
                ack.replace("ACK", "I cannot see the attachment")
            ),
            format!("{}\n{ack}", ack.replace("SUCCESS", "ERROR")),
            format!("{ack}\n{ack}\n{ack}"),
        ] {
            let mut d = Decoder {
                context_turns: 1,
                ..Decoder::new("agy")
            };
            d.ingest(&stream, true);
            assert!(!d.finish(true, None, 0).0);
        }
    }

    #[test]
    fn agy_does_not_duplicate_deltas_or_cumulative_usage() {
        let mut d = Decoder::new("agy");
        let response = r#"{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"답변","usage":{"input_tokens":7}}}
{"event":"result","result":{"status":"SUCCESS","response":"답변","usage":{"input_tokens":7,"cache_read_tokens":3}}}"#;
        assert_eq!(d.ingest(response, true), ["답변"]);
        let (ok, _, r) = d.finish(true, None, 0);
        assert!(ok);
        assert_eq!(r.input, Some(7));
        assert_eq!(r.cache_read, Some(3));
        assert_eq!(r.model, None);
    }

    #[test]
    fn agy_confirms_the_catalogue_variant_in_init_without_exposing_metadata() {
        use super::super::{AiEffort, policy::Task};
        let mut requested = Selection::default_for("agy", Task::Chat);
        requested.model = Some("gemini-4-neon-medium".into());
        requested.effort = Some(AiEffort::Medium);
        let mut d = Decoder::new("agy");
        assert!(
            d.ingest(r#"{"event":"init","init":{"model":"gemini-4-"#, false)
                .is_empty()
        );
        assert!(
            d.ingest("neon-medium\",\"cwd\":\"private\"}}\n", false)
                .is_empty()
        );
        assert!(d.report.first_ms.is_none());
        let body = r#"{"event":"result","result":{"status":"SUCCESS","response":"ok","usage":{"input_tokens":32}}}"#;
        assert_eq!(d.ingest(body, true), ["ok"]);
        let (ok, _, report) = d.finish(true, None, 0);
        assert!(ok);
        assert_eq!(report.model, requested.model);
        assert_eq!(report.confirmed_effort(&requested), Some("medium"));
        assert!(
            report
                .details(&requested, UiLanguage::En)
                .contains("Actual gemini-4-neon-medium · medium")
        );
        assert!(
            !report
                .summary(&requested, UiLanguage::En)
                .contains(" · medium")
        );
        requested.model = Some("other-medium".into());
        assert_eq!(report.confirmed_effort(&requested), None);
        assert_eq!(Report::default().confirmed_effort(&requested), None);
    }

    #[test]
    fn terminal_model_change_does_not_inherit_initial_effort() {
        let mut d = Decoder::new("agy");
        d.ingest(
            r#"{"event":"init","init":{"model":"original","effort":"high"}}
{"event":"result","result":{"model":"replacement","status":"SUCCESS","response":"ok"}}"#,
            true,
        );
        let (ok, _, report) = d.finish(true, None, 0);
        assert!(ok);
        assert_eq!(report.model.as_deref(), Some("replacement"));
        assert_eq!(report.effort, None);
    }

    #[test]
    fn missing_or_failed_terminal_status_is_never_success() {
        let mut d = Decoder::new("codex");
        d.ingest(
            r#"{"type":"item.completed","item":{"type":"agent_message","text":"partial"}}"#,
            true,
        );
        assert!(!d.finish(true, None, 0).0);
        let mut d = Decoder::new("agy");
        let partial = d.ingest(
            r#"{"event":"result","result":{"status":"ERROR","error":"bad pin","response":"half"}}"#,
            true,
        );
        assert_eq!(partial, ["half"]);
        let (ok, err, _) = d.finish(true, None, 0);
        assert!(!ok);
        assert_eq!(err.as_deref(), Some("bad pin"));
    }
}
