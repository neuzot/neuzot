use serde::Deserialize;
use std::borrow::Cow;

use super::{Diagnostic, Format, Formatted, indent, newline, nodes, preserve_end};
use crate::structure::checked_tree;

pub(super) fn table(text: &str, delimiter: u8) -> Formatted {
    // The parser has already validated quotes and row lengths. Requote
    // only simple fields, copying separators and blank records verbatim.
    // A doubled quote flips the state twice without consuming a separator.
    let mut quoted = false;
    let separator = |ch: char| ch == delimiter as char || matches!(ch, '\r' | '\n');
    let mut out = String::with_capacity(text.len());
    for chunk in text.split_inclusive(|ch| {
        if ch == '"' {
            quoted = !quoted;
        }
        !quoted && separator(ch)
    }) {
        let field = chunk.trim_end_matches(separator);
        let raw = field.strip_prefix('"').and_then(|s| s.strip_suffix('"'));
        out.push_str(
            raw.filter(|s| {
                !s.is_empty() && !s.contains('"') && !s.contains(separator) && s.trim() == *s
            })
            .unwrap_or(field),
        );
        out.push_str(&chunk[field.len()..]);
    }
    Ok(out)
}

#[derive(PartialEq)]
struct YamlContent<'a> {
    documents: Vec<yaml_serde::Value>,
    annotations: Vec<&'a str>,
}

fn yaml_content(text: &str) -> Result<YamlContent<'_>, Diagnostic> {
    let tree = checked_tree(Format::Yaml, text)?;
    let mut input = Cow::Borrowed(text);
    let mut annotations = Vec::new();
    for node in nodes(&tree) {
        if matches!(node.kind(), "comment" | "tag" | "anchor" | "alias") {
            annotations.push(&text[node.byte_range()]);
        }
        // Treat *name as an inert plain scalar for comparison only. Expanding
        // aliases would allow a small document to allocate a very large tree.
        if node.kind() == "alias" {
            let at = node.start_byte();
            input.to_mut().replace_range(at..at + 1, "_");
        }
    }
    let documents = yaml_serde::Deserializer::from_str(&input)
        .map(yaml_serde::Value::deserialize)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| Diagnostic::new(0, "Cannot verify YAML values"))?;
    Ok(YamlContent {
        documents,
        annotations,
    })
}

pub(super) fn yaml(text: &str) -> Formatted {
    use pretty_yaml::config::{FormatOptions, LineBreak};
    let original = yaml_content(text)?;
    let mut options = FormatOptions::default();
    options.language.trim_trailing_whitespaces = false;
    if newline(text) == "\r\n" {
        options.layout.line_break = LineBreak::Crlf;
    }
    let formatted = pretty_yaml::format_text(text, &options)
        .map_err(|error| Diagnostic::new(error.offset(), "Invalid YAML"))?;
    let out = preserve_end(text, formatted);
    // Chomping indicators can make even a final line break significant.
    if yaml_content(&out)? != original {
        return Err(Diagnostic::new(0, "Formatting would change YAML content"));
    }
    Ok(out)
}

pub(super) fn toml(text: &str) -> Formatted {
    let tree = checked_tree(Format::Toml, text)?;
    let mut out = String::with_capacity(text.len());
    let mut previous = "";
    let mut end = 0;
    for node in nodes(&tree) {
        if node.start_byte() < end
            || (node.child_count() > 0 && !matches!(node.kind(), "string" | "quoted_key"))
        {
            continue;
        }
        let value = &text[node.byte_range()];
        if value.trim_ascii().is_empty() {
            continue;
        }
        let gap = &text[end..node.start_byte()];
        if gap.contains('\n') || !gap.trim_ascii().is_empty() {
            out.push_str(gap);
        } else if value == "="
            || previous == "="
            || previous == "," && value != "]"
            || previous == "{" && value != "}"
            || value == "}" && previous != "{"
            || !previous.is_empty() && node.kind() == "comment"
        {
            out.push(' ');
        }
        out.push_str(value);
        previous = value;
        end = node.end_byte();
    }
    out.push_str(&text[end..]);
    Ok(out)
}

pub(super) fn xml(text: &str) -> Formatted {
    let doc = roxmltree::Document::parse(text).map_err(|_| Diagnostic::new(0, "Invalid XML"))?;
    let root = doc.root_element();
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..root.range().start]);
    element(root, text, newline(text), 0, &mut out)?;
    out.push_str(&text[root.range().end..]);
    Ok(out)
}

fn element(
    node: roxmltree::Node<'_, '_>,
    text: &str,
    eol: &str,
    depth: usize,
    out: &mut String,
) -> Result<(), Diagnostic> {
    let raw = &text[node.range()];
    let children = || node.children().filter(|child| !child.is_text());
    if node.attribute(("http://www.w3.org/XML/1998/namespace", "space")) == Some("preserve")
        || !children().any(|child| child.is_element())
    {
        out.push_str(raw);
        return Ok(());
    }
    let Some(first) = node.first_child() else {
        return Err(Diagnostic::new(node.range().start, "Missing XML child"));
    };
    let Some(close) = raw.rfind("</") else {
        return Err(Diagnostic::new(node.range().start, "Missing closing tag"));
    };
    let start = first.range().start;
    let end = node.range().start + close;
    // Inspect the original gaps, since a DOM may coalesce text, character
    // references and CDATA (including a CDATA section containing only spaces).
    let mut at = start;
    for range in children()
        .map(|child| child.range())
        .chain(std::iter::once(end..end))
    {
        if !text[at..range.start]
            .trim_matches([' ', '\t', '\r', '\n'])
            .is_empty()
        {
            out.push_str(raw);
            return Ok(());
        }
        at = range.end;
    }
    out.push_str(&text[node.range().start..start]);
    for child in children() {
        indent(out, eol, depth + 1)?;
        element(child, text, eol, depth + 1, out)?;
    }
    indent(out, eol, depth)?;
    out.push_str(&text[end..node.range().end]);
    Ok(())
}
