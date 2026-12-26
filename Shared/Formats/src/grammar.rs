//! Syntax analysis over the editor's original UTF-8 byte offsets.

mod extra;
mod highlight;
#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::ops::ControlFlow;

use tree_sitter::{Node, ParseOptions, Parser, Tree};

use crate::{Diagnostic, Format, Syntax, Token};

pub(crate) fn parse(format: Format, text: &str) -> Option<Tree> {
    let language = match format {
        Format::Json | Format::JsonLines | Format::JsonRpc => tree_sitter_json::LANGUAGE,
        Format::Yaml => tree_sitter_yaml::LANGUAGE,
        Format::Toml => tree_sitter_toml_ng::LANGUAGE,
        Format::Xml => tree_sitter_xml::LANGUAGE_XML,
        Format::Html => tree_sitter_html::LANGUAGE,
        Format::Rust => tree_sitter_rust::LANGUAGE,
        Format::Python => tree_sitter_python::LANGUAGE,
        Format::JavaScript => tree_sitter_javascript::LANGUAGE,
        Format::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
        Format::Shell => tree_sitter_bash::LANGUAGE,
        Format::Sql => tree_sitter_sequel::LANGUAGE,
        Format::GraphQl => tree_sitter_graphql::LANGUAGE,
        Format::Plain
        | Format::Markdown
        | Format::Http
        | Format::Mermaid
        | Format::Csv
        | Format::Tsv => return None,
    };
    let mut parser = Parser::new();
    parser.set_language(&language.into()).ok()?;

    // Bound ambiguous parses and error recovery even within the editor's byte limit.
    let mut budget = 32_000;
    let mut progress = |_: &tree_sitter::ParseState| {
        budget -= 1;
        if budget == 0 {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let input = parser_input(format, text);
    parser.parse_with_options(
        &mut |offset, _| input.get(offset..).unwrap_or_default(),
        None,
        Some(ParseOptions::new().progress_callback(&mut progress)),
    )
}

// Two upstream lexer gaps. Keep byte and line positions identical, including in
// literals/comments. Callers always slice the original text, never this buffer.
fn parser_input(format: Format, text: &str) -> Cow<'_, [u8]> {
    let mut input = Cow::Borrowed(text.as_bytes());
    if format == Format::Sql && !text.is_ascii() {
        // Sequel's bare identifier class ends at U+017F.
        for (i, c) in text.char_indices() {
            if c > '\u{17f}' && c.is_alphanumeric() {
                input.to_mut()[i..i + c.len_utf8()].fill(b'_');
            }
        }
    } else if format == Format::GraphQl {
        // The GraphQL lexer rejects backslashes in ordinary strings. '?' stays
        // illegal outside strings, so an escape cannot manufacture a valid name.
        for (i, _) in text.match_indices('\\') {
            if input[i] != b'\\' {
                continue;
            }
            match input.get(i + 1) {
                Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => {
                    input.to_mut()[i..i + 2].fill(b'?');
                }
                Some(b'u')
                    if input
                        .get(i + 2..i + 6)
                        .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit)) =>
                {
                    input.to_mut()[i] = b'?';
                }
                _ => {}
            }
        }
    }
    input
}

pub(crate) fn syntax(format: Format, text: &str) -> Syntax {
    match format {
        Format::Plain | Format::Markdown => return Syntax::default(),
        Format::Http => return extra::http(text),
        Format::Mermaid => return extra::mermaid(text),
        Format::Csv => return extra::table(text, b','),
        Format::Tsv => return extra::table(text, b'\t'),
        _ => {}
    }
    let Some(tree) = parse(format, text) else {
        return Syntax {
            diagnostic: Some(Diagnostic::new(0, "Analysis limit exceeded")),
            ..Syntax::default()
        };
    };
    let mut result = Syntax::default();
    let mut cursor = tree.walk();
    let mut path = Vec::new();
    let mut error = None::<Node>;
    let mut lines = vec![0];
    lines.extend(text.match_indices('\n').map(|(i, _)| i + 1));

    // A single iterative preorder walk avoids recursion and repeated parent
    // searches. Outer strings and comments own their full spans.
    'walk: loop {
        let node = cursor.node();
        let kind = node.kind();
        let field = cursor.field_name();
        if (node.is_error() || node.is_missing() || kind == "erroneous_end_tag")
            && error.is_none_or(|outer| node.start_byte() < outer.end_byte())
        {
            error = Some(node);
        }
        if node.is_named() && foldable(kind) {
            let first = node.start_position().row + 1;
            let last = node.end_position().row;
            if first < last
                && last < lines.len()
                && result
                    .folds
                    .last()
                    .is_none_or(|prev| prev.start < lines[first])
            {
                result.folds.push(lines[first]..lines[last]);
            }
        }
        let bytes = node.byte_range();
        if !bytes.is_empty()
            && result
                .tokens
                .last()
                .is_none_or(|prev| prev.bytes.end <= bytes.start)
            && let Some(value) = text.get(bytes.clone())
            && let Some(kind) = highlight::classify(node, field, &path, value)
        {
            result.tokens.push(Token { bytes, kind });
        }
        if cursor.goto_first_child() {
            path.push((kind, field));
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                break 'walk;
            }
            path.pop();
        }
    }
    result.diagnostic = error.map(|node| {
        let message = if node.is_missing() {
            format!("Expected {}", node.kind())
        } else if node.kind() == "erroneous_end_tag" {
            "Unexpected closing tag".into()
        } else {
            "Syntax error".into()
        };
        Diagnostic::new(text.floor_char_boundary(node.start_byte()), message)
    });
    result
}

fn foldable(kind: &str) -> bool {
    matches!(
        kind,
        "object"
            | "array"
            | "element"
            | "script_element"
            | "style_element"
            | "block_mapping_pair"
            | "block_sequence"
            | "block_scalar"
            | "flow_mapping"
            | "flow_sequence"
            | "table"
            | "table_array_element"
            | "block"
            | "statement_block"
            | "class_body"
            | "switch_body"
            | "interface_body"
            | "object_type"
            | "match_block"
            | "declaration_list"
            | "enum_variant_list"
            | "field_declaration_list"
            | "field_initializer_list"
            | "array_expression"
            | "function_definition"
            | "class_definition"
            | "if_statement"
            | "for_statement"
            | "while_statement"
            | "try_statement"
            | "with_statement"
            | "list"
            | "dictionary"
            | "compound_statement"
            | "do_group"
            | "case_statement"
            | "heredoc_redirect"
            | "statement"
            | "subquery"
            | "column_definitions"
            | "case"
            | "selection_set"
            | "fields_definition"
            | "input_fields_definition"
            | "enum_values_definition"
            | "object_value"
            | "list_value"
            | "arguments"
            | "comment"
            | "Comment"
            | "block_comment"
            | "marginalia"
            | "CDSect"
    )
}
