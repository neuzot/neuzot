//! Lightweight Markdown block & inline parser for AI drawer preview rendering.
//! Includes streaming incomplete-syntax stabilization, 180ms tail token fade-in
//! (inspired by diffs.com/words), and shared code syntax highlighting.

use std::time::Instant;

use crate::OutputTextBox;
use crate::renderer::{CapsuleInstance, IconItem, TextAlign, TextItem, TextSpan};
use crate::state::ai_state::{STREAM_FADE_MS, StreamChunkMark};
use crate::state::drawer::OutputSelection;
use crate::theme::{self, Theme};
use crate::ui::{ClickAction, HitBox, TextMeasurer, UiFrame};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MdSpan {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub is_link: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdBlock {
    Heading {
        level: u8,
        spans: Vec<MdSpan>,
    },
    CodeBlock {
        lang: String,
        code: String,
        closed: bool,
    },
    BlockQuote {
        spans: Vec<MdSpan>,
    },
    ListItem {
        marker: String,
        indent: u8,
        spans: Vec<MdSpan>,
    },
    TableRow {
        cells: Vec<Vec<MdSpan>>,
        is_header: bool,
    },
    Rule,
    Paragraph {
        spans: Vec<MdSpan>,
    },
}

pub fn spans_plain_text(spans: &[MdSpan]) -> String {
    let mut out = String::new();
    for s in spans {
        out.push_str(&s.text);
    }
    out
}

/// Only offer an explicit copy for a single shell line. Never strip a prompt,
/// rewrite whitespace on that line, or include a trailing newline.
pub(crate) fn terminal_command<'a>(lang: &str, code: &'a str) -> Option<&'a str> {
    if !["sh", "bash", "zsh", "shell", "fish"].iter().any(|l| lang.eq_ignore_ascii_case(l))
        || code.chars().any(|c| {
            (c.is_control() && c != '\n')
                || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{206f}')
        })
    {
        return None;
    }
    let mut lines = code.split('\n').filter(|line| !line.trim().is_empty());
    let line = lines.next()?;
    let first = line.split_whitespace().next()?;
    if lines.next().is_some()
        || first.starts_with('#')
        || matches!(first, "$" | "%" | ">" | "❯" | "➜")
        || (first.contains('@') && first.ends_with(['$', '#', '%']))
    {
        return None;
    }
    Some(line)
}

pub fn parse_markdown(raw: &str) -> Vec<MdBlock> {
    parse_markdown_streaming(raw, false)
}

pub fn parse_markdown_streaming(raw: &str, streaming: bool) -> Vec<MdBlock> {
    let mut blocks = Vec::new();
    let lines: Vec<&str> = raw.trim().lines().collect();
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        // 1. Fenced code block (```lang)
        if let Some(lang) = trimmed.strip_prefix("```") {
            let lang = lang.trim().to_string();
            i += 1;
            let mut code_lines = Vec::new();
            let mut closed = false;
            while i < lines.len() {
                if lines[i].trim().starts_with("```") {
                    closed = lines[i].trim() == "```";
                    i += 1;
                    break;
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(MdBlock::CodeBlock {
                lang,
                code: code_lines.join("\n"),
                closed,
            });
            continue;
        }

        // 2. Empty line
        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // 3. Horizontal rule (---, ***, ___)
        if is_horizontal_rule(trimmed) {
            blocks.push(MdBlock::Rule);
            i += 1;
            continue;
        }

        // 4. Heading (# .. ####)
        if let Some((level, content)) = parse_heading(trimmed) {
            blocks.push(MdBlock::Heading {
                level,
                spans: parse_inline_opts(content, streaming),
            });
            i += 1;
            continue;
        }

        // 5. Blockquote (>)
        if trimmed.starts_with('>') {
            let mut quote_lines = Vec::new();
            while i < lines.len() {
                let qt = lines[i].trim();
                if let Some(rest) = qt.strip_prefix('>') {
                    quote_lines.push(rest.trim_start());
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::BlockQuote {
                spans: parse_inline_opts(&quote_lines.join("\n"), streaming),
            });
            continue;
        }

        // 6. Table (| a | b |)
        if trimmed.starts_with('|') && trimmed.contains('|') {
            let mut first_row = true;
            while i < lines.len() {
                let row_t = lines[i].trim();
                if !row_t.starts_with('|') {
                    break;
                }
                if is_table_separator(row_t) {
                    i += 1;
                    continue;
                }
                let cells = parse_table_cells(row_t)
                    .into_iter()
                    .map(|c| parse_inline_opts(c, streaming))
                    .collect();
                blocks.push(MdBlock::TableRow {
                    cells,
                    is_header: first_row,
                });
                first_row = false;
                i += 1;
            }
            continue;
        }

        // 7. List item (- , * , 1. )
        if let Some((indent, marker, content)) = parse_list_line(line) {
            blocks.push(MdBlock::ListItem {
                marker,
                indent,
                spans: parse_inline_opts(content, streaming),
            });
            i += 1;
            continue;
        }

        // 8. Paragraph (merge consecutive plain lines)
        let mut para_lines = vec![trimmed];
        i += 1;
        while i < lines.len() {
            let next_t = lines[i].trim();
            if next_t.is_empty()
                || next_t.starts_with("```")
                || next_t.starts_with('#')
                || next_t.starts_with('>')
                || next_t.starts_with('|')
                || is_horizontal_rule(next_t)
                || parse_list_line(lines[i]).is_some()
            {
                break;
            }
            para_lines.push(next_t);
            i += 1;
        }
        blocks.push(MdBlock::Paragraph {
            spans: parse_inline_opts(&para_lines.join("\n"), streaming),
        });
    }

    blocks
}

fn is_horizontal_rule(t: &str) -> bool {
    if t.len() < 3 {
        return false;
    }
    let chars: Vec<char> = t.chars().filter(|c| !c.is_whitespace()).collect();
    chars.len() >= 3
        && (chars.iter().all(|&c| c == '-')
            || chars.iter().all(|&c| c == '*')
            || chars.iter().all(|&c| c == '_'))
}

fn parse_heading(t: &str) -> Option<(u8, &str)> {
    let hashes = t.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes) {
        let rest = &t[hashes..];
        if let Some(content) = rest.strip_prefix(' ') {
            return Some((hashes as u8, content.trim()));
        }
    }
    None
}

fn is_table_separator(t: &str) -> bool {
    let inner = t.trim_matches('|').trim();
    !inner.is_empty()
        && inner
            .chars()
            .all(|c| c == '-' || c == ':' || c == '|' || c.is_whitespace())
        && inner.contains('-')
}

fn parse_table_cells(t: &str) -> Vec<&str> {
    let inner = t.strip_prefix('|').unwrap_or(t);
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    inner.split('|').map(|c| c.trim()).collect()
}

fn parse_list_line(line: &str) -> Option<(u8, String, &str)> {
    let spaces = line.bytes().take_while(|&b| b == b' ').count();
    let indent = (spaces / 2).min(4) as u8;
    let t = line.trim_start();
    if let Some(rest) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
        return Some((indent, "•".to_string(), rest.trim_start()));
    }
    let digits = t.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 && digits <= 3 {
        let after = &t[digits..];
        if let Some(rest) = after.strip_prefix(". ") {
            return Some((indent, format!("{}.", &t[..digits]), rest.trim_start()));
        }
    }
    None
}

