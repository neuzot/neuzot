//! Project only user-facing text and confirmed writes. Tool output, model
//! reasoning and generation context are not part of the activity view.
use super::{Message, Result, Step, open};
use crate::services::agent_metrics::activity::{Status, Task, excerpt};
use std::path::Path;

#[derive(Message)]
struct Input {
    #[prost(string, tag = "2")]
    text: String,
    #[prost(message, optional, tag = "12")]
    workspace: Option<Workspace>,
}

#[derive(Message)]
struct Workspace {
    #[prost(string, tag = "12")]
    uri: String,
}

#[derive(Message)]
struct Reply {
    #[prost(string, tag = "1")]
    text: String,
    #[prost(message, repeated, tag = "7")]
    tools: Vec<ToolCall>,
}

#[derive(Message)]
struct ToolCall {}

#[derive(Message)]
struct Tool {
    #[prost(message, repeated, tag = "1")]
    args: Vec<Argument>,
}

#[derive(Message)]
struct Argument {
    #[prost(string, tag = "1")]
    name: String,
    #[prost(string, tag = "2")]
    value: String,
}

#[derive(Message)]
struct Payload {
    #[prost(message, optional, tag = "19")]
    user: Option<Input>,
    #[prost(message, optional, tag = "20")]
    reply: Option<Reply>,
    #[prost(message, optional, tag = "140")]
    tool: Option<Tool>,
}

pub(in crate::services::agent_metrics) fn read(
    path: &Path,
    partial: &mut bool,
) -> Result<Vec<Task>> {
    let db = open(path)?;
    let mut steps = db.prepare(
        "SELECT idx, step_type, status, metadata,
                CASE WHEN length(step_payload) <= 1048576 THEN step_payload END
           FROM steps
          WHERE step_type IN (14, 15, 132) AND length(metadata) <= 1048576
            AND idx >= COALESCE((SELECT idx FROM steps WHERE step_type=14
                                ORDER BY idx DESC LIMIT 1 OFFSET 99), 0)
          ORDER BY idx",
    )?;
    let mut rows = steps.query([])?;
    let mut tasks: Vec<Task> = vec![];
    while let Some(row) = rows.next()? {
        let idx = row.get::<_, i64>(0)?;
        let kind = row.get::<_, u32>(1)?;
        let status = row.get::<_, u32>(2)?;
        let Ok(step) = Step::decode(row.get_ref(3)?.as_blob()?) else {
            *partial = true;
            continue;
        };
        let Some(start) = step.created.map(|t| t.seconds).filter(|n| *n != 0) else {
            continue;
        };
        let data = row
            .get_ref(4)?
            .as_blob_or_null()?
            .and_then(|b| Payload::decode(b).ok());
        if data.is_none() {
            *partial = true;
        }
        let data = data.unwrap_or_default();
        if kind == 14 {
            if let Some(task) = tasks.last_mut()
                && task.status == Status::Running
            {
                task.status = Status::Unfinished;
            }
            let mut task = Task::new("AGY", (path, idx), start);
            if let Some(user) = data.user {
                task.request = excerpt(&user.text, 2048);
                if let Some(w) = user.workspace {
                    task.project = excerpt(w.uri.trim_start_matches("file://"), 512);
                }
            }
            tasks.push(task);
            continue;
        }
        let Some(task) = tasks.last_mut() else {
            continue;
        };
        let at = step
            .finished
            .or(step.generated)
            .map_or(start, |t| t.seconds);
        task.last = task.last.max(at);
        if kind == 15 {
            if let Some(u) = step.usage {
                task.add_tokens(
                    u.input
                        .saturating_add(u.output)
                        .saturating_add(u.write)
                        .saturating_add(u.read),
                );
            }
            if let Some(reply) = data.reply
                && reply.tools.is_empty()
                && !reply.text.is_empty()
                && status == 3
            {
                task.summary = excerpt(&reply.text, 600);
                task.status = Status::Done;
            } else if matches!(status, 6 | 7) {
                task.status = Status::Unfinished;
            }
        } else if status == 3
            && let Some(tool) = data.tool
            && tool
                .args
                .iter()
                .any(|a| matches!(a.name.as_str(), "Replacement" | "Edits" | "Content"))
            && let Some(arg) = tool.args.iter().find(|a| a.name == "Path")
        {
            task.change(&arg.value);
        }
    }
    Ok(tasks)
}
#[cfg(test)]
mod tests {
    use super::super::{Timestamp, Usage};
    use super::*;
    use crate::services::agent_metrics::tests::fixture;
    use rusqlite::{Connection, params};

    #[test]
    fn separates_tool_steps_from_final_answer_and_confirms_writes() -> Result<()> {
        let dir = fixture();
        let path = dir.0.join("test.db");
        let db = Connection::open(&path)?;
        db.execute_batch("CREATE TABLE steps(idx INTEGER PRIMARY KEY, step_type INTEGER, status INTEGER, metadata BLOB, step_payload BLOB)")?;
        let add = |idx: u64, kind: u32, status: u32, payload: Payload| {
            let metadata = Step {
                created: Some(Timestamp {
                    seconds: 1000 + idx,
                }),
                usage: (kind == 15).then_some(Usage {
                    input: 12,
                    output: 4,
                    write: 1,
                    read: 2,
                    ..Default::default()
                }),
                ..Default::default()
            };
            db.execute(
                "INSERT INTO steps VALUES(?,?,?,?,?)",
                params![
                    idx,
                    kind,
                    status,
                    metadata.encode_to_vec(),
                    payload.encode_to_vec()
                ],
            )
        };
        let input = || Payload {
            user: Some(Input {
                text: "edit".into(),
                workspace: Some(Workspace {
                    uri: "file:///tmp/example".into(),
                }),
            }),
            ..Default::default()
        };
        let reply = |text: &str, tools| Payload {
            reply: Some(Reply {
                text: text.into(),
                tools,
            }),
            ..Default::default()
        };
        let edit = |path: &str| Payload {
            tool: Some(Tool {
                args: vec![
                    Argument {
                        name: "Path".into(),
                        value: path.into(),
                    },
                    Argument {
                        name: "Replacement".into(),
                        value: "private".into(),
                    },
                ],
            }),
            ..Default::default()
        };
        add(1, 14, 3, input())?;
        add(2, 15, 3, reply("in progress", vec![ToolCall {}]))?;
        add(3, 132, 3, edit("file:///tmp/example/main.rs"))?;
        add(4, 132, 6, edit("failed"))?;
        add(5, 15, 3, reply("done", vec![]))?;
        add(6, 14, 3, input())?;
        add(7, 15, 3, reply("not final", vec![ToolCall {}]))?;
        let mut partial = false;
        let tasks = read(&path, &mut partial)?;
        assert_eq!(tasks.len(), 2);
        let task = &tasks[0];
        assert!(!partial && task.status == Status::Done);
        assert_eq!(task.tokens, Some(38));
        assert_eq!(task.project, "/tmp/example");
        assert_eq!(task.summary, "done");
        assert_eq!(task.files, ["/tmp/example/main.rs"]);
        assert!(tasks[1].summary.is_empty() && tasks[1].status == Status::Running);
        Ok(())
    }
}
