use super::{LIMIT, Status, Task, excerpt, key};
use chrono::DateTime;
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
};

const MAX_LINE: u64 = 1024 * 1024;
const MAX_LOG: u64 = 256 * MAX_LINE;

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn message(v: &Value, limit: usize) -> String {
    if let Some(parts) = v.as_array() {
        let mut result = String::new();
        for part in parts {
            if matches!(
                text(&part["type"]),
                "input_text" | "output_text" | "text" | "Text"
            ) {
                if !result.is_empty() {
                    result.push(' ');
                }
                result.push_str(text(&part["text"]));
                if result.len() > 4 * limit {
                    break;
                }
            }
        }
        excerpt(&result, limit)
    } else {
        excerpt(text(v), limit)
    }
}

fn request(task: &mut Task, value: &Value) {
    let msg = message(value, 2048);
    if task.request.is_empty()
        && ![
            "# AGENTS.md instructions",
            "<environment_context>",
            "<turn_aborted>",
            "<permissions instructions>",
        ]
        .iter()
        .any(|s| msg.starts_with(s))
    {
        task.request = msg;
    }
}

fn changes(task: &mut Task, changes: &Value) {
    if let Some(changes) = changes.as_object() {
        for (path, info) in changes {
            task.change(path);
            if let Some(moved) = info["move_path"].as_str() {
                task.change(moved);
            }
        }
    }
}

// Reject large command output, reasoning and environment records before parsing.
// Only typed user/assistant messages and successful edit events reach the view.
fn relevant(agent: &str, line: &[u8]) -> bool {
    let header = String::from_utf8_lossy(&line[..line.len().min(384)]);
    match agent {
        "Codex" => {
            if header.contains("\"item_completed\"") {
                return ["UserMessage", "AgentMessage", "FileChange"]
                    .iter()
                    .any(|k| header.contains(k));
            }
            if header.contains("\"response_item\"") {
                return header.contains("\"message\"")
                    && !header.contains("\"developer\"")
                    && !header.contains("\"system\"");
            }
            [
                "\"session_meta\"",
                "\"turn_context\"",
                "\"token_usage_record\"",
                "\"event_msg\"",
            ]
            .iter()
            .any(|k| header.contains(k))
        }
        "Kun" => {
            !header.contains("\"context_snapshot\"")
                && !header.contains("\"assistant_reasoning_delta\"")
                && !header.contains("\"assistant_text_delta\"")
        }
        _ => true,
    }
}