pub fn parse_inline_opts(input: &str, streaming: bool) -> Vec<MdSpan> {
    let mut spans = Vec::new();
    let mut plain = String::new();
    let bytes = input.as_bytes();
    let mut i = 0usize;

    let flush_plain = |plain: &mut String, spans: &mut Vec<MdSpan>| {
        if !plain.is_empty() {
            spans.push(MdSpan {
                text: std::mem::take(plain),
                bold: false,
                italic: false,
                code: false,
                is_link: false,
            });
        }
    };

    while i < bytes.len() {
        // Inline code: `...` (or unclosed `... while streaming)
        if bytes[i] == b'`' {
            if let Some(end) = input[i + 1..].find('`') {
                flush_plain(&mut plain, &mut spans);
                spans.push(MdSpan {
                    text: input[i + 1..i + 1 + end].to_string(),
                    bold: false,
                    italic: false,
                    code: true,
                    is_link: false,
                });
                i += 1 + end + 1;
                continue;
            } else if streaming && !input[i + 1..].contains('\n') {
                let rest = &input[i + 1..];
                if !rest.is_empty() {
                    flush_plain(&mut plain, &mut spans);
                    spans.push(MdSpan {
                        text: rest.to_string(),
                        bold: false,
                        italic: false,
                        code: true,
                        is_link: false,
                    });
                }
                break;
            }
        }

        // Bold: **...** or __...__ (or unclosed while streaming)
        if (input[i..].starts_with("**") || input[i..].starts_with("__"))
            && let Some(delim) = input.get(i..i + 2)
        {
            if let Some(end) = input[i + 2..].find(delim)
                && end > 0
            {
                flush_plain(&mut plain, &mut spans);
                spans.push(MdSpan {
                    text: input[i + 2..i + 2 + end].to_string(),
                    bold: true,
                    italic: false,
                    code: false,
                    is_link: false,
                });
                i += 2 + end + 2;
                continue;
            } else if streaming {
                let rest = input[i + 2..].trim_end_matches(&delim[..1]);
                if !rest.is_empty() {
                    flush_plain(&mut plain, &mut spans);
                    spans.push(MdSpan {
                        text: rest.to_string(),
                        bold: true,
                        italic: false,
                        code: false,
                        is_link: false,
                    });
                }
                break;
            }
        }

        // Markdown link: [label](url) (or unclosed [label](url... while streaming)
        if bytes[i] == b'['
            && let Some(close_br) = input[i + 1..].find("](")
        {
            let label = &input[i + 1..i + 1 + close_br];
            if let Some(close_pa) = input[i + 1 + close_br + 2..].find(')') {
                flush_plain(&mut plain, &mut spans);
                spans.push(MdSpan {
                    text: label.to_string(),
                    bold: false,
                    italic: false,
                    code: false,
                    is_link: true,
                });
                i += 1 + close_br + 2 + close_pa + 1;
                continue;
            } else if streaming {
                flush_plain(&mut plain, &mut spans);
                if !label.is_empty() {
                    spans.push(MdSpan {
                        text: label.to_string(),
                        bold: false,
                        italic: false,
                        code: false,
                        is_link: true,
                    });
                }
                break;
            }
        }

        // Italic: *...* (or unclosed *... while streaming)
        if bytes[i] == b'*' && !input[i..].starts_with("**") {
            if let Some(end) = input[i + 1..].find('*')
                && end > 0
                && !input[i + 1..i + 1 + end].contains('\n')
            {
                flush_plain(&mut plain, &mut spans);
                spans.push(MdSpan {
                    text: input[i + 1..i + 1 + end].to_string(),
                    bold: false,
                    italic: true,
                    code: false,
                    is_link: false,
                });
                i += 1 + end + 1;
                continue;
            } else if streaming
                && !input[i + 1..].is_empty()
                && !input[i + 1..].starts_with(' ')
                && !input[i + 1..].contains('\n')
            {
                flush_plain(&mut plain, &mut spans);
                spans.push(MdSpan {
                    text: input[i + 1..].to_string(),
                    bold: false,
                    italic: true,
                    code: false,
                    is_link: false,
                });
                break;
            }
        }

        let ch = input[i..].chars().next().unwrap();
        plain.push(ch);
        i += ch.len_utf8();
    }

    flush_plain(&mut plain, &mut spans);
    if spans.is_empty() {
        spans.push(MdSpan {
            text: String::new(),
            bold: false,
            italic: false,
            code: false,
            is_link: false,
        });
    }
    spans
}

pub(crate) fn md_spans_to_text_spans(
    theme: &Theme,
    md_spans: &[MdSpan],
    base_color: glyphon::Color,
) -> Vec<TextSpan> {
    md_spans
        .iter()
        .map(|sp| TextSpan {
            text: sp.text.clone(),
            bold: sp.bold,
            italic: sp.italic,
            mono: sp.code,
            color: Some(if sp.code || sp.is_link {
                theme.text_accent
            } else {
                base_color
            }),
        })
        .collect()
}

pub(crate) mod tokens;

pub(crate) fn highlight_code_spans(theme: &Theme, lang: &str, code: &str) -> Vec<TextSpan> {
    tokens::block(theme, lang, code).unwrap_or_else(|| basic_code_spans(theme, lang, code))
}

