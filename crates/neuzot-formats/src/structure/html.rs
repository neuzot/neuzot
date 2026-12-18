//! Only text nodes can contribute visible content. No attribute, URL,
// embedded document or raw script/style body is handed to the renderer.
use tree_sitter::Node;

use super::{Diagnostic, Format, MAX_DEPTH, Outline, Result, RowKind, checked_tree};

pub(super) fn render(out: &mut Outline<'_>) -> Result {
    let tree = checked_tree(Format::Html, out.text)?;
    let mut buffer = Run::default();
    let style = Style {
        kind: RowKind::Text,
        indent: 0,
    };
    walk(out, tree.root_node(), style, 0, &mut buffer)?;
    buffer.flush(out, style)
}

#[derive(Clone, Copy)]
struct Style {
    kind: RowKind,
    indent: usize,
}

#[derive(Default)]
struct Run {
    value: String,
    start: Option<usize>,
}

impl Run {
    fn append(&mut self, at: usize, text: &str, style: Style) {
        if !text.is_empty() && (style.kind == RowKind::Code || !text.trim_ascii().is_empty()) {
            self.start.get_or_insert(at);
        }
        self.value.push_str(text);
    }

    fn flush(&mut self, out: &mut Outline<'_>, style: Style) -> Result {
        if let Some(mut at) = self.start.take() {
            if style.kind == RowKind::Code {
                let mut lines = out.text[at..]
                    .match_indices('\n')
                    .map(move |(pos, _)| pos + 1 + at)
                    .fuse();
                for line in self.value.split_inclusive('\n') {
                    out.push(
                        at,
                        style.indent,
                        style.kind,
                        "",
                        line.trim_end_matches(['\r', '\n']),
                    )?;
                    if line.ends_with('\n')
                        && let Some(end) = lines.next()
                    {
                        at = end;
                    }
                }
            } else {
                let value = self
                    .value
                    .split_ascii_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                out.push(at, style.indent, style.kind, "", value)?;
            }
        }
        self.value.clear();
        Ok(())
    }
}

fn tag_name(text: &str, element: Node<'_>) -> String {
    element
        .named_child(0)
        .filter(|n| matches!(n.kind(), "start_tag" | "self_closing_tag"))
        .and_then(|tag| tag.named_child(0))
        .map(|name| text[name.byte_range()].to_ascii_lowercase())
        .unwrap_or_default()
}

fn suppressed(text: &str, node: Node<'_>, tag: &str) -> bool {
    if matches!(
        tag,
        "head"
            | "title"
            | "meta"
            | "link"
            | "base"
            | "script"
            | "style"
            | "noscript"
            | "template"
            | "iframe"
            | "object"
            | "embed"
            | "applet"
            | "canvas"
            | "svg"
            | "math"
            | "audio"
            | "video"
            | "picture"
            | "source"
            | "img"
            | "input"
            | "textarea"
            | "select"
    ) {
        return true;
    }
    node.named_child(0).is_some_and(|open| {
        open.named_children(&mut open.walk()).any(|a| {
            a.kind() == "attribute"
                && a.named_child(0)
                    .is_some_and(|n| text[n.byte_range()].eq_ignore_ascii_case("hidden"))
        })
    })
}

