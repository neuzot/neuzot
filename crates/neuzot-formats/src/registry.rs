use std::path::Path;

// The first extension is used for a new file, and the first alias when
// wrapping a selection. A saved document keeps the exact path it was given.
macro_rules! formats {
    ($($(#[$attr:meta])* $variant:ident => $label:literal, $ext:literal, $alias:literal $(, $extra:literal)*;)+) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        pub enum Format { $($(#[$attr])* $variant),+ }
        impl Format {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];
            pub const fn label(self) -> &'static str { match self {$(Self::$variant => $label),+} }
            pub const fn extension(self) -> &'static str { match self {$(Self::$variant => $ext),+} }
            pub const fn fence(self) -> &'static str { match self {$(Self::$variant => $alias),+} }
            pub fn from_alias(alias: &str) -> Option<Self> {
                let alias = alias.trim().trim_start_matches('.');
                $(if [$alias, $ext, $($extra),*].iter().any(|name| alias.eq_ignore_ascii_case(name)) {
                    return Some(Self::$variant);
                })+
                None
            }
        }
    }
}
formats! {
    #[default] Markdown => "Markdown", "md", "markdown", "mdown", "mkd";
    Plain => "Text", "txt", "text", "plaintext", "plain";
    Json => "JSON", "json", "json";
    JsonLines => "JSONL", "jsonl", "jsonl", "ndjson", "jsonlines";
    Yaml => "YAML", "yaml", "yaml", "yml";
    Toml => "TOML", "toml", "toml";
    Xml => "XML", "xml", "xml";
    Csv => "CSV", "csv", "csv";
    Tsv => "TSV", "tsv", "tsv";
    Html => "HTML", "html", "html", "htm";
    Rust => "Rust", "rs", "rust";
    Python => "Python", "py", "python", "py3";
    JavaScript => "JavaScript", "js", "javascript", "mjs", "cjs", "jsx";
    TypeScript => "TypeScript", "ts", "typescript", "mts", "cts";
    Shell => "Shell", "sh", "bash", "shell", "zsh", "shellscript";
    Sql => "SQL", "sql", "sql", "postgres", "postgresql", "mysql", "sqlite";
    Http => "HTTP", "http", "http", "rest";
    JsonRpc => "JSON-RPC", "jsonrpc", "json-rpc", "json_rpc", "rpc";
    GraphQl => "GraphQL", "graphql", "graphql", "gql", "graphqls";
    Mermaid => "Mermaid", "mmd", "mermaid";
}

impl Format {
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        // A highlighting language alias is not necessarily a text extension
        // (e.g. .ts also occurs in binary transport streams).
        let format = Self::from_alias(ext)?;
        (ext.eq_ignore_ascii_case(format.extension())
            || matches!(
                ext.to_ascii_lowercase().as_str(),
                "mdown"
                    | "mkd"
                    | "markdown"
                    | "text"
                    | "ndjson"
                    | "yml"
                    | "htm"
                    | "mjs"
                    | "cjs"
                    | "jsx"
                    | "mts"
                    | "cts"
                    | "bash"
                    | "zsh"
                    | "rest"
                    | "json-rpc"
                    | "gql"
                    | "graphqls"
                    | "mermaid"
            ))
        .then_some(format)
    }

    pub const fn structured(self) -> bool {
        matches!(
            self,
            Self::Json
                | Self::JsonLines
                | Self::Yaml
                | Self::Toml
                | Self::Xml
                | Self::Csv
                | Self::Tsv
                | Self::Html
                | Self::Http
                | Self::JsonRpc
                | Self::GraphQl
        )
    }

    pub const fn is_code(self) -> bool {
        !matches!(self, Self::Markdown | Self::Plain)
    }
}