/// Low-cost fallback for unknown languages and pending editor snapshots.
pub(crate) fn basic_code_spans(theme: &Theme, lang: &str, code: &str) -> Vec<TextSpan> {
    if code.is_empty() {
        return vec![TextSpan {
            text: String::new(),
            bold: false,
            italic: false,
            mono: true,
            color: Some(theme.text_primary),
        }];
    }
    let is_light = theme.is_light > 0.5;
    let col_str = if is_light {
        glyphon::Color::rgb(0x15, 0x80, 0x3D)
    } else {
        glyphon::Color::rgb(0x86, 0xEF, 0xAC)
    };
    let col_num = if is_light {
        glyphon::Color::rgb(0xC2, 0x41, 0x0C)
    } else {
        glyphon::Color::rgb(0xFD, 0xBA, 0x74)
    };
    let col_type = if is_light {
        glyphon::Color::rgb(0x03, 0x69, 0xA1)
    } else {
        glyphon::Color::rgb(0x7D, 0xD3, 0xFC)
    };
    let col_kw = theme.text_accent;
    let col_comment = theme.text_secondary;
    let col_plain = theme.text_primary;

    let lang_l = lang.to_ascii_lowercase();
    let hash_comment = matches!(
        lang_l.as_str(),
        "sh" | "bash"
            | "zsh"
            | "shell"
            | "py"
            | "python"
            | "toml"
            | "yaml"
            | "yml"
            | "conf"
            | "ini"
            | "rb"
            | "ruby"
            | "nix"
    );
    let dash_comment = matches!(lang_l.as_str(), "sql" | "lua" | "hs" | "haskell");

    let mut out: Vec<TextSpan> = Vec::new();
    let mut plain = String::new();
    let flush_plain = |plain: &mut String, out: &mut Vec<TextSpan>| {
        if !plain.is_empty() {
            out.push(TextSpan {
                text: std::mem::take(plain),
                bold: false,
                italic: false,
                mono: true,
                color: Some(col_plain),
            });
        }
    };

    let bytes = code.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let rest = &code[i..];

        // 1. Line comments: //, #, --
        let is_line_comment = rest.starts_with("//")
            || (hash_comment && bytes[i] == b'#')
            || (dash_comment && rest.starts_with("--"));
        if is_line_comment {
            flush_plain(&mut plain, &mut out);
            let end = rest.find('\n').map_or(bytes.len(), |p| i + p);
            out.push(TextSpan {
                text: code[i..end].to_string(),
                bold: false,
                italic: true,
                mono: true,
                color: Some(col_comment),
            });
            i = end;
            continue;
        }

        // 2. Block comments: /* ... */
        if let Some(comment) = rest.strip_prefix("/*") {
            flush_plain(&mut plain, &mut out);
            let end = comment.find("*/").map_or(bytes.len(), |p| i + 2 + p + 2);
            out.push(TextSpan {
                text: code[i..end].to_string(),
                bold: false,
                italic: true,
                mono: true,
                color: Some(col_comment),
            });
            i = end;
            continue;
        }

        // 3. String literals: "..." or '...'
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            // Avoid treating Rust lifetimes ('a, 'static) as single-quoted strings
            if quote == b'\''
                && (lang_l == "rs" || lang_l == "rust")
                && i + 1 < bytes.len()
                && bytes[i + 1].is_ascii_alphabetic()
                && (i + 2 >= bytes.len() || bytes[i + 2] != b'\'')
            {
                let mut j = i + 1;
                while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                    j += 1;
                }
                flush_plain(&mut plain, &mut out);
                out.push(TextSpan {
                    text: code[i..j].to_string(),
                    bold: false,
                    italic: true,
                    mono: true,
                    color: Some(col_type),
                });
                i = j;
                continue;
            }
            flush_plain(&mut plain, &mut out);
            let mut j = i + 1;
            while j < bytes.len() {
                if bytes[j] == b'\\' && j + 1 < bytes.len() {
                    j += 2;
                    continue;
                }
                if bytes[j] == quote {
                    j += 1;
                    break;
                }
                if bytes[j] == b'\n' {
                    break;
                }
                j += 1;
            }
            out.push(TextSpan {
                text: code[i..j].to_string(),
                bold: false,
                italic: false,
                mono: true,
                color: Some(col_str),
            });
            i = j;
            continue;
        }

        // 4. Number literals
        if bytes[i].is_ascii_digit()
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
        {
            flush_plain(&mut plain, &mut out);
            let mut j = i + 1;
            while j < bytes.len()
                && (bytes[j].is_ascii_hexdigit()
                    || bytes[j] == b'_'
                    || bytes[j] == b'.'
                    || bytes[j] == b'x'
                    || bytes[j] == b'X')
            {
                j += 1;
            }
            out.push(TextSpan {
                text: code[i..j].to_string(),
                bold: false,
                italic: false,
                mono: true,
                color: Some(col_num),
            });
            i = j;
            continue;
        }

        // 5. Identifiers: keywords & PascalCase types
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let mut j = i + 1;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_') {
                j += 1;
            }
            let word = &code[i..j];
            if is_code_keyword(word) {
                flush_plain(&mut plain, &mut out);
                out.push(TextSpan {
                    text: word.to_string(),
                    bold: true,
                    italic: false,
                    mono: true,
                    color: Some(col_kw),
                });
            } else if is_pascal_type(word) {
                flush_plain(&mut plain, &mut out);
                out.push(TextSpan {
                    text: word.to_string(),
                    bold: false,
                    italic: false,
                    mono: true,
                    color: Some(col_type),
                });
            } else {
                plain.push_str(word);
            }
            i = j;
            continue;
        }

        let ch = rest.chars().next().unwrap();
        plain.push(ch);
        i += ch.len_utf8();
    }

    flush_plain(&mut plain, &mut out);
    out
}

fn is_code_keyword(w: &str) -> bool {
    matches!(
        w,
        "fn" | "let"
            | "mut"
            | "pub"
            | "struct"
            | "enum"
            | "impl"
            | "trait"
            | "type"
            | "where"
            | "match"
            | "if"
            | "else"
            | "for"
            | "while"
            | "loop"
            | "break"
            | "continue"
            | "return"
            | "async"
            | "await"
            | "use"
            | "mod"
            | "crate"
            | "super"
            | "self"
            | "const"
            | "static"
            | "ref"
            | "move"
            | "in"
            | "as"
            | "true"
            | "false"
            | "def"
            | "class"
            | "import"
            | "from"
            | "export"
            | "default"
            | "function"
            | "var"
            | "new"
            | "try"
            | "catch"
            | "throw"
            | "null"
            | "undefined"
            | "None"
            | "Some"
            | "Ok"
            | "Err"
            | "then"
            | "fi"
            | "do"
            | "done"
            | "local"
            | "echo"
            | "SELECT"
            | "FROM"
            | "WHERE"
            | "INSERT"
            | "UPDATE"
            | "DELETE"
            | "JOIN"
    )
}

fn is_pascal_type(w: &str) -> bool {
    let mut chars = w.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_uppercase() && chars.any(|c| c.is_ascii_lowercase())
}

