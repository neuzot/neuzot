use super::{Diagnostic, Formatted, indent, newline, preserve_end};

pub(super) fn document(text: &str) -> Formatted {
    pretty(text, newline(text))
}

fn pretty(text: &str, eol: &str) -> Formatted {
    let mut out = String::with_capacity(text.len());
    write_value(text, Some(eol), &mut out)?;
    Ok(preserve_end(text, out))
}

pub(super) fn lines(text: &str) -> Formatted {
    let mut out = String::with_capacity(text.len());
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        write_value(line, None, &mut out).map_err(|mut error| {
            error.offset += offset;
            error
        })?;
        out.push_str(&line[line.trim_end_matches(['\r', '\n']).len()..]);
        offset += line.len();
    }
    Ok(out)
}

// Walk the validated spelling, never a map or a floating point representation.
// JSON Lines uses the same scanner with no discretionary whitespace.
fn write_value(text: &str, eol: Option<&str>, out: &mut String) -> Result<(), Diagnostic> {
    let raw: &serde_json::value::RawValue =
        serde_json::from_str(text).map_err(|_| Diagnostic::new(0, "Expected one JSON value"))?;
    let mut quoted = false;
    let mut escaped = false;
    let mut depth = 0;
    let mut previous = '\0';
    for ch in raw.get().chars() {
        if quoted {
            out.push(ch);
            if !escaped && ch == '"' {
                quoted = false;
            }
            escaped = !escaped && ch == '\\';
            continue;
        }
        if ch.is_ascii_whitespace() {
            continue;
        }
        if let Some(eol) = eol {
            let closing = matches!(ch, ']' | '}');
            let opened = matches!(previous, '[' | '{');
            if closing {
                depth -= 1;
            }
            if previous == ',' || opened != closing {
                indent(out, eol, depth)?;
            } else if previous == ':' {
                out.push(' ');
            }
            if matches!(ch, '[' | '{') {
                depth += 1;
            }
        }
        out.push(ch);
        quoted = ch == '"';
        previous = ch;
    }
    Ok(())
}

pub(super) fn http(text: &str) -> Formatted {
    let mut lines = text.split_inclusive('\n');
    let mut offset = lines.next().unwrap_or_default().len();
    let mut content_type = None;
    let mut length = None;
    let mut body = None;
    for line in lines {
        let start = offset;
        offset += line.len();
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            body = Some(&text[offset..]);
            break;
        }
        let (name, value) = line
            .split_once(':')
            .ok_or_else(|| Diagnostic::new(start, "Invalid HTTP header"))?;
        let value = value.trim_matches([' ', '\t']);
        match name.to_ascii_lowercase().as_str() {
            "content-type" if content_type.is_none() => content_type = Some(value),
            "content-length"
                if length.is_none()
                    && !value.is_empty()
                    && value.bytes().all(|b| b.is_ascii_digit()) =>
            {
                let end = start + line.trim_end_matches([' ', '\t']).len();
                length = Some(end - value.len()..end);
            }
            "content-type" | "content-length" | "transfer-encoding" | "content-encoding"
            | "content-range" | "content-md5" | "digest" | "content-digest" | "repr-digest"
            | "signature" | "signature-input" => {
                return Err(Diagnostic::new(
                    start,
                    "Cannot safely replace this HTTP body",
                ));
            }
            _ => {}
        }
    }

    let body = body.ok_or_else(|| Diagnostic::new(offset, "Missing HTTP body"))?;
    let json = match content_type {
        Some(media) => {
            let lower = media.to_ascii_lowercase();
            let mut parts = lower.split(';').map(str::trim);
            let mime = parts.next().unwrap_or_default();
            (matches!(mime, "application/json" | "text/json") || mime.ends_with("+json"))
                && parts.all(|p| {
                    p.split_once('=').is_some_and(|(name, value)| {
                        name.trim() != "charset" || value.trim().trim_matches('"') == "utf-8"
                    })
                })
        }
        None => body.trim_start().starts_with(['{', '[']),
    };
    if !json {
        return Err(Diagnostic::new(offset, "Expected a UTF-8 JSON body"));
    }
    let eol = newline(if body.contains('\n') { body } else { text });
    let formatted = pretty(body, eol).map_err(|mut error| {
        error.offset += offset;
        error
    })?;
    let mut out = text[..offset].to_owned();
    if let Some(range) = length {
        if text[range.clone()].parse::<usize>() != Ok(body.len()) {
            return Err(Diagnostic::new(
                range.start,
                "Content-Length does not match body",
            ));
        }
        out.replace_range(range, &formatted.len().to_string());
    }
    out.push_str(&formatted);
    Ok(out)
}
