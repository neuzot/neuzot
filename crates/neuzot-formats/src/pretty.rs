//! Explicit formatting of validated editor text. Never format a rendered preview.
use crate::{Diagnostic, Format};

mod data;
mod json;
mod query;
#[cfg(test)]
mod tests;

type Formatted = Result<String, Diagnostic>;

pub fn can_format(format: Format) -> bool {
    formatter(format).is_some()
}

pub(crate) fn format_text(format: Format, text: &str) -> Formatted {
    let apply = formatter(format)
        .ok_or_else(|| Diagnostic::new(0, format!("No formatter for {}", format.label())))?;
    apply(text)
}

fn formatter(format: Format) -> Option<fn(&str) -> Formatted> {
    use Format::*;
    Some(match format {
        Json | JsonRpc => json::document,
        JsonLines => json::lines,
        Http => json::http,
        Yaml => data::yaml,
        Toml => data::toml,
        Xml => data::xml,
        Csv => |text| data::table(text, b','),
        Tsv => |text| data::table(text, b'\t'),
        Sql => query::sql,
        GraphQl => query::graphql,
        Markdown | Plain | Html | Rust | Python | JavaScript | TypeScript | Shell | Mermaid => {
            return None;
        }
    })
}

fn newline(text: &str) -> &'static str {
    if text
        .split_once('\n')
        .is_some_and(|(first, _)| first.ends_with('\r'))
    {
        "\r\n"
    } else {
        "\n"
    }
}

fn preserve_end(text: &str, mut out: String) -> String {
    out.truncate(out.trim_end_matches(['\r', '\n']).len());
    out.push_str(&text[text.trim_end_matches(['\r', '\n']).len()..]);
    out
}

fn indent(out: &mut String, eol: &str, depth: usize) -> Result<(), Diagnostic> {
    if depth > 128 || out.len() + eol.len() + depth * 2 > crate::MAX_BYTES {
        return Err(Diagnostic::new(0, "Formatting limit exceeded"));
    }
    out.push_str(eol);
    out.extend(std::iter::repeat_n(' ', depth * 2));
    Ok(())
}

// Preorder traversal without recursion, including anonymous punctuation.
fn nodes(tree: &tree_sitter::Tree) -> impl Iterator<Item = tree_sitter::Node<'_>> {
    let mut cursor = tree.walk();
    let mut finished = false;
    std::iter::from_fn(move || {
        if finished {
            return None;
        }
        let node = cursor.node();
        if !cursor.goto_first_child() {
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    finished = true;
                    break;
                }
            }
        }
        Some(node)
    })
}