fn walk(
    out: &mut Outline<'_>,
    parent: Node<'_>,
    style: Style,
    level: usize,
    buffer: &mut Run,
) -> Result {
    if level > MAX_DEPTH {
        return Err(Diagnostic::new(
            parent.start_byte(),
            "HTML nesting limit exceeded",
        ));
    }
    let text = out.text;
    let ordered = tag_name(text, parent) == "ol";
    let mut item = 0;
    let mut cell = false;
    let mut last = parent.start_byte();
    for node in parent.named_children(&mut parent.walk()) {
        let at = node.start_byte();
        // HTML's grammar treats whitespace between named tokens as extras.
        // Preserve only whitespace from these gaps, especially inside pre.
        let gap = &text[last..at];
        if gap.bytes().all(|b| b.is_ascii_whitespace()) {
            buffer.append(last, gap, style);
        }
        last = node.end_byte();
        match node.kind() {
            "text" => buffer.append(at, &text[node.byte_range()], style),
            "entity" => buffer.append(
                at,
                &html_escape::decode_html_entities(&text[node.byte_range()]),
                style,
            ),
            "erroneous_end_tag" => return Err(Diagnostic::new(at, "Unexpected closing tag")),
            "element" => {
                let tag = tag_name(text, node);
                if suppressed(text, node, &tag) {
                    continue;
                }
                let mut child = style;
                match tag.as_str() {
                    "br" | "hr" => {
                        buffer.flush(out, style)?;
                        continue;
                    }
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => child.kind = RowKind::Heading,
                    "blockquote" => child.kind = RowKind::Quote,
                    "pre" => child.kind = RowKind::Code,
                    "ul" | "ol" => child.indent += 1,
                    "p" | "div" | "section" | "article" | "main" | "header" | "footer"
                    | "aside" | "nav" | "figure" | "figcaption" | "li" | "dl" | "dt" | "dd"
                    | "table" | "tr" | "address" | "details" | "summary" => {}
                    _ => {
                        if matches!(tag.as_str(), "td" | "th") {
                            if cell {
                                buffer.append(at, " | ", style);
                            }
                            cell = true;
                        }
                        walk(out, node, style, level + 1, buffer)?;
                        continue;
                    }
                }
                buffer.flush(out, style)?;
                let first = out.rows.len();
                walk(out, node, child, level + 1, buffer)?;
                buffer.flush(out, child)?;
                if tag == "li" {
                    item += 1;
                    if let Some(row) = out.rows.get_mut(first) {
                        let marker = if ordered {
                            format!("{item}. ")
                        } else {
                            "• ".into()
                        };
                        row.value.insert_str(0, &marker);
                    }
                }
            }
            // Includes tag attributes, comments, doctypes and raw text.
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{Format::Html, MAX_DEPTH, RowKind, preview, rows};

    #[test]
    fn visible_content_only_and_no_active_attributes() {
        let html = r#"<head><title>secret</title><style>secret</style></head>
            <h1>안녕 &amp; &#33;</h1>
            <p onclick="secret">See <a href="javascript:secret">here</a>.</p>
            <ScRiPt>secret()</ScRiPt><img src="https://secret/">
            <iframe src="file:///secret">secret</iframe>
            <div hidden>secret</div><template>secret</template>"#;
        let outline = rows(Html, html);
        assert_eq!(outline.len(), 2);
        assert_eq!(outline[0].kind, RowKind::Heading);
        assert_eq!(outline[0].value, "안녕 & !");
        assert_eq!(outline[0].offset, html.find("안녕").unwrap());
        assert_eq!(outline[1].value, "See here.");
    }

    #[test]
    fn lists_quotes_preformatted_lines_and_depth_limits() {
        let input = "<ol><li>A</li><li>B<ul><li>C</li></ul></li></ol><blockquote><p>Q</p></blockquote><pre>  x\r\n y</pre>";
        let outline = rows(Html, input);
        let lines = outline.iter().map(|r| r.value.as_str()).collect::<Vec<_>>();
        assert_eq!(lines, ["1. A", "2. B", "• C", "Q", "  x", " y"]);
        assert!(outline[2].depth > outline[1].depth);
        assert_eq!(outline[3].kind, RowKind::Quote);
        assert_eq!(outline[4].kind, RowKind::Code);
        assert_eq!(outline[5].offset, input.find(" y").unwrap());
        let deep = format!(
            "{}x{}",
            "<div>".repeat(MAX_DEPTH + 1),
            "</div>".repeat(MAX_DEPTH + 1)
        );
        assert!(preview(Html, &deep).is_err());
        assert!(preview(Html, "<div></other>").is_err());
    }
}