pub(super) fn read(
    path: &Path,
    agent: &'static str,
    size: u64,
    partial: &mut bool,
) -> io::Result<Vec<Task>> {
    let mut file = File::open(path)?;
    let start = size.saturating_sub(MAX_LOG);
    file.seek(SeekFrom::Start(start))?;
    let mut input = BufReader::with_capacity(64 * 1024, file.take(size - start));
    let mut offset = start;
    if start > 0 {
        *partial = true;
        offset += input.skip_until(b'\n')? as u64;
    }
    let mut scan = Scan {
        origin: key(path),
        ..Default::default()
    };
    let mut line = vec![];
    loop {
        line.clear();
        let bytes = input.by_ref().take(MAX_LINE).read_until(b'\n', &mut line)?;
        if bytes == 0 {
            break;
        }
        offset += bytes as u64;
        if bytes as u64 == MAX_LINE && !line.ends_with(b"\n") {
            offset += input.skip_until(b'\n')? as u64;
            continue;
        }
        if !relevant(agent, &line) {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<Value>(&line) else {
            // A live log may end in the middle of a write.
            *partial |= line.ends_with(b"\n") && !line.iter().all(u8::is_ascii_whitespace);
            continue;
        };
        let Some(at) = v["timestamp"]
            .as_str()
            .or(v["ts"].as_str())
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .and_then(|dt| u64::try_from(dt.timestamp()).ok())
        else {
            continue;
        };
        scan.offset = offset;
        match agent {
            "Codex" => scan.codex(&v, at),
            "Kun" => scan.kun(&v, at),
            "Copilot" => scan.copilot(&v, at),
            "Big Pickle" => scan.pickle(&v, at),
            _ => {}
        }
    }
    Ok(scan.tasks)
}

#[derive(Default)]
struct Scan {
    origin: u64,
    offset: u64,
    project: String,
    tasks: Vec<Task>,
    turn: String,
    total: Option<u64>,
    turn_usage: bool,
    edits: HashMap<String, String>,
}

impl Scan {
    fn start(&mut self, agent: &'static str, at: u64, id: &Value) {
        if let Some(task) = self.tasks.last_mut()
            && task.status == Status::Running
        {
            task.status = Status::Unfinished;
        }
        if self.tasks.len() >= LIMIT * 2 {
            self.tasks.drain(..LIMIT);
        }
        self.edits.clear();
        self.turn_usage = false;
        self.turn = excerpt(text(id), 128);
        // Codex forks may contain copies of turns from the parent log.
        let identity = if self.turn.is_empty() {
            key((self.origin, self.offset))
        } else if agent == "Codex" {
            key(&self.turn)
        } else {
            key((self.origin, &self.turn))
        };
        let mut task = Task::new(agent, identity, at);
        task.project.clone_from(&self.project);
        self.tasks.push(task);
    }

    fn codex(&mut self, v: &Value, at: u64) {
        let p = &v["payload"];
        let kind = text(&v["type"]);
        let event = text(&p["type"]);
        if matches!(kind, "session_meta" | "turn_context") {
            if let Some(cwd) = p["cwd"].as_str() {
                self.project = excerpt(cwd, 512);
                if let Some(task) = self.tasks.last_mut()
                    && task.status == Status::Running
                {
                    task.project.clone_from(&self.project);
                }
            }
            return;
        }
        if kind == "event_msg" && event == "task_started" {
            self.start("Codex", at, &p["turn_id"]);
            return;
        }
        let Some(task) = self.tasks.last_mut() else {
            return;
        };
        if task.status != Status::Running
            || (!self.turn.is_empty() && p["turn_id"].as_str().is_some_and(|id| id != self.turn))
        {
            return;
        }
        match (kind, event) {
            ("event_msg", "user_message") => request(task, &p["message"]),
            ("event_msg", "item_completed") => {
                let item = &p["item"];
                match text(&item["type"]) {
                    "UserMessage" => request(task, &item["content"]),
                    "AgentMessage" if item["phase"] == "final_answer" => {
                        task.summary = message(&item["content"], 600)
                    }
                    "FileChange" if item["status"] == "completed" => {
                        changes(task, &item["changes"])
                    }
                    _ => return,
                }
            }
            ("response_item", "message") if p["role"] == "user" => request(task, &p["content"]),
            ("response_item", "message")
                if p["role"] == "assistant" && p["phase"] == "final_answer" =>
            {
                task.summary = message(&p["content"], 600);
            }
            ("event_msg", "agent_message")
                if p["phase"] == "final_answer" || p["phase"].is_null() =>
            {
                task.summary = message(&p["message"], 600);
            }
            ("event_msg", "patch_apply_end") if p["success"] == true => {
                changes(task, &p["changes"])
            }
            ("token_usage_record", _) => {
                if let Some(n) = p["turn_token_usage"]["total_tokens"].as_u64() {
                    task.tokens = Some(n);
                    self.turn_usage = true;
                }
            }
            ("event_msg", "token_count") => {
                let info = &p["info"];
                let total = info["total_token_usage"]["total_tokens"].as_u64();
                let delta =
                    total.and_then(|n| self.total.replace(n).and_then(|old| n.checked_sub(old)));
                if !self.turn_usage
                    && let Some(n) = delta
                        .or(info["last_token_usage"]["total_tokens"].as_u64())
                        .or(total)
                {
                    task.add_tokens(n);
                }
            }
            ("event_msg", "task_complete") => {
                task.status = Status::Done;
                if let Some(s) = p["last_agent_message"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                {
                    task.summary = excerpt(s, 600);
                }
            }
            ("event_msg", "turn_aborted") => task.status = Status::Stopped,
            ("event_msg", "task_failed") => task.status = Status::Failed,
            _ => return,
        }
        task.last = task.last.max(at);
    }
}

fn track_edit(edits: &mut HashMap<String, String>, call: &Value, name: &Value, args: &Value) {
    if !matches!(
        text(name),
        "edit" | "write" | "create" | "str_replace" | "edit_file" | "write_file"
    ) {
        return;
    }
    if let (Some(id), Some(path)) = (
        call.as_str(),
        args["path"].as_str().or(args["file_path"].as_str()),
    ) && id.len() <= 128
        && edits.len() < 64
    {
        edits.insert(id.to_owned(), excerpt(path, 512));
    }
}

impl Scan {
    fn kun(&mut self, v: &Value, at: u64) {
        if !v["child"].is_null() {
            return;
        }
        let event = text(&v["kind"]);
        if event == "turn_started" {
            self.start("Kun", at, &v["turnId"]);
            return;
        }
        let Some(task) = self.tasks.last_mut() else {
            return;
        };
        if v["turnId"].as_str().is_some_and(|s| s != self.turn) {
            return;
        }
        match event {
            "item_created" | "item_updated" => {
                let item = &v["item"];
                match text(&item["kind"]) {
                    "user_message" => {
                        if let Some(path) = item["workspace"].as_str() {
                            task.project = excerpt(path, 512);
                        }
                        request(
                            task,
                            item.get("displayText")
                                .filter(|t| t.is_string())
                                .unwrap_or(&item["text"]),
                        );
                    }
                    "assistant_text" if item["status"] == "completed" => {
                        task.summary = message(&item["text"], 600);
                    }
                    "tool_call" => track_edit(
                        &mut self.edits,
                        &item["callId"],
                        &item["toolName"],
                        &item["arguments"],
                    ),
                    "tool_result" if item["status"] == "completed" && item["isError"] != true => {
                        if let Some(path) = self.edits.remove(text(&item["callId"])) {
                            task.change(&path);
                        }
                    }
                    _ => return,
                }
            }
            "usage" => {
                // Kun emits a running session total, sometimes twice per generation.
                if let Some(n) = v["usage"]["totalTokens"].as_u64() {
                    let old = self.total.replace(n);
                    if let Some(delta) = old.and_then(|t| n.checked_sub(t)).or_else(|| {
                        (v["usage"]["turns"].as_u64().unwrap_or_default() <= 1).then_some(n)
                    }) {
                        task.add_tokens(delta);
                    }
                }
            }
            "turn_completed" => task.status = Status::Done,
            "turn_failed" => task.status = Status::Failed,
            "turn_cancelled" | "turn_canceled" => task.status = Status::Stopped,
            _ => return,
        }
        task.last = task.last.max(at);
    }

    fn copilot(&mut self, v: &Value, at: u64) {
        let event = text(&v["type"]);
        let d = &v["data"];
        match event {
            "session.start" | "session.context_changed" => {
                let ctx = if event == "session.start" {
                    &d["context"]
                } else {
                    d
                };
                self.project = excerpt(ctx["gitRoot"].as_str().unwrap_or(text(&ctx["cwd"])), 512);
                return;
            }
            // Copilot also emits empty user.message entries for memory updates.
            "user.message" if d["source"] == "memory" => return,
            "user.message" => self.start("Copilot", at, &d["messageId"]),
            _ => {}
        }
        let Some(task) = self.tasks.last_mut() else {
            return;
        };
        match event {
            "user.message" => request(task, &d["content"]),
            "assistant.message" if d["phase"] == "final_answer" || d["phase"].is_null() => {
                let answer = message(&d["content"], 600);
                if !answer.is_empty() {
                    task.summary = answer;
                }
                if d["phase"] == "final_answer" {
                    task.status = Status::Done;
                }
            }
            "assistant.turn_start" => task.status = Status::Running,
            "assistant.turn_end" if task.status == Status::Running => task.status = Status::Done,
            "tool.execution_start" => track_edit(
                &mut self.edits,
                &d["toolCallId"],
                &d["toolName"],
                &d["arguments"],
            ),
            "tool.execution_complete" if d["success"] == true => {
                if let Some(path) = self.edits.remove(text(&d["toolCallId"])) {
                    task.change(&path);
                }
            }
            "session.usage_record" => {
                let usage = &d["usage"];
                if let Some(n) = usage["inputTokens"]
                    .as_u64()
                    .zip(usage["outputTokens"].as_u64())
                {
                    task.add_tokens(n.0.saturating_add(n.1));
                }
            }
            "session.error" => task.status = Status::Failed,
            "abort" => task.status = Status::Stopped,
            _ => return,
        }
        task.last = task.last.max(at);
    }

    fn pickle(&mut self, v: &Value, at: u64) {
        let duration = v["duration_sec"].as_u64().unwrap_or_default();
        self.start("Big Pickle", at.saturating_sub(duration), &Value::Null);
        let task = self.tasks.last_mut().unwrap();
        task.last = at;
        task.project = excerpt(v["cwd"].as_str().unwrap_or(text(&v["project"])), 512);
        request(task, &v["title"]);
        task.status = match v["exit_code"].as_i64() {
            Some(0) => Status::Done,
            Some(_) => Status::Failed,
            None => Status::Unfinished,
        };
        task.file_count = v["files_changed"].as_u64().and_then(|n| n.try_into().ok());
    }
}