/// Tail-aligned streaming token fade plan (diffs.com/words "A softer arrival").
/// Existing prefix text stays at alpha = 1.0 (zero jitter), while newly arrived
/// tail chunks ease in smoothly over STREAM_FADE_MS (180ms cubic ease-out).
struct StreamFadePlan {
    /// Sorted non-overlapping intervals: (start_byte, end_byte, alpha_0_to_1)
    segments: Vec<(usize, usize, f32)>,
}

impl StreamFadePlan {
    fn build(blocks: &[MdBlock], marks: &[StreamChunkMark], now: Instant) -> Option<Self> {
        if marks.is_empty() {
            return None;
        }
        let total_bytes = measure_blocks_visible_bytes(blocks);
        if total_bytes == 0 {
            return None;
        }
        let mut cursor_end = total_bytes;
        let mut segments = Vec::new();
        for m in marks.iter().rev() {
            if cursor_end == 0 {
                break;
            }
            let elapsed_ms = now.duration_since(m.arrived_at).as_secs_f32() * 1000.0;
            if elapsed_ms >= STREAM_FADE_MS {
                break;
            }
            let t = (elapsed_ms / STREAM_FADE_MS).clamp(0.0, 1.0);
            let ease = 1.0 - (1.0 - t).powi(3);
            let alpha = 0.08 + 0.92 * ease;
            let start = cursor_end.saturating_sub(m.bytes.max(1));
            segments.push((start, cursor_end, alpha));
            cursor_end = start;
        }
        if segments.is_empty() {
            return None;
        }
        segments.reverse();
        Some(Self { segments })
    }

    fn apply(
        &self,
        spans: Vec<TextSpan>,
        base_color: glyphon::Color,
        offset: &mut usize,
    ) -> Vec<TextSpan> {
        let fade_start = self.segments.first().map_or(usize::MAX, |s| s.0);
        let total_span_len: usize = spans.iter().map(|sp| sp.text.len()).sum();
        let block_start = *offset;
        *offset += total_span_len;

        // Fast path: entire span group is already settled prefix text -> zero allocation
        if block_start + total_span_len <= fade_start {
            return spans;
        }

        let mut out = Vec::with_capacity(spans.len() + 2);
        let mut pos = block_start;
        for sp in spans {
            let len = sp.text.len();
            let sp_start = pos;
            let sp_end = pos + len;
            pos = sp_end;

            if sp_end <= fade_start || len == 0 {
                out.push(sp);
                continue;
            }

            let col = sp.color.unwrap_or(base_color);
            let mut local = 0usize;
            while local < len {
                let abs_pos = sp_start + local;
                let (next_abs, alpha) = self.interval_at(abs_pos, sp_end);
                let mut local_end = (next_abs - sp_start).min(len);
                // Ensure UTF-8 char boundary
                while local_end < len && !sp.text.is_char_boundary(local_end) {
                    local_end += 1;
                }
                if local_end <= local {
                    let ch_len = sp.text[local..].chars().next().map_or(1, |c| c.len_utf8());
                    local_end = (local + ch_len).min(len);
                }
                let [r, g, b, a] = col.as_rgba();
                let faded = if alpha >= 0.995 {
                    col
                } else {
                    glyphon::Color::rgba(r, g, b, ((a as f32) * alpha).round() as u8)
                };
                out.push(TextSpan {
                    text: sp.text[local..local_end].to_string(),
                    bold: sp.bold,
                    italic: sp.italic,
                    mono: sp.mono,
                    color: Some(faded),
                });
                local = local_end;
            }
        }
        out
    }

    fn interval_at(&self, abs_pos: usize, limit: usize) -> (usize, f32) {
        for &(s, e, a) in &self.segments {
            if abs_pos < s {
                return (s.min(limit), 1.0);
            }
            if abs_pos >= s && abs_pos < e {
                return (e.min(limit), a);
            }
        }
        (limit, 1.0)
    }
}

fn measure_blocks_visible_bytes(blocks: &[MdBlock]) -> usize {
    let mut total = 0usize;
    for b in blocks {
        match b {
            MdBlock::Heading { spans, .. }
            | MdBlock::BlockQuote { spans }
            | MdBlock::Paragraph { spans } => {
                total += spans.iter().map(|s| s.text.len()).sum::<usize>();
            }
            MdBlock::ListItem { marker, spans, .. } => {
                total += marker.len() + 1 + spans.iter().map(|s| s.text.len()).sum::<usize>();
            }
            MdBlock::CodeBlock { code, .. } => {
                total += code.len();
            }
            MdBlock::TableRow { cells, .. } => {
                for cell in cells {
                    total += cell.iter().map(|s| s.text.len()).sum::<usize>();
                }
            }
            MdBlock::Rule => {}
        }
    }
    total
}

pub(crate) fn measure_markdown_height(
    theme: &Theme,
    blocks: &[MdBlock],
    text_w: f32,
    out_fs: f32,
    s: f32,
    measurer: &mut dyn TextMeasurer,
) -> f32 {
    let block_gap = 6.0 * s;
    let mut total_h = 0.0f32;
    for (idx, b) in blocks.iter().enumerate() {
        if idx > 0 {
            total_h += block_gap;
        }
        let bh = match b {
            MdBlock::Heading { level, spans } => {
                let mult = match level {
                    1 => 1.28,
                    2 => 1.15,
                    _ => 1.06,
                };
                let fs = out_fs * mult;
                let ts = md_spans_to_text_spans(theme, spans, theme.text_accent);
                let h = measurer.measure_rich_text_height(&ts, text_w, fs, 1.25);
                h + 4.0 * s
            }
            MdBlock::CodeBlock { code, .. } => {
                let code_fs = (out_fs * 0.90).max(10.0 * s);
                let pad = 8.0 * s;
                let lang_h = 20.0 * s;
                let ts = [TextSpan {
                    text: code.clone(),
                    bold: false,
                    italic: false,
                    mono: true,
                    color: Some(theme.text_primary),
                }];
                let h = measurer.measure_rich_text_height(
                    &ts,
                    (text_w - pad * 2.0).max(20.0),
                    code_fs,
                    1.25,
                );
                pad * 2.0 + lang_h + h
            }
            MdBlock::BlockQuote { spans } => {
                let ts = md_spans_to_text_spans(theme, spans, theme.text_secondary);
                let q_w = (text_w - 14.0 * s).max(20.0);
                let h = measurer.measure_rich_text_height(&ts, q_w, out_fs, 1.25);
                h + 6.0 * s
            }
            MdBlock::ListItem {
                marker,
                indent,
                spans,
            } => {
                let indent_px = (*indent as f32) * 12.0 * s;
                let mut ts = vec![TextSpan {
                    text: format!("{marker} "),
                    bold: true,
                    italic: false,
                    mono: false,
                    color: Some(theme.text_accent),
                }];
                ts.extend(md_spans_to_text_spans(theme, spans, theme.text_primary));
                let lw = (text_w - 8.0 * s - indent_px).max(20.0);
                measurer.measure_rich_text_height(&ts, lw, out_fs, 1.25)
            }
            MdBlock::TableRow { cells, .. } => {
                let cols = cells.len().max(1);
                let col_w = (text_w / cols as f32 - 6.0 * s).max(20.0);
                let mut max_ch = out_fs * 1.25;
                for cell in cells {
                    let ts = md_spans_to_text_spans(theme, cell, theme.text_primary);
                    let ch = measurer.measure_rich_text_height(&ts, col_w, out_fs * 0.92, 1.25);
                    if ch > max_ch {
                        max_ch = ch;
                    }
                }
                max_ch + 8.0 * s
            }
            MdBlock::Rule => 8.0 * s,
            MdBlock::Paragraph { spans } => {
                let ts = md_spans_to_text_spans(theme, spans, theme.text_primary);
                measurer.measure_rich_text_height(&ts, text_w, out_fs, 1.25)
            }
        };
        total_h += bh;
    }
    total_h.max(out_fs * 1.25)
}