// A wrong guess changes the first filename. Only recognize unambiguous,
// bounded input and leave ordinary prose and Markdown in the default mode.
pub fn detect_paste(text: &str) -> Option<Format> {
    use Format::*;
    let input = text.strip_prefix('\u{feff}').unwrap_or(text).trim();
    if input.is_empty() || input.len() > 64 * 1024 {
        return None;
    }
    let first = input.lines().next()?.trim();
    let lower = first.to_ascii_lowercase();
    let begins = |prefixes: &[&str]| prefixes.iter().any(|prefix| lower.starts_with(prefix));
    if begins(&["http/1.", "http/2 "])
        || (begins(&[
            "get ", "post ", "put ", "patch ", "delete ", "options ", "head ",
        ]) && (lower.contains(" http/")
            || lower.contains(" https://")
            || lower.contains(" http://")
            || lower.contains(" /")))
    {
        return Some(Http);
    }
    if begins(&[
        "flowchart ",
        "graph td",
        "graph lr",
        "graph tb",
        "graph rl",
        "graph bt",
        "sequencediagram",
        "classdiagram",
        "statediagram",
        "erdiagram",
        "gantt",
        "mindmap",
        "journey",
        "gitgraph",
        "pie title",
        "timeline",
    ]) && input.contains('\n')
    {
        return Some(Mermaid);
    }
    if begins(&[
        "<!doctype html",
        "<html",
        "<body",
        "<div",
        "<article",
        "<section",
        "<p>",
        "<h1",
        "<h2",
        "<main",
        "<table",
        "<ul>",
    ]) && input.contains('>')
    {
        return Some(Html);
    }
    if input.starts_with('<')
        && (input.starts_with("<?xml")
            || (input.contains('>') && (input.contains("</") || input.ends_with("/>"))))
    {
        return Some(Xml);
    }
    if input.starts_with(['{', '[']) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(input) {
            let is_rpc = |v: &serde_json::Value| v.get("jsonrpc").is_some();
            return Some(
                if is_rpc(&v)
                    || v.as_array()
                        .is_some_and(|a| !a.is_empty() && a.iter().all(is_rpc))
                {
                    JsonRpc
                } else {
                    Json
                },
            );
        }
        let mut lines = input.lines().filter(|l| !l.trim().is_empty()).peekable();
        if lines.clone().nth(1).is_some()
            && lines.all(|l| {
                l.trim_start().starts_with(['{', '['])
                    && serde_json::from_str::<serde_json::Value>(l).is_ok()
            })
        {
            return Some(JsonLines);
        }
        if input.starts_with('{') && input[1..].trim_start().starts_with('"') && input.contains(':')
        {
            return Some(Json);
        }
    }
    if begins(&[
        "query ",
        "query{",
        "mutation ",
        "subscription ",
        "fragment ",
        "type query ",
    ]) && input.contains('{')
    {
        return Some(GraphQl);
    }
    if begins(&[
        "select ",
        "insert into ",
        "create table ",
        "update ",
        "delete from ",
        "with ",
    ]) && (input.ends_with(';') || input.to_ascii_lowercase().contains(" from "))
    {
        return Some(Sql);
    }
    if begins(&["#!/"]) {
        if lower.contains("python") {
            return Some(Python);
        }
        if lower.ends_with("sh") {
            return Some(Shell);
        }
    }
    if begins(&[
        "fn ",
        "pub fn ",
        "async fn ",
        "use std::",
        "use crate::",
        "impl ",
    ]) && input.contains('{')
    {
        return Some(Rust);
    }
    if begins(&["def ", "async def ", "class "]) && first.ends_with(':') && input.contains('\n') {
        return Some(Python);
    }
    if begins(&["interface ", "export interface ", "export type ", "type "]) && input.contains('{')
    {
        return Some(TypeScript);
    }
    if begins(&[
        "function ",
        "export function ",
        "const ",
        "let ",
        "var ",
        "console.log(",
    ]) && (input.contains("=>") || input.contains('{') || input.ends_with(';'))
    {
        return Some(
            if first.split_once('=').is_some_and(|(a, _)| a.contains(':')) {
                TypeScript
            } else {
                JavaScript
            },
        );
    }
    let mut lines = input
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'));
    let mapping = |line: &str, separator: char| {
        line.split_once(separator).is_some_and(|(key, val)| {
            !key.trim().is_empty()
                && key
                    .trim()
                    .chars()
                    .all(|c| c.is_alphanumeric() || "-_.".contains(c))
                && (separator != ':' || val.is_empty() || val.starts_with(char::is_whitespace))
        })
    };
    if input.contains('=')
        && (first.starts_with('[')
            || lines.clone().filter(|l| mapping(l, '=')).take(2).count() == 2)
        && input.parse::<toml_edit::DocumentMut>().is_ok()
    {
        return Some(Toml);
    }
    if (first == "---" && lines.clone().any(|l| mapping(l, ':')))
        || lines.clone().filter(|l| mapping(l, ':')).take(2).count() == 2
    {
        return Some(Yaml);
    }
    if lines.nth(1).is_some() {
        for (sep, format) in [(b'\t', Tsv), (b',', Csv)] {
            if !first.as_bytes().contains(&sep) {
                continue;
            }
            let mut reader = csv::ReaderBuilder::new()
                .delimiter(sep)
                .has_headers(false)
                .from_reader(input.as_bytes());
            let mut records = reader.records();
            if records
                .next()
                .is_some_and(|r| r.is_ok_and(|row| row.len() >= 2))
                && records.next().is_some_and(|r| r.is_ok())
                && records.all(|r| r.is_ok())
            {
                return Some(format);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_round_trip() {
        for &f in Format::ALL {
            assert_eq!(
                Format::from_path(&Path::new("memo").with_extension(f.extension().to_uppercase())),
                Some(f)
            );
            assert_eq!(Format::from_alias(f.fence()), Some(f));
        }
        assert_eq!(Format::from_path(Path::new("x.mp3")), None);
    }
    #[test]
    fn detect_structured_input_but_avoid_guessing_prose() {
        use Format::*;
        for (s, format) in [
            ("{\"jsonrpc\":\"2.0\",\"method\":\"ping\"}", JsonRpc),
            ("{\"a\":3,}", Json),
            ("[1, 2]", Json),
            ("{\"x\":1}\r\n{\"y\":2}\r\n", JsonLines),
            ("한글,쉼표\n1,\"a,b\"", Csv),
            ("a\tb\n1\t2", Tsv),
            ("[db]\nport = 1", Toml),
            ("이름: 다람쥐\n색: 갈색", Yaml),
            ("<p>test</p>", Html),
            ("<doc/>", Xml),
            ("graph LR\n A-->B", Mermaid),
            ("query Q { viewer }", GraphQl),
            ("GET /api HTTP/1.1", Http),
            ("SELECT a from t", Sql),
            ("fn main() {}", Rust),
            ("def greet():\n    pass", Python),
            ("const obj = {};", JavaScript),
            ("interface Point {x: number}", TypeScript),
            ("#!/bin/bash\necho ok", Shell),
        ] {
            assert_eq!(detect_paste(s), Some(format), "{s}");
        }
        for s in [
            "# 메모\n\n일정: 내일",
            "- [ ] 준비",
            "3, 5, 7",
            "다음: 검토",
            "안녕하세요",
        ] {
            assert_eq!(detect_paste(s), None);
        }
    }
}
