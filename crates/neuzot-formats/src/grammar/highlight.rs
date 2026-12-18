use tree_sitter::Node;

use crate::TokenKind::{self, *};

/// Use the grammar's named nodes and fields directly. No query files or
/// per-keystroke regex compilation are required.
pub(super) fn classify(
    node: Node<'_>,
    field: Option<&str>,
    path: &[(&str, Option<&str>)],
    value: &str,
) -> Option<TokenKind> {
    let kind = node.kind();
    if !node.is_named() {
        return match kind.as_bytes().first()? {
            b'a'..=b'z' | b'A'..=b'Z' => Some(Keyword),
            b'+' | b'-' | b'/' | b'*' | b'=' | b'%' | b'&' | b'|' | b'^' | b'<' | b'>' | b'!'
            | b'~' | b'?' | b'$' | b'@' => Some(Operator),
            _ => None,
        };
    }
    let (parent, role) = path.last().copied().unwrap_or_default();
    Some(match kind {
        "comment" | "Comment" | "marginalia" | "line_comment" | "block_comment"
        | "html_comment" | "hash_bang_line" | "shebang" => Comment,

        "string" | "flow_node" if field == Some("key") => Property,
        "alias" if parent == "field" => Property,
        "bare_key"
        | "quoted_key"
        | "attribute_name"
        | "variable_name"
        | "special_variable_name"
        | "shorthand_field_identifier"
        | "shorthand_property_identifier"
        | "private_property_identifier" => Property,
        "tag_name" | "erroneous_end_tag_name" => Tag,
        "Name" if matches!(parent, "Attribute" | "PseudoAtt" | "AttDef") => Property,
        "Name" => Tag,
        "type_identifier" | "primitive_type" | "predefined_type" | "tag" => Type,

        "string"
        | "string_literal"
        | "char_literal"
        | "raw_string_literal"
        | "template_string"
        | "regex"
        | "raw_string"
        | "ansi_c_string"
        | "heredoc_body"
        | "heredoc_start"
        | "heredoc_end"
        | "string_value"
        | "string_scalar"
        | "double_quote_scalar"
        | "single_quote_scalar"
        | "block_scalar"
        | "timestamp_scalar"
        | "offset_date_time"
        | "local_date_time"
        | "local_date"
        | "local_time"
        | "quoted_attribute_value"
        | "attribute_value"
        | "AttValue"
        | "CData"
        | "EncName"
        | "EntityValue" => String,
        "float" if node.child_count() != 0 => Type,
        "number" | "integer" | "float" | "integer_literal" | "float_literal" | "integer_scalar"
        | "float_scalar" | "file_descriptor" | "int_value" | "float_value" | "VersionNum" => Number,
        "boolean" | "boolean_literal" | "boolean_scalar" | "null_scalar" | "true" | "false"
        | "none" | "null" | "undefined" | "entity" | "EntityRef" | "CharRef" | "anchor"
        | "alias" | "boolean_value" | "null_value" | "enum_value" => Constant,
        "mutable_specifier" | "crate" | "super" | "self" | "this" | "operation_type"
        | "doctype" | "PITarget" | "yaml_directive" | "tag_directive" => Keyword,
        "command_name" | "fragment_name" => Function,
        "word" if field == Some("name") => Function,
        "word" if value.starts_with('-') => Constant,
        "test_operator" | "op_other" | "op_unary_other" => Operator,

        // GraphQL names take their meaning from their parent production.
        "name" => match parent {
            "operation_definition" | "directive" | "directive_definition" => Function,
            "field"
            | "field_definition"
            | "input_value_definition"
            | "argument"
            | "alias"
            | "object_field"
            | "variable" => Property,
            _ => Type,
        },

        // SQL groups numerics, quoted strings and constants under one literal.
        "literal"
            if ["true", "false", "null"]
                .iter()
                .any(|s| value.eq_ignore_ascii_case(s)) =>
        {
            Constant
        }
        "literal" if value.parse::<f64>().is_ok() => Number,
        "literal" => String,
        "parameter" if value.starts_with(['$', '?']) => Property,
        _ if kind.starts_with("keyword_") => Keyword,

        "identifier" | "property_identifier" | "field_identifier" => match (parent, field) {
            (_, Some("function" | "macro")) => Function,
            (
                "function_definition"
                | "function_declaration"
                | "function_expression"
                | "function_item"
                | "function_signature_item"
                | "function_signature"
                | "method_definition"
                | "method_signature"
                | "generator_function_declaration",
                Some("name"),
            ) => Function,
            ("object_reference", Some("name")) if matches!(path, [.., ("invocation", _), _]) => {
                Function
            }
            (
                "member_expression" | "scoped_identifier" | "attribute" | "field_expression",
                Some("property" | "name" | "attribute" | "field"),
            ) if role == Some("function") => Function,
            ("type" | "class_definition" | "class_declaration" | "object_reference", _) => Type,
            ("field" | "column_definition", _) | (_, Some("attribute" | "key" | "alias")) => {
                Property
            }
            _ if kind != "identifier" => Property,
            _ => return None,
        },
        _ => return None,
    })
}
