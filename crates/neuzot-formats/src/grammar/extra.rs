//! Lightweight highlighting for formats without a bundled grammar.

use crate::{Format, Syntax, Token, TokenKind};

fn lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split_inclusive('\n').scan(0, |start, raw| {
        let offset = *start;
        *start += raw.len();
        Some((offset, raw.trim_end_matches(['\r', '\n'])))
    })
}

fn token(output: &mut Syntax, start: usize, value: &str, kind: TokenKind) {
    if !value.is_empty() {
        output.tokens.push(Token {
            bytes: start..start + value.len(),
            kind,
        });
    }
}

pub(super) fn http(text: &str) -> Syntax {
    let mut output = Syntax::default();
    for (offset, line) in lines(text) {
        if line.is_empty() {
            let Some(body) = text[offset..].split_once('\n').map(|(_, body)| body) else {
                break;
            };
            if body.trim_start().starts_with(['{', '[']) {
                let base = text.len() - body.len();
                let nested = super::syntax(Format::Json, body);
                for mut token in nested.tokens {
                    token.bytes = token.bytes.start + base..token.bytes.end + base;
                    output.tokens.push(token);
                }
                output.folds = nested
                    .folds
                    .into_iter()
                    .map(|r| r.start + base..r.end + base)
                    .collect();
            }
            break;
        }
        if offset == 0 {
            let (method, rest) = line.split_once(' ').unwrap_or((line, ""));
            token(&mut output, 0, method, TokenKind::Keyword);
            let target = rest.split(' ').next().unwrap_or_default();
            let kind = if method.starts_with("HTTP/") {
                TokenKind::Number
            } else {
                TokenKind::String
            };
            token(&mut output, method.len() + 1, target, kind);
        } else if let Some((key, value)) = line.split_once(':') {
            token(&mut output, offset, key, TokenKind::Property);
            token(
                &mut output,
                offset + key.len() + 1,
                value,
                TokenKind::String,
            );
        }
    }
    output
}

pub(super) fn table(text: &str, delimiter: u8) -> Syntax {
    let mut output = Syntax::default();
    let (mut start, mut quoted, mut header) = (0, false, true);
    // Escaped quotes occur in pairs. Toggle twice and keep embedded delimiters
    // and newlines in the same span, without decoding or rewriting the record.
    for (i, byte) in text.bytes().chain(std::iter::once(b'\n')).enumerate() {
        if byte == b'"' && (quoted || i == start || text[..i].ends_with('"')) {
            quoted = !quoted;
        }
        if i == text.len() || (!quoted && (byte == delimiter || byte == b'\n')) {
            let value = text[start..i].trim_end_matches('\r');
            let kind = if header {
                TokenKind::Property
            } else if value.parse::<f64>().is_ok() {
                TokenKind::Number
            } else {
                TokenKind::String
            };
            token(&mut output, start, value, kind);
            header &= byte != b'\n';
            start = i + 1;
        }
    }
    output
}

pub(super) fn mermaid(text: &str) -> Syntax {
    let mut output = Syntax::default();
    let mut declaration = true;
    for (offset, line) in lines(text) {
        let content = line.trim_start();
        let start = offset + line.len() - content.len();
        if content.starts_with("%%") {
            token(&mut output, start, content, TokenKind::Comment);
        } else if let Some(first) = content.split_whitespace().next() {
            if declaration
                || matches!(
                    first,
                    "subgraph"
                        | "end"
                        | "direction"
                        | "participant"
                        | "actor"
                        | "loop"
                        | "alt"
                        | "else"
                        | "class"
                        | "classDef"
                        | "style"
                        | "note"
                )
            {
                token(&mut output, start, first, TokenKind::Keyword);
            } else if let Some((at, arrow)) =
                ["-->>", "->>", "-->", "==>", "-.->", "---", "->", "--"]
                    .iter()
                    .find_map(|arrow| content.find(arrow).map(|i| (i, *arrow)))
            {
                token(
                    &mut output,
                    start,
                    content[..at].trim_end(),
                    TokenKind::Property,
                );
                token(&mut output, start + at, arrow, TokenKind::Operator);
                let target = content[at + arrow.len()..].trim_start();
                token(
                    &mut output,
                    start + content.len() - target.len(),
                    target,
                    TokenKind::String,
                );
            }
            declaration = false;
        }
    }
    output
}
