use crate::{Error, Form, Kind, MAX_BODY, Node};
use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delta {
    /// UTF-8 byte offsets in the document at Event::revision.
    pub range: Range<usize>,
    pub insert: String,
}

impl Delta {
    /// For toolkit buffers. Only the replacement, never the retained prefix
    /// and suffix, crosses the input boundary.
    pub fn between(before: &str, after: &str) -> Self {
        let prefix = before.chars().zip(after.chars())
            .take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum::<usize>();
        let suffix = before[prefix..].chars().rev().zip(after[prefix..].chars().rev())
            .take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum::<usize>();
        Self {
            range: prefix..before.len() - suffix,
            insert: after[prefix..after.len() - suffix].to_owned(),
        }
    }

    fn check(&self, body: &str) -> Result<(), Error> {
        let removed = body.get(self.range.clone()).ok_or(Error::Value)?;
        if (body.len() - removed.len()).saturating_add(self.insert.len()) > MAX_BODY {
            return Err(Error::Limit);
        }
        Ok(())
    }

    pub fn apply(&self, body: &mut String) -> Result<(), Error> {
        self.check(body)?;
        body.replace_range(self.range.clone(), &self.insert);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Edit(Delta),
    Select(u32),
    Toggle(bool),
    Invoke(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub instance: u64,
    pub revision: u64,
    pub node: u32,
    pub edit_seq: u64,
    pub value: Value,
}

impl Form<'_> {
    pub fn event(&self, node: u32, value: Value) -> Event {
        Event {
            instance: self.instance, revision: self.revision,
            node, edit_seq: self.edit_seq, value,
        }
    }

    /// Validate against the owner's current projection, not the old one
    /// from which an input was emitted. On a gap, repaint from the owner.
    pub fn accepts(&self, event: &Event, actions: &[u32]) -> Result<(), Error> {
        if (event.instance, event.revision, event.edit_seq)
            != (self.instance, self.revision, self.edit_seq)
        {
            return Err(Error::Stale);
        }
        self.validate(actions)?;
        let node = self.root.interactive(event.node).ok_or(Error::Identity)?;
        match (&node.kind, &event.value) {
            (Kind::Multiline(body), Value::Edit(edit)) => edit.check(body),
            (Kind::Toggle(old), Value::Toggle(new)) if old != new => Ok(()),
            (Kind::Select { options, .. }, Value::Select(id))
                if options.iter().any(|choice| choice.id == *id) => Ok(()),
            (Kind::Button(id), Value::Invoke(action)) if id == action => Ok(()),
            _ => Err(Error::Value),
        }
    }
}

impl Node<'_> {
    fn interactive(&self, id: u32) -> Option<&Self> {
        if !self.enabled { return None; }
        if self.id == id { return Some(self); }
        let Kind::Section(children) = &self.kind else { return None };
        children.iter().find_map(|child| child.interactive(id))
    }
}
