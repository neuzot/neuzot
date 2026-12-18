//! Inert, bounded views of the memo buffer. All diagnostic offsets refer to
//! the original UTF-8, including when a value comes from a record or body.
use crate::{Diagnostic, Format, Preview, Row, RowKind, grammar};

mod data;
mod grid;
mod html;
mod json;
mod protocol;

const MAX_DEPTH: usize = 48;
const MAX_ROWS: usize = 4096;
type Result<T = ()> = std::result::Result<T, Diagnostic>;

#[cfg(test)]
fn preview(format: Format, text: &str) -> Result<Preview> {
    preview_with_labels(format, text, crate::Labels::ENGLISH)
}

pub(crate) fn preview_with_labels(
    format: Format,
    text: &str,
    labels: crate::Labels,
) -> Result<Preview> {
    use Format::*;
    let mut out = Outline {
        text,
        labels,
        rows: Vec::new(),
    };
    match format {
        Json => json::document(&mut out, text, "JSON")?,
        JsonLines => json::lines(&mut out)?,
        JsonRpc => json::rpc(&mut out)?,
        Yaml => data::yaml(&mut out)?,
        Toml => data::toml(&mut out)?,
        Xml => data::xml(&mut out)?,
        Csv => return grid::parse(text, b','),
        Tsv => return grid::parse(text, b'\t'),
        Html => html::render(&mut out)?,
        Http => protocol::http(&mut out)?,
        GraphQl => protocol::graphql(&mut out)?,
        Markdown | Plain | Rust | Python | JavaScript | TypeScript | Shell | Sql | Mermaid => {
            return Ok(Preview::Source);
        }
    }
    Ok(Preview::Outline(out.rows))
}

struct Outline<'a> {
    text: &'a str,
    labels: crate::Labels,
    rows: Vec<Row>,
}

impl Outline<'_> {
    fn push(
        &mut self,
        offset: usize,
        depth: usize,
        kind: RowKind,
        label: impl Into<String>,
        value: impl Into<String>,
    ) -> Result {
        if depth > MAX_DEPTH {
            return Err(Diagnostic::new(offset, "Preview nesting limit exceeded"));
        }
        if self.rows.len() >= MAX_ROWS {
            return Err(Diagnostic::new(offset, "Too many preview rows"));
        }
        self.rows.push(Row {
            offset: self.text.floor_char_boundary(offset),
            depth,
            kind,
            label: label.into(),
            value: value.into(),
        });
        Ok(())
    }

    fn container(
        &mut self,
        offset: usize,
        depth: usize,
        label: &str,
        count: usize,
        array: bool,
    ) -> Result {
        let kind = if count == 0 {
            RowKind::Field
        } else {
            RowKind::Branch
        };
        let value = match (array, count) {
            (true, 0) => "[]".into(),
            (false, 0) => "{}".into(),
            (true, n) => format!("[{n}]"),
            (false, n) => format!("{{{n}}}"),
        };
        self.push(offset, depth, kind, label, value)
    }
}

fn line_start(text: &str, line: usize) -> usize {
    text.split_inclusive('\n')
        .take(line.saturating_sub(1))
        .map(str::len)
        .sum()
}

// XML and YAML report character columns. JSON's byte columns are handled separately.
fn char_offset(text: &str, line: usize, column: usize) -> usize {
    let start = line_start(text, line);
    start
        + text[start..]
            .chars()
            .take(column.saturating_sub(1))
            .map(char::len_utf8)
            .sum::<usize>()
}

pub(crate) fn checked_tree(format: Format, text: &str) -> Result<tree_sitter::Tree> {
    let tree =
        grammar::parse(format, text).ok_or_else(|| Diagnostic::new(0, "Parser unavailable"))?;
    let mut node = tree.root_node();
    if node.has_error() {
        // Follow the leftmost error down to a missing token or error node
        // without recursing over a potentially very deep malformed document.
        loop {
            let child = node.children(&mut node.walk()).find(|n| n.has_error());
            let Some(bad) = child else { break };
            node = bad;
        }
        let message = if node.is_missing() {
            format!("Expected {}", node.kind())
        } else {
            format!("Invalid {} syntax", format.label())
        };
        return Err(Diagnostic::new(node.start_byte(), message));
    }
    Ok(tree)
}

#[cfg(test)]
fn rows(format: Format, text: &str) -> Vec<Row> {
    let Preview::Outline(rows) = preview(format, text).unwrap() else {
        panic!("Expected an outline")
    };
    for (i, row) in rows.iter().enumerate() {
        if row.kind == RowKind::Branch {
            assert!(
                rows.get(i + 1)
                    .is_some_and(|next| next.depth == row.depth + 1),
                "{row:?}"
            );
        }
    }
    rows
}
