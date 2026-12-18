use std::collections::HashMap;

use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use serde_json::value::RawValue;

use super::{Diagnostic, Outline, Result, RowKind, line_start};

// Collect a single level at a time. RawValue borrows the exact spelling of
// numbers and strings. A map would collapse repeated keys before we saw them.
struct Members<'a>(Vec<(&'a RawValue, &'a RawValue)>);

impl<'de> Deserialize<'de> for Members<'de> {
    fn deserialize<D: Deserializer<'de>>(de: D) -> std::result::Result<Self, D::Error> {
        struct Object;
        impl<'de> Visitor<'de> for Object {
            type Value = Members<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<M: MapAccess<'de>>(
                self,
                mut map: M,
            ) -> std::result::Result<Self::Value, M::Error> {
                let mut fields = Vec::new();
                while let Some(field) = map.next_entry()? {
                    fields.push(field);
                }
                Ok(Members(fields))
            }
        }
        de.deserialize_map(Object)
    }
}

fn offset(source: &str, part: &str) -> usize {
    source.substr_range(part).map_or(0, |range| range.start)
}

fn parse<'a, T: Deserialize<'a>>(source: &str, part: &'a str) -> Result<T> {
    serde_json::from_str(part).map_err(|error| {
        let at = if error.is_eof() {
            part.len()
        } else {
            part.floor_char_boundary(
                line_start(part, error.line()) + error.column().saturating_sub(1),
            )
        };
        let message = error.to_string();
        Diagnostic::new(
            offset(source, part) + at,
            message.split(" at line ").next().unwrap_or(&message),
        )
    })
}

pub(super) fn document(out: &mut Outline<'_>, text: &str, label: &str) -> Result {
    let raw = parse(out.text, text)?;
    render(out, 0, label, raw, Mode::Data)
}

pub(super) fn lines(out: &mut Outline<'_>) -> Result {
    let text = out.text;
    if text.is_empty() {
        return Err(Diagnostic::new(0, "Expected a JSON record"));
    }
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            return Err(Diagnostic::new(offset(text, line), "Empty JSONL record"));
        }
        document(out, line, &format!("{} {}", out.labels.line, i + 1))?;
    }
    Ok(())
}