#[allow(clippy::too_many_arguments)]
fn draw_box_selection_rects(
    theme: &Theme,
    output_sel: Option<OutputSelection>,
    box_id: usize,
    text: &str,
    spans: &[TextSpan],
    left: f32,
    top: f32,
    width: f32,
    font_size: f32,
    bold: bool,
    s: f32,
    clip_top: f32,
    clip_bottom: f32,
    measurer: &mut dyn TextMeasurer,
    capsules: &mut Vec<CapsuleInstance>,
) {
    let Some((sel_s, sel_e)) = output_sel.and_then(|sel| sel.range_for_box(box_id, text.len()))
    else {
        return;
    };
    let rects = measurer.measure_selection_range_rects_rich(
        spans, text, width, 100_000.0, font_size, bold, sel_s, sel_e,
    );
    let sel_col = [theme.accent[0], theme.accent[1], theme.accent[2], 0.34];
    for [rx, ry, rw, rh] in rects {
        let r_top = (top + ry).max(clip_top);
        let r_bot = (top + ry + rh).min(clip_bottom);
        if r_bot > r_top {
            capsules.push(CapsuleInstance {
                rect: [left + rx - 2.0 * s, r_top, rw + 4.0 * s, r_bot - r_top],
                params: [3.0 * s, 0.0, 0.0, 0.0],
                bg_color: sel_col,
                border_color: [0.0; 4],
                accent_color: [0.0; 4],
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_markdown_blocks(
    theme: &Theme,
    blocks: &[MdBlock],
    body_left: f32,
    body_top: f32,
    body_w: f32,
    out_fs: f32,
    s: f32,
    clip_top: f32,
    clip_bottom: f32,
    card_idx: usize,
    message: Option<(usize, crate::config::UiLanguage)>,
    copied_code_block: Option<(usize, usize)>,
    anim_copy_t: f32,
    hovered_action: Option<ClickAction>,
    anim_hover_t: f32,
    output_sel: Option<OutputSelection>,
    fade_marks: Option<&[StreamChunkMark]>,
    measurer: &mut dyn TextMeasurer,
    capsules: &mut Vec<CapsuleInstance>,
    icons: &mut Vec<IconItem>,
    texts: &mut Vec<TextItem>,
    hitboxes: &mut Vec<HitBox>,
    output_text_boxes: &mut Vec<OutputTextBox>,
) -> f32 {
    let block_gap = 6.0 * s;
    let mut y = body_top;
    let fade_plan = fade_marks.and_then(|m| StreamFadePlan::build(blocks, m, Instant::now()));
    let mut vis_offset = 0usize;

    for (idx, b) in blocks.iter().enumerate() {
        if idx > 0 {
            y += block_gap;
        }
        // 블록별 고유 ID를 부여해 드래그 선택과 Ctrl+C가 정확한 블록을 가리키도록 보장
        let block_box_id = (card_idx + 1) * 10_000 + idx * 32;
        match b {
            MdBlock::Heading { level, spans } => {
                let mult = match level {
                    1 => 1.28,
                    2 => 1.15,
                    _ => 1.06,
                };
                let fs = out_fs * mult;
                let mut ts = md_spans_to_text_spans(theme, spans, theme.text_accent);
                if let Some(plan) = &fade_plan {
                    ts = plan.apply(ts, theme.text_accent, &mut vis_offset);
                }
                let h = measurer.measure_rich_text_height(&ts, body_w, fs, 1.25);
                if y + h > clip_top && y < clip_bottom {
                    let plain = spans_plain_text(spans);
                    draw_box_selection_rects(
                        theme,
                        output_sel,
                        block_box_id,
                        &plain,
                        &ts,
                        body_left,
                        y,
                        body_w,
                        fs,
                        true,
                        s,
                        clip_top,
                        clip_bottom,
                        measurer,
                        capsules,
                    );
                    output_text_boxes.push(OutputTextBox {
                        card_idx: block_box_id,
                        text: plain.clone(),
                        left: body_left,
                        top: y,
                        width: body_w,
                        bottom: y + h,
                        font_size: fs,
                        clip_top,
                        clip_bottom,
                    });
                    texts.push(TextItem {
                        text: plain,
                        spans: ts,
                        left: body_left,
                        top: y,
                        width: body_w,
                        height: h + 2.0 * s,
                        font_size: fs,
                        color: theme.text_accent,
                        bold: true,
                        align: TextAlign::Left,
                        clip_y: Some([clip_top, clip_bottom]),
                    });
                }
                y += h + 4.0 * s;
            }
            MdBlock::CodeBlock { lang, code, closed } => {
                let code_fs = (out_fs * 0.90).max(10.0 * s);
                let pad = 8.0 * s;
                let lang_h = 20.0 * s;
                let inner_w = (body_w - pad * 2.0).max(20.0);
                let mut ts = highlight_code_spans(theme, lang, code);
                if let Some(plan) = &fade_plan {
                    ts = plan.apply(ts, theme.text_primary, &mut vis_offset);
                }
                let text_h = measurer.measure_rich_text_height(&ts, inner_w, code_fs, 1.25);
                let box_h = pad * 2.0 + lang_h + text_h;
                if y + box_h > clip_top && y < clip_bottom {
                    let d_top = y.max(clip_top);
                    let d_bot = (y + box_h).min(clip_bottom);
                    let code_bg = if theme.is_light > 0.5 {
                        theme::srgb_hex_to_linear(0xED, 0xEC, 0xE8, 0.85)
                    } else {
                        theme::srgb_hex_to_linear(0x14, 0x16, 0x1A, 0.72)
                    };
                    capsules.push(CapsuleInstance {
                        rect: [body_left, d_top, body_w, (d_bot - d_top).max(1.0)],
                        params: [8.0 * s, 1.0 * s, 0.0, 0.0],
                        bg_color: code_bg,
                        border_color: theme.hairline_border,
                        accent_color: theme.accent,
                    });
                    if y + pad + lang_h > clip_top && y + pad < clip_bottom {
                        let lang_disp = if lang.is_empty() {
                            "code"
                        } else {
                            lang.as_str()
                        };
                        let mut lang_w = (inner_w - 28.0 * s).max(24.0 * s);
                        let mut lang_fs = (out_fs * 0.78).max(9.0 * s);
                        if let Some((m_idx, ui_lang)) = message {
                            let offer = *closed && terminal_command(lang, code).is_some();
                            let cp_sz = if offer { 24.0 * s } else { 22.0 * s };
                            let inset = if offer && inner_w < 100.0 * s { 3.0 * s } else { pad };
                            let cp_x = body_left + body_w - inset - cp_sz;
                            let cp_y = y + pad + lang_h - cp_sz;
                            if cp_y >= clip_top && cp_y + cp_sz <= clip_bottom {
                                let is_copied = copied_code_block == Some((m_idx, idx));
                                let cp_t = if is_copied {
                                    anim_copy_t.max(0.01)
                                } else {
                                    0.0
                                };
                                let mut cp_ui = UiFrame::new(s, theme, hovered_action)
                                    .with_hover_t(anim_hover_t);
                                if offer {
                                    let right = cp_x - 4.0 * s;
                                    let room = right - body_left - 3.0 * s;
                                    let (label, width) = if room >= 108.0 * s {
                                        (ui_lang.pick("복사 → 터미널", "Copy → Terminal"), 108.0 * s)
                                    } else {
                                        (ui_lang.pick("복사→터미널", "Copy→Term"), 72.0 * s)
                                    };
                                    if room >= width {
                                        let left = right - width;
                                        lang_w = left - body_left - pad - 4.0 * s;
                                        lang_fs = lang_fs.clamp(10.0 * s, 15.0 * s);
                                        cp_ui.button_styled(
                                            super::ButtonStyle::Secondary,
                                            [left, cp_y, width, cp_sz, 6.0 * s],
                                            label,
                                            (11.0 * s, theme.text_accent),
                                            super::ButtonFlags {
                                                active: false,
                                                force_hover: false,
                                                bold: false,
                                            },
                                            ClickAction::CopyToTerminal(m_idx, idx),
                                        );
                                    }
                                }
                                cp_ui.animated_copy_button(
                                    cp_x,
                                    cp_y,
                                    cp_sz,
                                    cp_t,
                                    ClickAction::CopyCodeBlock(m_idx, idx),
                                );
                                capsules.extend(cp_ui.capsules);
                                icons.extend(cp_ui.icons);
                                texts.extend(cp_ui.texts);
                                hitboxes.extend(cp_ui.hitboxes);
                            }
                        }
                        if lang_w >= 24.0 * s {
                            texts.push(TextItem {
                                text: if lang_w < inner_w - 28.0 * s {
                                    super::popover::fit_label(lang_disp, lang_w, lang_fs)
                                } else {
                                    lang_disp.to_owned()
                                },
                                spans: Vec::new(),
                                left: body_left + pad,
                                top: y + pad - s,
                                width: lang_w,
                                height: lang_h,
                                font_size: lang_fs,
                                color: theme.text_secondary,
                                bold: true,
                                align: TextAlign::Left,
                                clip_y: Some([clip_top, clip_bottom]),
                            });
                        }
                    }
                    let code_top = y + pad + lang_h;
                    draw_box_selection_rects(
                        theme,
                        output_sel,
                        block_box_id,
                        code,
                        &ts,
                        body_left + pad,
                        code_top,
                        inner_w,
                        code_fs,
                        false,
                        s,
                        clip_top,
                        clip_bottom,
                        measurer,
                        capsules,
                    );
                    output_text_boxes.push(OutputTextBox {
                        card_idx: block_box_id,
                        text: code.clone(),
                        left: body_left + pad,
                        top: code_top,
                        width: inner_w,
                        bottom: code_top + text_h,
                        font_size: code_fs,
                        clip_top,
                        clip_bottom,
                    });
                    texts.push(TextItem {
                        text: code.clone(),
                        spans: ts,
                        left: body_left + pad,
                        top: code_top,
                        width: inner_w,
                        height: text_h + 2.0 * s,
                        font_size: code_fs,
                        color: theme.text_primary,
                        bold: false,
                        align: TextAlign::Left,
                        clip_y: Some([clip_top, clip_bottom]),
                    });
                }
                y += box_h;
            }
            MdBlock::BlockQuote { spans } => {
                let mut ts = md_spans_to_text_spans(theme, spans, theme.text_secondary);
                if let Some(plan) = &fade_plan {
                    ts = plan.apply(ts, theme.text_secondary, &mut vis_offset);
                }
                let q_left = body_left + 14.0 * s;
                let q_w = (body_w - 14.0 * s).max(20.0);
                let text_h = measurer.measure_rich_text_height(&ts, q_w, out_fs, 1.25);
                let box_h = text_h + 6.0 * s;
                if y + box_h > clip_top && y < clip_bottom {
                    let d_top = y.max(clip_top);
                    let d_bot = (y + box_h).min(clip_bottom);
                    capsules.push(CapsuleInstance {
                        rect: [
                            body_left + 2.0 * s,
                            d_top,
                            3.0 * s,
                            (d_bot - d_top).max(1.0),
                        ],
                        params: [1.5 * s, 0.0, 0.0, 0.0],
                        bg_color: theme.accent,
                        border_color: [0.0; 4],
                        accent_color: theme.accent,
                    });
                    let plain = spans_plain_text(spans);
                    let text_top = y + 3.0 * s;
                    draw_box_selection_rects(
                        theme,
                        output_sel,
                        block_box_id,
                        &plain,
                        &ts,
                        q_left,
                        text_top,
                        q_w,
                        out_fs,
                        false,
                        s,
                        clip_top,
                        clip_bottom,
                        measurer,
                        capsules,
                    );
                    output_text_boxes.push(OutputTextBox {
                        card_idx: block_box_id,
                        text: plain.clone(),
                        left: q_left,
                        top: text_top,
                        width: q_w,
                        bottom: text_top + text_h,
                        font_size: out_fs,
                        clip_top,
                        clip_bottom,
                    });
                    texts.push(TextItem {
                        text: plain,
                        spans: ts,
                        left: q_left,
                        top: text_top,
                        width: q_w,
                        height: text_h + 2.0 * s,
                        font_size: out_fs,
                        color: theme.text_secondary,
                        bold: false,
                        align: TextAlign::Left,
                        clip_y: Some([clip_top, clip_bottom]),
                    });
                }
                y += box_h;
            }
            MdBlock::ListItem {
                marker,
                indent,
                spans,
            } => {
                let indent_px = (*indent as f32) * 12.0 * s;
                let l_left = body_left + 8.0 * s + indent_px;
                let l_w = (body_w - 8.0 * s - indent_px).max(20.0);
                let mut ts = vec![TextSpan {
                    text: format!("{marker} "),
                    bold: true,
                    italic: false,
                    mono: false,
                    color: Some(theme.text_accent),
                }];
                ts.extend(md_spans_to_text_spans(theme, spans, theme.text_primary));
                if let Some(plan) = &fade_plan {
                    ts = plan.apply(ts, theme.text_primary, &mut vis_offset);
                }
                let h = measurer.measure_rich_text_height(&ts, l_w, out_fs, 1.25);
                if y + h > clip_top && y < clip_bottom {
                    let plain = format!("{marker} {}", spans_plain_text(spans));
                    draw_box_selection_rects(
                        theme,
                        output_sel,
                        block_box_id,
                        &plain,
                        &ts,
                        l_left,
                        y,
                        l_w,
                        out_fs,
                        false,
                        s,
                        clip_top,
                        clip_bottom,
                        measurer,
                        capsules,
                    );
                    output_text_boxes.push(OutputTextBox {
                        card_idx: block_box_id,
                        text: plain.clone(),
                        left: l_left,
                        top: y,
                        width: l_w,
                        bottom: y + h,
                        font_size: out_fs,
                        clip_top,
                        clip_bottom,
                    });
                    texts.push(TextItem {
                        text: plain,
                        spans: ts,
                        left: l_left,
                        top: y,
                        width: l_w,
                        height: h + 2.0 * s,
                        font_size: out_fs,
                        color: theme.text_primary,
                        bold: false,
                        align: TextAlign::Left,
                        clip_y: Some([clip_top, clip_bottom]),
                    });
                }
                y += h;
            }
            MdBlock::TableRow { cells, is_header } => {
                let cols = cells.len().max(1);
                let col_full = body_w / cols as f32;
                let col_w = (col_full - 6.0 * s).max(20.0);
                let row_fs = out_fs * 0.92;
                let mut max_ch = row_fs * 1.25;
                for cell in cells {
                    let ts = md_spans_to_text_spans(theme, cell, theme.text_primary);
                    let ch = measurer.measure_rich_text_height(&ts, col_w, row_fs, 1.25);
                    if ch > max_ch {
                        max_ch = ch;
                    }
                }
                let row_h = max_ch + 8.0 * s;
                let visible = y + row_h > clip_top && y < clip_bottom;
                if visible {
                    let d_top = y.max(clip_top);
                    let d_bot = (y + row_h).min(clip_bottom);
                    if *is_header {
                        capsules.push(CapsuleInstance {
                            rect: [body_left, d_top, body_w, (d_bot - d_top).max(1.0)],
                            params: [4.0 * s, 0.0, 0.0, 0.0],
                            bg_color: theme.bg_surface_high,
                            border_color: [0.0; 4],
                            accent_color: [0.0; 4],
                        });
                    }
                    if y + row_h - 1.0 * s >= clip_top && y + row_h <= clip_bottom {
                        capsules.push(CapsuleInstance {
                            rect: [body_left, y + row_h - 1.0 * s, body_w, 1.0 * s],
                            params: [0.0, 0.0, 0.0, 0.0],
                            bg_color: theme.hairline_border,
                            border_color: [0.0; 4],
                            accent_color: [0.0; 4],
                        });
                    }
                }
                for (c_idx, cell) in cells.iter().enumerate() {
                    let col = if *is_header {
                        theme.text_accent
                    } else {
                        theme.text_primary
                    };
                    let mut ts = md_spans_to_text_spans(theme, cell, col);
                    if *is_header {
                        for sp in &mut ts {
                            sp.bold = true;
                        }
                    }
                    if let Some(plan) = &fade_plan {
                        ts = plan.apply(ts, col, &mut vis_offset);
                    }
                    if visible {
                        let cell_plain = spans_plain_text(cell);
                        let cell_left = body_left + (c_idx as f32) * col_full + 3.0 * s;
                        let cell_top = y + 4.0 * s;
                        let cell_box_id = block_box_id + c_idx;
                        draw_box_selection_rects(
                            theme,
                            output_sel,
                            cell_box_id,
                            &cell_plain,
                            &ts,
                            cell_left,
                            cell_top,
                            col_w,
                            row_fs,
                            *is_header,
                            s,
                            clip_top,
                            clip_bottom,
                            measurer,
                            capsules,
                        );
                        output_text_boxes.push(OutputTextBox {
                            card_idx: cell_box_id,
                            text: cell_plain.clone(),
                            left: cell_left,
                            top: cell_top,
                            width: col_w,
                            bottom: cell_top + max_ch,
                            font_size: row_fs,
                            clip_top,
                            clip_bottom,
                        });
                        texts.push(TextItem {
                            text: cell_plain,
                            spans: ts,
                            left: cell_left,
                            top: cell_top,
                            width: col_w,
                            height: max_ch + 2.0 * s,
                            font_size: row_fs,
                            color: col,
                            bold: *is_header,
                            align: TextAlign::Left,
                            clip_y: Some([clip_top, clip_bottom]),
                        });
                    }
                }
                y += row_h;
            }
            MdBlock::Rule => {
                let rule_y = y + 3.5 * s;
                if rule_y >= clip_top && rule_y + 1.0 * s <= clip_bottom {
                    capsules.push(CapsuleInstance {
                        rect: [body_left, rule_y, body_w, 1.0 * s],
                        params: [0.0, 0.0, 0.0, 0.0],
                        bg_color: theme.hairline_border,
                        border_color: [0.0; 4],
                        accent_color: [0.0; 4],
                    });
                }
                y += 8.0 * s;
            }
            MdBlock::Paragraph { spans } => {
                let mut ts = md_spans_to_text_spans(theme, spans, theme.text_primary);
                if let Some(plan) = &fade_plan {
                    ts = plan.apply(ts, theme.text_primary, &mut vis_offset);
                }
                let h = measurer.measure_rich_text_height(&ts, body_w, out_fs, 1.25);
                if y + h > clip_top && y < clip_bottom {
                    let plain = spans_plain_text(spans);
                    draw_box_selection_rects(
                        theme,
                        output_sel,
                        block_box_id,
                        &plain,
                        &ts,
                        body_left,
                        y,
                        body_w,
                        out_fs,
                        false,
                        s,
                        clip_top,
                        clip_bottom,
                        measurer,
                        capsules,
                    );
                    output_text_boxes.push(OutputTextBox {
                        card_idx: block_box_id,
                        text: plain.clone(),
                        left: body_left,
                        top: y,
                        width: body_w,
                        bottom: y + h,
                        font_size: out_fs,
                        clip_top,
                        clip_bottom,
                    });
                    texts.push(TextItem {
                        text: plain,
                        spans: ts,
                        left: body_left,
                        top: y,
                        width: body_w,
                        height: h + 2.0 * s,
                        font_size: out_fs,
                        color: theme.text_primary,
                        bold: false,
                        align: TextAlign::Left,
                        clip_y: Some([clip_top, clip_bottom]),
                    });
                }
                y += h;
            }
        }
    }
    // Read-only previews cache these primitives and need the exact painted
    // height, including rules and spacing, without a second shaping pass.
    y - body_top
}

pub(crate) fn estimate_wrapped_lines(text: &str, max_width: f32, font_size: f32) -> usize {
    let max_w = max_width.max(font_size);
    let mut lines = 0usize;
    for raw_line in text.lines() {
        let mut cur_w = 0.0f32;
        let mut line_count = 1usize;
        for ch in raw_line.chars() {
            let cw = if (ch as u32) > 0x7F {
                font_size * 1.02
            } else {
                font_size * 0.56
            };
            if cur_w + cw > max_w && cur_w > 0.0 {
                line_count += 1;
                cur_w = cw;
            } else {
                cur_w += cw;
            }
        }
        lines += line_count;
    }
    lines.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_copy_accepts_only_one_explicit_shell_line() {
        for lang in ["sh", "Bash", "ZSH", "shell", "FiSh"] {
            assert_eq!(terminal_command(lang, " \n  echo 한글  \n\n"), Some("  echo 한글  "));
        }
        for lang in ["", "console", "shell-session", "bash extra", "python"] {
            assert_eq!(terminal_command(lang, "pwd"), None);
        }
        for code in [
            "", "  \n ", "  # note", "$ pwd", " % pwd", "❯ pwd", "me@host:~$ pwd", "a\nb", "a\n\nb",
            "pwd\r\n", "\t\npwd", "pwd\x1b", "pwd\0", "pwd\u{85}", "pwd\u{2028}",
            "pwd\u{2029}", "pwd\u{202e}", "\u{2066}pwd", "pwd\u{061c}",
        ] {
            assert_eq!(terminal_command("sh", code), None, "{code:?}");
        }
        assert!(matches!(&parse_markdown("```sh\npwd")[0], MdBlock::CodeBlock { closed: false, .. }));
    }

    #[test]
    fn parse_markdown_handles_blocks_and_inline_styles() {
        let md = "# Title\n\nHello **bold** and `code` with [link](https://x)\n\n```rust\nfn f() {}\n```\n- item 1\n---";
        let blocks = parse_markdown(md);
        assert!(matches!(&blocks[0], MdBlock::Heading { level: 1, .. }));
        assert!(
            matches!(&blocks[1], MdBlock::Paragraph { spans } if spans.iter().any(|s| s.bold && s.text == "bold") && spans.iter().any(|s| s.code && s.text == "code") && spans.iter().any(|s| s.is_link && s.text == "link"))
        );
        assert!(
            matches!(&blocks[2], MdBlock::CodeBlock { lang, code, closed: true } if lang == "rust" && code == "fn f() {}")
        );
        assert!(matches!(&blocks[3], MdBlock::ListItem { marker, .. } if marker == "•"));
        assert!(matches!(&blocks[4], MdBlock::Rule));
    }

    #[test]
    fn streaming_incomplete_markdown_stabilizes_unclosed_tokens() {
        let spans_bold = parse_inline_opts("Hello **streaming", true);
        assert!(spans_bold.iter().any(|s| s.bold && s.text == "streaming"));

        let spans_code = parse_inline_opts("Run `cargo test", true);
        assert!(spans_code.iter().any(|s| s.code && s.text == "cargo test"));

        let spans_link = parse_inline_opts("See [Words](https://diffs.com", true);
        assert!(spans_link.iter().any(|s| s.is_link && s.text == "Words"));
        assert!(!spans_link.iter().any(|s| s.text.contains("https://")));

        let spans_italic = parse_inline_opts("A *softer arrival", true);
        assert!(
            spans_italic
                .iter()
                .any(|s| s.italic && s.text == "softer arrival")
        );
    }

    #[test]
    fn syntax_highlighter_classifies_rust_tokens() {
        let theme = crate::theme::Theme::from_mode(crate::theme::ThemeMode::Dark);
        let code = "// comment\npub fn main() -> String { let n = 42; \"ok\" }";
        let spans = highlight_code_spans(&theme, "rust", code);
        assert!(
            spans
                .iter()
                .any(|s| s.italic && s.text.contains("// comment"))
        );
        assert!(spans.iter().any(|s| s.bold && s.text == "fn"));
        assert!(spans.iter().any(|s| s.text == "String"));
        assert!(spans.iter().any(|s| s.text == "42"));
        assert!(spans.iter().any(|s| s.text == "\"ok\""));
        let reconstructed: String = spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(reconstructed, code);
    }

    #[test]
    fn tail_fade_plan_preserves_prefix_and_fades_new_tail() {
        let now = Instant::now();
        let blocks = parse_markdown("Hello world streaming");
        let marks = vec![StreamChunkMark {
            bytes: "streaming".len(),
            arrived_at: now,
        }];
        let plan = StreamFadePlan::build(&blocks, &marks, now).expect("fade plan should exist");
        let base = glyphon::Color::rgba(255, 255, 255, 255);
        let spans = vec![TextSpan {
            text: "Hello world streaming".to_string(),
            bold: false,
            italic: false,
            mono: false,
            color: Some(base),
        }];
        let mut offset = 0usize;
        let out = plan.apply(spans, base, &mut offset);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].text, "Hello world ");
        assert_eq!(out[0].color.unwrap().a(), 255);
        assert_eq!(out[1].text, "streaming");
        assert!(out[1].color.unwrap().a() < 60);
    }
}
