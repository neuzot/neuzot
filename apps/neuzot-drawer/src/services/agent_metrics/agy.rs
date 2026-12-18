//! Read only the local AGY metadata columns. A generation's usage also appears
//! in gen_metadata, so count it exclusively on the corresponding response step.
use super::{Counts, Event, History, Run, model_name};
use prost::Message;
use rusqlite::{Connection, OpenFlags, Result};
use std::{collections::HashMap, path::Path, time::Duration};

pub(super) mod limits;
pub(super) mod turns;

// Narrow projections of the protobuf records. Unknown fields (including the
// prompt, response and tool output) are skipped by prost.
#[derive(Clone, Message)]
struct Generation {
    #[prost(message, optional, tag = "1")]
    model: Option<Model>,
}

#[derive(Clone, Message)]
struct Model {
    #[prost(uint32, tag = "3")]
    id: u32,
    #[prost(string, tag = "19")]
    name: String,
}

#[derive(Clone, Message)]
struct Step {
    #[prost(message, optional, tag = "1")]
    created: Option<Timestamp>,
    #[prost(message, optional, tag = "7")]
    generated: Option<Timestamp>,
    #[prost(message, optional, tag = "8")]
    finished: Option<Timestamp>,
    #[prost(message, optional, tag = "9")]
    usage: Option<Usage>,
}

#[derive(Clone, Message)]
struct Timestamp {
    #[prost(uint64, tag = "1")]
    seconds: u64,
}

#[derive(Clone, Message)]
struct Usage {
    #[prost(uint32, tag = "1")]
    model: u32,
    #[prost(uint64, tag = "2")]
    input: u64,
    #[prost(uint64, tag = "3")]
    output: u64,
    #[prost(uint64, tag = "4")]
    write: u64,
    #[prost(uint64, tag = "5")]
    read: u64,
}

pub(super) fn open(path: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    db.busy_timeout(Duration::from_millis(25))?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; BEGIN")?;
    Ok(db)
}

pub(super) fn read(path: &Path) -> Result<History> {
    collect(&open(path)?)
}

fn collect(db: &Connection) -> Result<History> {
    let mut names = HashMap::new();
    let mut models = db.prepare("SELECT data FROM gen_metadata WHERE length(data) <= 1048576")?;
    let mut rows = models.query([])?;
    while let Some(row) = rows.next()? {
        if let Ok(generation) = Generation::decode(row.get_ref(0)?.as_blob()?)
            && let Some(model) = generation.model
        {
            names.insert(model.id, model_name(&model.name));
        }
    }
    let mut history = History::default();
    // Type 14 begins a user turn. Type 15 contains model generation metadata.
    let mut steps = db.prepare(
        "SELECT step_type, metadata FROM steps
        WHERE step_type IN (14, 15) AND length(metadata) <= 1048576 ORDER BY idx",
    )?;
    let mut rows = steps.query([])?;
    let mut start = None;
    while let Some(row) = rows.next()? {
        let Ok(step) = Step::decode(row.get_ref(1)?.as_blob()?) else {
            continue;
        };
        let Some(created) = step.created.map(|t| t.seconds).filter(|t| *t > 0) else {
            continue;
        };
        if row.get::<_, u32>(0)? == 14 {
            start = Some(created);
            continue;
        }
        let Some(at) = step
            .generated
            .or(step.finished)
            .map(|t| t.seconds)
            .filter(|t| *t >= created)
        else {
            continue;
        };
        if let Some(begin) = start.take() {
            history.runs.push(Run {
                start: begin.min(created),
                end: at,
                id: None,
            });
        } else if let Some(run) = history.runs.last_mut() {
            run.end = run.end.max(at);
        } else {
            history.runs.push(Run {
                start: created,
                end: at,
                id: None,
            });
        }
        if let Some(u) = step.usage {
            // AGY reports cache reads separately from uncached input.
            let counts = Counts {
                input: u.input,
                read: u.read,
                write: u.write,
                output: u.output,
            };
            if counts.valid() {
                let model = names.get(&u.model).cloned().unwrap_or_default();
                history.events.push(Event { at, model, counts });
            }
        }
    }
    Ok(history)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn step_and_generation_share_a_single_usage_record() {
        use crate::services::agent_metrics::{ASTRA, Monitor, NEON, Query, tests::fixture};
        let dir = fixture();
        let db = Connection::open(dir.0.join("session.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE gen_metadata (data BLOB);
            CREATE TABLE steps (idx INTEGER, step_type INTEGER, metadata BLOB);",
        )
        .unwrap();
        let generation = Generation {
            model: Some(Model {
                id: 1533,
                name: "gemini-test".into(),
            }),
        };
        db.execute(
            "INSERT INTO gen_metadata VALUES (?)",
            [generation.encode_to_vec()],
        )
        .unwrap();
        let usage = Usage {
            model: 1533,
            input: 200,
            read: 900,
            write: 0,
            output: 40,
        };
        for (i, ty) in [14, 15, 132, 15].into_iter().enumerate() {
            let step = Step {
                created: Some(Timestamp {
                    seconds: 100 + i as u64,
                }),
                generated: Some(Timestamp {
                    seconds: 105 + i as u64,
                }),
                usage: Some(usage.clone()),
                ..Step::default()
            };
            db.execute(
                "INSERT INTO steps VALUES (?,?,?)",
                rusqlite::params![i, ty, step.encode_to_vec()],
            )
            .unwrap();
        }
        let history = collect(&db).unwrap();
        assert_eq!(history.runs.len(), 1);
        assert_eq!((history.runs[0].start, history.runs[0].end), (100, 108));
        assert_eq!(history.events.len(), 2);
        assert_eq!(history.events[0].model, "gemini-test");
        assert_eq!(history.events[0].counts.total(), 1140);

        let absent = dir.0.join("absent");
        let report = Monitor::default().collect(&absent, &dir.0, &absent, Query::default(), 110);
        assert!(!report.agents[ASTRA].available);
        assert_eq!(report.agents[NEON].model, "gemini-test");
        assert_eq!(report.agents[NEON].tokens, 2280);
        assert_eq!(report.runs[0].lane, NEON);
    }
}