pub(super) fn rpc(out: &mut Outline<'_>) -> Result {
    let text = out.text;
    let raw: &RawValue = parse(text, text)?;
    if raw.get().starts_with('[') {
        let batch: Vec<&RawValue> = parse(text, raw.get())?;
        let at = offset(text, raw.get());
        if batch.is_empty() {
            return Err(Diagnostic::new(at, "Empty JSON-RPC batch"));
        }
        out.container(at, 0, out.labels.batch, batch.len(), true)?;
        for (i, message) in batch.into_iter().enumerate() {
            render(out, 1, &format!("[{i}]"), message, Mode::Message)?;
        }
        Ok(())
    } else {
        render(out, 0, "JSON-RPC", raw, Mode::Message)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Data,
    Message,
    RpcField,
}

fn render(out: &mut Outline<'_>, depth: usize, label: &str, raw: &RawValue, mode: Mode) -> Result {
    let source = out.text;
    let text = raw.get();
    let at = offset(source, text);
    if mode == Mode::Message && !text.starts_with('{') {
        return Err(Diagnostic::new(at, "Expected a JSON-RPC object"));
    }
    if text.starts_with('{') {
        let Members(members) = parse(source, text)?;
        let mut seen = HashMap::<String, usize>::new();
        let mut fields = Vec::with_capacity(members.len());
        for (key, value) in members {
            let name: String = parse(source, key.get())?;
            let count = seen.entry(name.clone()).or_default();
            *count += 1;
            if *count > 1 && mode != Mode::Data {
                return Err(Diagnostic::new(
                    offset(source, key.get()),
                    "Duplicate JSON-RPC key",
                ));
            }
            fields.push((name, value, *count));
        }
        if mode == Mode::Message {
            let kind = classify(source, at, &fields, out.labels)?;
            out.push(at, depth, RowKind::Branch, label, kind)?;
        } else {
            out.container(at, depth, label, fields.len(), false)?;
        }
        let child = if mode == Mode::Data {
            Mode::Data
        } else {
            Mode::RpcField
        };
        for (key, value, count) in fields {
            let mut name = if !key.is_empty()
                && key
                    .chars()
                    .all(|c| c.is_alphanumeric() || "_-.$".contains(c))
            {
                key
            } else {
                format!("{key:?}")
            };
            if count > 1 {
                name.push_str(&format!(" ({count})"));
            }
            render(out, depth + 1, &name, value, child)?;
        }
    } else if text.starts_with('[') {
        let values: Vec<&RawValue> = parse(source, text)?;
        out.container(at, depth, label, values.len(), true)?;
        for (i, value) in values.into_iter().enumerate() {
            render(out, depth + 1, &format!("[{i}]"), value, mode)?;
        }
    } else {
        // RawValue verifies JSON syntax, but does not decode surrogate pairs.
        if text.starts_with('"') {
            parse::<String>(source, text)?;
        }
        out.push(at, depth, RowKind::Field, label, text)?;
    }
    Ok(())
}

fn classify(
    source: &str,
    at: usize,
    fields: &[(String, &RawValue, usize)],
    labels: crate::Labels,
) -> Result<&'static str> {
    let get = |name: &str| fields.iter().find(|f| f.0 == name).map(|f| f.1.get());
    let invalid = |part: Option<&str>, message: &str| {
        Diagnostic::new(part.map_or(at, |s| offset(source, s)), message)
    };
    let version = get("jsonrpc");
    if !version.is_some_and(|v| serde_json::from_str::<String>(v).is_ok_and(|s| s == "2.0")) {
        return Err(invalid(version, "Expected jsonrpc \"2.0\""));
    }
    let id = get("id");
    if id.is_some_and(|s| matches!(s, "true" | "false") || s.starts_with(['{', '['])) {
        return Err(invalid(id, "Expected a string, number or null ID"));
    }
    let result = get("result");
    let error = get("error");
    let params = get("params");
    if let Some(method) = get("method") {
        if !method.starts_with('"') {
            return Err(invalid(Some(method), "Expected a method name string"));
        }
        if result.is_some() || error.is_some() {
            return Err(invalid(
                result.or(error),
                "Unexpected response field in request",
            ));
        }
        if params.is_some_and(|s| !s.starts_with(['[', '{'])) {
            return Err(invalid(params, "Expected an array or object for params"));
        }
        return Ok(if id.is_some() {
            labels.request
        } else {
            labels.notification
        });
    }
    if params.is_some() {
        return Err(invalid(params, "Unexpected params without method"));
    }
    if id.is_none() || result.is_some() == error.is_some() {
        return Err(invalid(
            error,
            "Expected method or response with ID and exactly one of result and error",
        ));
    }
    if let Some(error) = error {
        if !error.starts_with('{') {
            return Err(invalid(Some(error), "Expected an error object"));
        }
        let details: HashMap<String, &RawValue> = parse(source, error)?;
        let code = details.get("code").map(|v| v.get());
        if !code.is_some_and(|s| {
            s.trim_start_matches('-')
                .bytes()
                .all(|b| b.is_ascii_digit())
        }) {
            return Err(invalid(code.or(Some(error)), "Expected integer error code"));
        }
        let message = details.get("message").map(|v| v.get());
        if !message.is_some_and(|s| s.starts_with('"')) {
            return Err(invalid(
                message.or(Some(error)),
                "Expected error message string",
            ));
        }
        Ok(labels.error_response)
    } else {
        Ok(labels.response)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Format::*, MAX_DEPTH, MAX_ROWS, preview, rows};

    #[test]
    fn exact_numbers_order_and_equivalent_duplicate_keys() {
        let input = r#"{"z":92233720368547758081234,"a":1.000e+900,"\u007a":-0,"z (2)":true}"#;
        let outline = rows(Json, input);
        let pairs: Vec<_> = outline[1..]
            .iter()
            .map(|r| (r.label.as_str(), r.value.as_str()))
            .collect();
        assert_eq!(
            pairs,
            [
                ("z", "92233720368547758081234"),
                ("a", "1.000e+900"),
                ("z (2)", "-0"),
                ("\"z (2)\"", "true")
            ]
        );
        assert_eq!(outline[3].offset, input.find("-0").unwrap());
        for invalid in [
            r#"{"x":true,}"#,
            "[1] []",
            "1.",
            r#""\uD800""#,
            "/*no*/true",
        ] {
            assert!(preview(Json, invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn json_lines_track_utf8_and_crlf() {
        let input = "{\"한\":1}\r\n[null]\r\ntrue\r\n";
        let outline = rows(JsonLines, input);
        assert_eq!(outline[2].offset, input.find('[').unwrap());
        assert_eq!(outline[4].label, "Line 3");
        let broken = "{\"한\":1}\r\n{\"길\": !}\r\n";
        assert_eq!(
            preview(JsonLines, broken).unwrap_err().offset,
            broken.find('!').unwrap()
        );
        for invalid in ["1\n\n2", "{\n}\n", "1 2", ""] {
            assert!(preview(JsonLines, invalid).is_err());
        }
    }

    #[test]
    fn messages_and_batches_preserve_rpc_semantics() {
        for (input, expected) in [
            (
                r#"{"jsonrpc":"2.0","method":"ping","params":[],"id":0}"#,
                "Request",
            ),
            (r#"{"jsonrpc":"2.0","method":"ping"}"#, "Notification"),
            (r#"{"jsonrpc":"2.0","id":"x","result":null}"#, "Response"),
            (
                r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"bad"}}"#,
                "Error response",
            ),
        ] {
            assert_eq!(rows(JsonRpc, input)[0].value, expected);
        }
        let batch =
            r#"[{"jsonrpc":"2.0","method":"ping"},{"jsonrpc":"2.0","method":"get","id":1}]"#;
        let outline = rows(JsonRpc, batch);
        assert_eq!(outline[0].label, "Batch");
        assert_eq!(outline[1].depth, 1);
        assert_eq!(outline[4].value, "Request");
    }

    #[test]
    fn invalid_rpc_is_never_presented_as_a_message() {
        for invalid in [
            "[]",
            "[1]",
            "[[]]",
            "null",
            "{}",
            r#"{"jsonrpc":"1.0","method":"ping"}"#,
            r#"{"jsonrpc":"2.0","method":1}"#,
            r#"{"jsonrpc":"2.0","method":"x","id":true}"#,
            r#"{"jsonrpc":"2.0","method":"x","params":1}"#,
            r#"{"jsonrpc":"2.0","method":"x","result":1}"#,
            r#"{"jsonrpc":"2.0","id":1,"result":0,"error":null}"#,
            r#"{"jsonrpc":"2.0","id":1,"error":{"code":1.1,"message":"bad"}}"#,
            r#"{"jsonrpc":"2.0","id":1,"error":{"code":-1}}"#,
            r#"{"jsonrpc":"2.0","result":0}"#,
            r#"{"jsonrpc":"2.0","method":"x","\u006dethod":"y"}"#,
        ] {
            assert!(preview(JsonRpc, invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn outline_limits_fail_closed_without_truncation() {
        let n = MAX_DEPTH + 1;
        let deep = format!("{}0{}", "[".repeat(n), "]".repeat(n));
        assert!(preview(Json, &deep).is_err());
        assert!(preview(JsonLines, &"0\n".repeat(MAX_ROWS + 1)).is_err());
    }
}
