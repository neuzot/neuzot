//! A local projection. The owner lends document bodies for one paint pass.
//! The host can return an edit, never an executable command or a permission.
#![forbid(unsafe_code)]

mod edit;
pub use edit::{Delta, Event, Value};

use std::collections::BTreeSet;

pub const VERSION: u16 = 1;
pub const MAX_BODY: usize = 2 * 1024 * 1024;
pub const MAX_DEPTH: usize = 4;
pub const MAX_NODES: usize = 128;
pub const MAX_CHOICES: usize = 256;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Error {
    Version, Limit, Identity, Label, Choice, Action, Value, Stale, Closed,
}

pub struct Form<'a> {
    pub version: u16,
    pub instance: u64,
    pub revision: u64,
    pub root: Node<'a>,
    edit_seq: u64,
}

pub struct Node<'a> {
    pub id: u32,
    pub label: String,
    pub kind: Kind<'a>,
    pub enabled: bool,
    pub error: Option<String>,
}

/// Only sections contain other nodes. Body text cannot be moved out of the owner.
pub enum Kind<'a> {
    Section(Vec<Node<'a>>),
    Label(String),
    Multiline(&'a str),
    Readonly(&'a str),
    Select { options: Vec<Choice>, selected: u32 },
    Toggle(bool),
    Button(u32),
    Progress(Option<u8>),
}

pub struct Choice {
    pub id: u32,
    pub label: String,
}

impl Choice {
    pub fn new(id: u32, label: impl Into<String>) -> Self {
        Self { id, label: label.into() }
    }
}

impl<'a> Node<'a> {
    pub fn new(id: u32, label: impl Into<String>, kind: Kind<'a>) -> Self {
        Self { id, label: label.into(), kind, enabled: true, error: None }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn error(mut self, message: impl Into<String>) -> Self {
        self.error = Some(message.into());
        self
    }

    pub fn find(&self, id: u32) -> Option<&Self> {
        if self.id == id { return Some(self); }
        let Kind::Section(children) = &self.kind else { return None };
        children.iter().find_map(|child| child.find(id))
    }
}

impl<'a> Form<'a> {
    pub fn new(instance: u64, revision: u64, root: Node<'a>) -> Self {
        Self { version: VERSION, instance, revision, root, edit_seq: 1 }
    }

    /// Set by the owner. Stream updates can advance revision independently.
    pub fn next_edit(mut self, seq: u64) -> Self {
        self.edit_seq = seq;
        self
    }

    pub fn validate(&self, actions: &[u32]) -> Result<(), Error> {
        if self.version != VERSION { return Err(Error::Version); }
        if self.instance == 0 || self.revision == 0 || self.edit_seq == 0 {
            return Err(Error::Identity);
        }
        let mut ids = BTreeSet::new();
        let mut choices = 0;
        let mut todo = vec![(&self.root, 1)];
        while let Some((node, depth)) = todo.pop() {
            if depth > MAX_DEPTH || ids.len() >= MAX_NODES { return Err(Error::Limit); }
            if node.id == 0 || !ids.insert(node.id) { return Err(Error::Identity); }
            if node.label.trim().is_empty() { return Err(Error::Label); }
            match &node.kind {
                Kind::Section(children) => {
                    if children.len() > MAX_NODES - ids.len() - todo.len() {
                        return Err(Error::Limit);
                    }
                    todo.extend(children.iter().map(|child| (child, depth + 1)));
                }
                Kind::Select { options, selected } => {
                    if options.len() > MAX_CHOICES - choices { return Err(Error::Limit); }
                    choices += options.len();
                    let mut seen = BTreeSet::new();
                    for option in options {
                        if option.id == 0 || !seen.insert(option.id) || option.label.trim().is_empty() {
                            return Err(Error::Choice);
                        }
                    }
                    if !seen.contains(selected) { return Err(Error::Choice); }
                }
                Kind::Multiline(body) | Kind::Readonly(body) if body.len() > MAX_BODY => {
                    return Err(Error::Limit);
                }
                Kind::Button(action) if *action == 0 || !actions.contains(action) => {
                    return Err(Error::Action);
                }
                Kind::Progress(Some(101..)) => return Err(Error::Value),
                _ => {}
            }
        }
        Ok(())
    }
}
