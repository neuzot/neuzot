use std::collections::HashSet;

use serde::{Deserialize, de::IgnoredAny};
use tree_sitter::Node;

use super::{Diagnostic, Format, MAX_ROWS, Outline, Result, RowKind, char_offset, checked_tree};

pub(super) fn toml(out: &mut Outline<'_>) -> Result {
    let doc = toml_edit::Document::parse(out.text)
        .map_err(|e| Diagnostic::new(e.span().map_or(0, |s| s.start), e.message()))?;
    toml_item(out, doc.as_item(), 0, "TOML")
}

fn toml_item(out: &mut Outline<'_>, item: &toml_edit::Item, depth: usize, label: &str) -> Result {
    let text = out.text;
    let at = item.span().map_or(0, |s| s.start);
    if let Some(table) = item.as_table_like() {
        out.container(at, depth, label, table.len(), false)?;
        for (name, child) in table.iter() {
            let key = table
                .key(name)
                .and_then(|k| k.span())
                .and_then(|s| text.get(s))
                .unwrap_or(name);
            toml_item(out, child, depth + 1, key)?;
        }
    } else if let Some(len) = item
        .as_array()
        .map(|a| a.len())
        .or_else(|| item.as_array_of_tables().map(|a| a.len()))
    {
        out.container(at, depth, label, len, true)?;
        for i in 0..len {
            if let Some(child) = item.get(i) {
                toml_item(out, child, depth + 1, &format!("[{i}]"))?;
            }
        }
    } else if let Some(span) = item.span() {
        out.push(at, depth, RowKind::Field, label, &text[span])?;
    }
    Ok(())
}

pub(super) fn yaml(out: &mut Outline<'_>) -> Result {
    // Validate the event stream without resolving aliases. Render from the
    // concrete syntax so anchors, tags and scalar spellings survive intact.
    let text = out.text;
    for doc in yaml_serde::Deserializer::from_str(text) {
        IgnoredAny::deserialize(doc).map_err(|e| {
            let at = e
                .location()
                .map_or(0, |p| char_offset(text, p.line(), p.column()));
            Diagnostic::new(at, e.to_string())
        })?;
    }
    let tree = checked_tree(Format::Yaml, text)?;
    let root = tree.root_node();
    let mut cursor = root.walk();
    let docs = root
        .named_children(&mut cursor)
        .filter(|n| n.kind() == "document");
    for (i, doc) in docs.enumerate() {
        let value = yaml_content(doc);
        yaml_value(
            out,
            value,
            0,
            &format!("{} {}", out.labels.document, i + 1),
            doc.start_byte(),
        )?;
    }
    Ok(())
}

