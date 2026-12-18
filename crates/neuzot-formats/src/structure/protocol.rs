use httparse::{Header, Request, Response, Status};
use tree_sitter::Node;

use super::{Diagnostic, Format, Outline, Result, RowKind, checked_tree, json};

pub(super) fn http(out: &mut Outline<'_>) -> Result {
    let text = out.text;
    let line = text
        .lines()
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| Diagnostic::new(0, "Expected an HTTP start line"))?;
    let response = line.starts_with("HTTP/");

    // Accept the common .http shorthand and textual HTTP/2 transcripts.
    // Only the parser's scratch copy gets a synthetic version or terminator.
    let mut input = text.to_owned();
    let insertion = if response && line.starts_with("HTTP/2 ") {
        input.replace_range(0..6, "HTTP/1.1");
        6
    } else if !response && line.ends_with(" HTTP/2") {
        input.replace_range(line.len() - 6..line.len(), "HTTP/1.1");
        line.len()
    } else {
        if !response
            && let Some((_, target)) = line.split_once(' ')
            && !target.contains(' ')
            && (target.starts_with('/')
                || target.starts_with("http://")
                || target.starts_with("https://")
                || target == "*")
        {
            input.insert_str(line.len(), " HTTP/1.1");
        }
        line.len()
    };
    let added = input.len() - text.len();
    let original =
        |i: usize| text.floor_char_boundary(i - (i.saturating_sub(insertion)).min(added));
    input.push_str("\n\n");
    let mut storage = [httparse::EMPTY_HEADER; 256];
    let (end, count) = match http_head(input.as_bytes(), response, &mut storage) {
        Ok(Status::Complete(result)) => result,
        Ok(Status::Partial) => return Err(Diagnostic::new(text.len(), "Incomplete HTTP headers")),
        Err(e) => {
            // httparse reports an error kind but no position. Locate the first
            // prefix that fails instead of highlighting the entire document.
            let (mut lo, mut hi) = (1, input.len());
            while lo < hi {
                let mid = (lo + hi) / 2;
                if http_head(&input.as_bytes()[..mid], response, &mut storage).is_err() {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            return Err(Diagnostic::new(original(lo - 1), e.to_string()));
        }
    };
    out.push(
        0,
        0,
        RowKind::Field,
        if response {
            out.labels.status
        } else {
            out.labels.request
        },
        line,
    )?;
    let mut json_type = None;
    if count > 0 {
        out.push(
            original(input.find('\n').unwrap_or(line.len()) + 1),
            0,
            RowKind::Branch,
            out.labels.headers,
            count.to_string(),
        )?;
        for header in &storage[..count] {
            let at = input
                .substr_range(header.name)
                .map_or(0, |s| original(s.start));
            let value = std::str::from_utf8(header.value)
                .map_err(|_| Diagnostic::new(at, "Invalid UTF-8 in header"))?;
            if header.name.eq_ignore_ascii_case("content-type") {
                let mime = value
                    .split(';')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase();
                json_type = Some(
                    matches!(mime.as_str(), "application/json" | "text/json")
                        || mime.ends_with("+json"),
                );
            }
            out.push(at, 1, RowKind::Field, header.name, value)?;
        }
    }
    let start = original(end);
    let body = &text[start..];
    if body.is_empty() {
        return Ok(());
    }
    if json_type.unwrap_or_else(|| {
        body.trim_start().starts_with(['{', '['])
            && serde_json::from_str::<&serde_json::value::RawValue>(body).is_ok()
    }) {
        return json::document(out, body, out.labels.body);
    }
    out.push(
        start,
        0,
        RowKind::Branch,
        out.labels.body,
        format!("{} B", body.len()),
    )?;
    let mut at = start;
    for line in body.split_inclusive('\n') {
        out.push(
            at,
            1,
            RowKind::Code,
            "",
            line.trim_end_matches(['\r', '\n']),
        )?;
        at += line.len();
    }
    Ok(())
}

fn http_head<'a>(
    input: &'a [u8],
    response: bool,
    headers: &mut [Header<'a>],
) -> httparse::Result<(usize, usize)> {
    let (status, count) = if response {
        let mut parsed = Response::new(headers);
        let status = parsed.parse(input)?;
        (status, parsed.headers.len())
    } else {
        let mut parsed = Request::new(headers);
        let status = parsed.parse(input)?;
        (status, parsed.headers.len())
    };
    Ok(match status {
        Status::Complete(end) => Status::Complete((end, count)),
        Status::Partial => Status::Partial,
    })
}

pub(super) fn graphql(out: &mut Outline<'_>) -> Result {
    let tree = checked_tree(Format::GraphQl, out.text)?;
    graphql_nodes(out, tree.root_node(), 0)?;
    if out.rows.is_empty() {
        return Err(Diagnostic::new(0, "Expected a GraphQL definition"));
    }
    Ok(())
}

fn graphql_nodes(out: &mut Outline<'_>, parent: Node<'_>, depth: usize) -> Result {
    let text = out.text;
    for node in parent.named_children(&mut parent.walk()) {
        match node.kind() {
            "comment" | "comma" => continue,
            "document"
            | "definition"
            | "executable_definition"
            | "selection"
            | "type_system_definition"
            | "type_system_extension"
            | "type_definition"
            | "type_extension" => {
                graphql_nodes(out, node, depth)?;
                continue;
            }
            _ => {}
        }
        // The selection_set is a direct child. Braces in arguments, block
        // strings and comments cannot become phantom nested selections.
        let children = node.named_children(&mut node.walk()).find(|child| {
            matches!(
                child.kind(),
                "selection_set"
                    | "fields_definition"
                    | "input_fields_definition"
                    | "enum_values_definition"
            )
        });
        let at = node.start_byte();
        let end = children.map_or(node.end_byte(), |set| set.start_byte());
        let args = node.named_children(&mut node.walk()).find(|child| {
            matches!(
                child.kind(),
                "variable_definitions"
                    | "arguments"
                    | "arguments_definition"
                    | "directives"
                    | "directive"
            )
        });
        let split = args.map_or(end, |a| a.start_byte().min(end));
        let name = text[at..split].trim();
        let label = if name.is_empty() { "query" } else { name };
        let kind = if children.is_some() {
            RowKind::Branch
        } else {
            RowKind::Field
        };
        out.push(at, depth, kind, label, text[split..end].trim())?;
        if let Some(set) = children {
            graphql_nodes(out, set, depth + 1)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{
        Format::{GraphQl, Http},
        RowKind, preview, rows,
    };

    #[test]
    fn http_requests_responses_and_embedded_json_use_source_positions() {
        for start in [
            "POST /items HTTP/1.1",
            "POST /items",
            "HTTP/2 200",
            "HTTP/1.1 400 Bad Request",
        ] {
            let text = format!(
                "{start}\r\nContent-Type: application/problem+json; charset=utf-8\r\nX-Memo: 한글\r\n\r\n{{\"ok\":true}}"
            );
            let outline = rows(Http, &text);
            assert_eq!(outline[0].value, start);
            assert_eq!(outline[1].offset, text.find("Content-Type").unwrap());
            assert_eq!(outline[3].value, "한글");
            assert_eq!(outline[4].label, "Body");
            assert_eq!(outline[5].offset, text.find("true").unwrap());
        }
        assert_eq!(rows(Http, "GET https://example.test/").len(), 1);
        let raw = rows(
            Http,
            "HTTP/1.1 200 OK\nContent-Type: text/plain\n\n[1]\n한글",
        );
        assert_eq!(raw[4].kind, RowKind::Code);
        assert_eq!(raw[4].value, "[1]");
        let inferred = rows(Http, "POST / HTTP/1.1\n\n{\"n\":2}");
        assert_eq!(inferred[2].label, "n");
    }

    #[test]
    fn malformed_http_and_declared_json_report_the_original_offsets() {
        let body = "POST /api\r\nContent-Type: application/json\r\n\r\n{\"한\": !}";
        assert_eq!(
            preview(Http, body).unwrap_err().offset,
            body.find('!').unwrap()
        );
        let header = "HTTP/2 200\nBad Header: 42\n";
        assert_eq!(
            preview(Http, header).unwrap_err().offset,
            header.find(" Header").unwrap()
        );
        assert!(preview(Http, "HTTP/1.1 abc").is_err());
        assert!(preview(Http, "GET / HTTP/4").is_err());
    }

    #[test]
    fn graphql_handles_operations_fragments_aliases_and_string_braces() {
        let text = r#"query Q($id: ID!) { alias: user(id: $id, opts: {text: "}"}) { name ...Details } }
            fragment Details on User { ... on Admin { role } }"#;
        let outline = rows(GraphQl, text);
        assert_eq!(outline[0].label, "query Q");
        assert_eq!(outline[1].label, "alias: user");
        assert_eq!(outline[2].label, "name");
        assert_eq!(outline[3].label, "...Details");
        assert_eq!(outline[4].label, "fragment Details on User");
        assert_eq!(outline[6].depth, 2);
        assert_eq!(rows(GraphQl, "{ viewer { id } }")[0].label, "query");
        assert!(preview(GraphQl, "query Missing { a(").is_err());
    }
}
