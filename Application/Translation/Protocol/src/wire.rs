//! Translation1 field names belong here. The library exposes only actions
//! and observed values and has no dependency on this version's encoding.
use neuzot_translation::{library, mydic};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Serialize, Deserialize)]
#[serde(remote = "library::Edit", deny_unknown_fields)]
pub(super) enum Edit {
    History,
    Glossary,
    Record { source: String, result: String, language: String },
    Put {
        source: String,
        translation: String,
        // Legacy clients observed no definitions. They can insert an
        // absent term but cannot replace an existing one.
        #[serde(default)]
        expected: Vec<String>,
    },
    Remove { source: String, translation: String },
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "library::Updated")]
pub(super) enum Updated {
    History(library::History),
    Glossary(library::Glossary),
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "mydic::Note")]
struct Note {
    term: String,
    summary: String,
    context: String,
    tone: String,
    highlights: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "mydic::Request")]
pub(super) enum NoteRequest {
    Read(String),
    Save(#[serde(with = "Note")] mydic::Note),
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "mydic::Reply")]
pub(super) enum NoteReply {
    Missing,
    Found { summary: String, highlights: Vec<String>, linked: HashSet<String> },
}