fn yaml_content(node: Node<'_>) -> Option<Node<'_>> {
    node.named_children(&mut node.walk())
        .find(|n| matches!(n.kind(), "block_node" | "flow_node"))
}

fn yaml_value(
    out: &mut Outline<'_>,
    value: Option<Node<'_>>,
    depth: usize,
    label: &str,
    at: usize,
) -> Result {
    let text = out.text;
    let Some(value) = value else {
        return out.push(at, depth, RowKind::Field, label, "null");
    };
    let container = value.named_children(&mut value.walk()).find(|n| {
        matches!(
            n.kind(),
            "block_mapping" | "flow_mapping" | "block_sequence" | "flow_sequence"
        )
    });
    let Some(container) = container else {
        return out.push(
            value.start_byte(),
            depth,
            RowKind::Field,
            label,
            &text[value.byte_range()],
        );
    };
    let array = matches!(container.kind(), "block_sequence" | "flow_sequence");
    let mut cursor = container.walk();
    let items = container
        .named_children(&mut cursor)
        .filter(|n| n.kind() != "comment")
        .collect::<Vec<_>>();
    let prefix = text[value.start_byte()..container.start_byte()].trim();
    let name = if prefix.is_empty() {
        label.to_owned()
    } else {
        format!("{label} {prefix}")
    };
    out.container(value.start_byte(), depth, &name, items.len(), array)?;
    let mut keys = HashSet::new();
    for (i, entry) in items.into_iter().enumerate() {
        let at = entry.start_byte();
        if array && entry.kind() != "flow_pair" {
            let child = if entry.kind() == "block_sequence_item" {
                yaml_content(entry)
            } else {
                Some(entry)
            };
            yaml_value(out, child, depth + 1, &format!("[{i}]"), at)?;
        } else {
            // A flow mapping may omit the colon and a flow sequence may
            // contain a one-entry mapping without surrounding braces.
            let key = if entry.kind() == "flow_node" {
                Some(entry)
            } else {
                entry.child_by_field_name("key")
            };
            let name = key.map_or("null", |n| &text[n.byte_range()]);
            if array {
                out.container(at, depth + 1, &format!("[{i}]"), 1, false)?;
            } else if !keys.insert(name) {
                return Err(Diagnostic::new(at, "Duplicate YAML key"));
            }
            yaml_value(
                out,
                entry.child_by_field_name("value"),
                depth + 1 + usize::from(array),
                name,
                at,
            )?;
        }
    }
    Ok(())
}

pub(super) fn xml(out: &mut Outline<'_>) -> Result {
    let options = roxmltree::ParsingOptions {
        allow_dtd: false,
        entity_resolver: None,
        nodes_limit: MAX_ROWS as u32 * 4,
    };
    let text = out.text;
    let doc = roxmltree::Document::parse_with_options(text, options).map_err(|e| {
        use roxmltree::Error::*;
        let pos = e.pos();
        let at = match e {
            UnexpectedEndOfStream | UnclosedRootNode => text.len(),
            DtdDetected => text.find("<!DOCTYPE").unwrap_or(0),
            _ => char_offset(text, pos.row as usize, pos.col as usize),
        };
        Diagnostic::new(at, e.to_string())
    })?;
    xml_element(out, doc.root_element(), 0)
}

fn xml_element(out: &mut Outline<'_>, node: roxmltree::Node<'_, '_>, depth: usize) -> Result {
    let text = out.text;
    let at = node.range().start;
    // The local name alone loses prefixes when two namespaces share a name.
    let tag = text[at + 1..]
        .split([' ', '\t', '\r', '\n', '>', '/'])
        .next()
        .unwrap_or_default();
    if node.attributes().len() == 0 && node.first_element_child().is_none() {
        let value = node
            .children()
            .filter(|c| c.is_text())
            .filter_map(|c| c.text())
            .collect::<String>();
        return out.push(at, depth, RowKind::Field, tag, value);
    }
    out.push(at, depth, RowKind::Branch, tag, "")?;
    for attr in node.attributes() {
        let name = text.get(attr.range_qname()).unwrap_or(attr.name());
        out.push(
            attr.range().start,
            depth + 1,
            RowKind::Field,
            format!("@{name}"),
            attr.value(),
        )?;
    }
    for child in node.children() {
        if child.is_element() {
            xml_element(out, child, depth + 1)?;
        } else if child.is_text()
            && let Some(value) = child.text().filter(|s| !s.trim().is_empty())
        {
            out.push(
                child.range().start,
                depth + 1,
                RowKind::Field,
                "#text",
                value,
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{Format::*, MAX_DEPTH, preview, rows};

    #[test]
    fn toml_array_of_tables_and_inline_tables_preserve_literals() {
        let text = "[[users]]\nname = '한'\nflags = [{ mask = 0x20 }]\n[[users]]\nname = '이'\n";
        let outline = rows(Toml, text);
        let names = outline
            .iter()
            .filter(|r| r.label == "name")
            .map(|r| r.value.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["'한'", "'이'"]);
        assert!(
            outline
                .iter()
                .any(|r| r.label == "mask" && r.value == "0x20")
        );
        assert!(preview(Toml, "bad = [\n").is_err());
        assert!(preview(Toml, "n=1\nn=2").is_err());
    }

    #[test]
    fn yaml_shows_streams_and_inert_aliases() {
        let text = "a: &x [1, 2]\nb: *x\n---\nitems:\n  - key: 한글\n  - {ok: true}\n";
        let outline = rows(Yaml, text);
        assert_eq!(outline.iter().filter(|r| r.depth == 0).count(), 2);
        assert!(outline.iter().any(|r| r.label == "b" && r.value == "*x"));
        assert!(
            outline
                .iter()
                .any(|r| r.label == "key" && r.value == "한글")
        );
        assert!(outline.iter().any(|r| r.label == "ok" && r.value == "true"));
        assert!(preview(Yaml, "a: [x\n").is_err());
        assert!(preview(Yaml, "a: 1\na: 2\n").is_err());
        assert!(preview(Yaml, "a: *missing\n").is_err());
    }

    #[test]
    fn xml_mixed_content_is_in_source_order_without_dtd_resolution() {
        let text = "<root xmlns:x='urn:demo' x:id='7'>앞<x:leaf>&amp;</x:leaf>뒤</root>";
        let outline = rows(Xml, text);
        let labels = outline.iter().map(|r| r.label.as_str()).collect::<Vec<_>>();
        assert_eq!(labels, ["root", "@x:id", "#text", "x:leaf", "#text"]);
        assert_eq!(outline[3].value, "&");
        let invalid = "<한글>\r\n  <p>가</b>\r\n</한글>";
        assert_eq!(
            preview(Xml, invalid).unwrap_err().offset,
            invalid.find("</b>").unwrap()
        );
        assert!(
            preview(
                Xml,
                "<!DOCTYPE r [<!ENTITY x SYSTEM 'file:///never'>]><r>&x;</r>"
            )
            .is_err()
        );
        let deep = format!(
            "{}{}",
            "<x>".repeat(MAX_DEPTH + 2),
            "</x>".repeat(MAX_DEPTH + 2)
        );
        assert!(preview(Xml, &deep).is_err());
    }
}
