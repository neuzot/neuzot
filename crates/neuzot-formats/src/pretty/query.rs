use super::{Diagnostic, Format, Formatted, indent, newline, nodes, preserve_end};
use crate::structure::checked_tree;
use tree_sitter::Tree;

// Equal preorder kinds and arities imply the same parse. Include all leaves
// (even comments), and composite SQL literals whose internal gaps matter too.
fn signature<'a>(tree: &'a Tree, text: &'a str) -> impl Iterator<Item = (u16, u32, &'a [u8])> {
    nodes(tree).map(move |node| {
        let value = if node.child_count() == 0 || matches!(node.kind(), "literal" | "identifier") {
            &text.as_bytes()[node.byte_range()]
        } else {
            &[]
        };
        (node.kind_id(), node.child_count(), value)
    })
}

fn verified(format: Format, tree: &Tree, text: &str, candidate: String) -> Formatted {
    let out = preserve_end(text, candidate);
    crate::check_size(&out)?;
    let parsed = checked_tree(format, &out)?;
    if !signature(tree, text).eq(signature(&parsed, &out)) {
        return Err(Diagnostic::new(0, "Formatting would change query tokens"));
    }
    Ok(out)
}

pub(super) fn sql(text: &str) -> Formatted {
    let tree = checked_tree(Format::Sql, text)?;
    let mut depth = 0usize;
    for node in nodes(&tree) {
        match node.kind() {
            "(" | "keyword_case" => depth += 1,
            ")" | "keyword_end" => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth > 128 {
            return Err(Diagnostic::new(
                node.start_byte(),
                "SQL nesting limit exceeded",
            ));
        }
    }
    let mut out = sqlformat::format(text, &sqlformat::QueryParams::None, &Default::default());
    if newline(text) == "\r\n" {
        out = out.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    verified(Format::Sql, &tree, text, out)
}

pub(super) fn graphql(text: &str) -> Formatted {
    let tree = checked_tree(Format::GraphQl, text)?;
    let mut out = String::with_capacity(text.len());
    let eol = newline(text);
    let mut depth = 0usize;
    let mut previous = "";
    let mut end = 0;
    let mut line = false;
    for node in nodes(&tree) {
        let kind = node.kind();
        if node.child_count() > 0 {
            line |= match kind {
                "definition"
                | "selection"
                | "field_definition"
                | "object_field"
                | "enum_value_definition"
                | "root_operation_type_definition" => true,
                "input_value_definition" => node
                    .parent()
                    .is_some_and(|p| p.kind() == "input_fields_definition"),
                _ => false,
            };
            continue;
        }
        let word = text[node.byte_range()].trim_end_matches('\r');
        if word == "}" {
            depth = depth.saturating_sub(1);
        }
        let comment = kind == "comment";
        let own_line = comment && text[end..node.start_byte()].contains('\n');
        if !out.is_empty() {
            if line || own_line || (previous == "{") != (word == "}") {
                indent(&mut out, eol, depth)?;
            } else if !matches!(word, ":" | "," | "!" | "(" | ")" | "]")
                && !matches!(previous, "(" | "[" | "$" | "@" | "{")
                && (previous != "..." || word == "on")
            {
                out.push(' ');
            }
        }
        out.push_str(word);
        if word == "{" {
            depth += 1;
        }
        line = comment
            || kind == "string_value" && node.parent().is_some_and(|p| p.kind() == "description");
        previous = word;
        end = node.end_byte();
    }
    verified(Format::GraphQl, &tree, text, out)
}
