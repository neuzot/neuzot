use super::syntax;
use crate::{Format::*, TokenKind::*};

#[test]
fn highlights_original_source_without_overlapping_tokens() {
    for (format, text, sample, kind) in [
        (Json, r#"{"제목":"📝"}"#, r#""제목""#, Property),
        (JsonLines, "{}\r\n{\"ok\":true}\r\n", "true", Constant),
        (
            JsonRpc,
            r#"{"jsonrpc":"2.0","method":"run"}"#,
            r#""run""#,
            String,
        ),
        (Yaml, "name: 한국어\nlist: [1, 2]\n", "name", Property),
        (Toml, "[profile]\nname = '홍길동'\n", "name", Property),
        (Xml, r#"<note id="1">가</note>"#, "id", Property),
        (
            Html,
            "<section><!-- 안녕 --></section>",
            "<!-- 안녕 -->",
            Comment,
        ),
        (Rust, "fn greet() { let a = 1; }", "greet", Function),
        (Python, "def f(x):\n    return x + 2\n", "return", Keyword),
        (JavaScript, "const a = {count: 2};", "count", Property),
        (TypeScript, "interface User { id: number }", "number", Type),
        (Shell, "#!/bin/bash\necho '안녕'\n", "echo", Function),
        (
            Sql,
            "SELECT 이름 FROM 사용자 WHERE id = 10;",
            "이름",
            Property,
        ),
        (
            Sql,
            "SELECT count(*) FROM users WHERE age >= 10;",
            "count",
            Function,
        ),
        (
            GraphQl,
            r#"{ search(q: "가\"나") { id } }"#,
            r#""가\"나""#,
            String,
        ),
        (
            Http,
            "POST / HTTP/1.1\r\nHost: a\r\n\r\n{\"값\":42}",
            "42",
            Number,
        ),
        (
            Csv,
            "key,val\r\n\"a,\"\"b\r\nc\",1\r\n",
            "\"a,\"\"b\r\nc\"",
            String,
        ),
        (Tsv, "항목\t수량\n사과\t12", "12", Number),
        (Csv, "key\n\"입력 중", "\"입력 중", String),
        (Mermaid, "flowchart LR\n  A-->B", "-->", Operator),
    ] {
        let result = syntax(format, text);
        assert!(result.diagnostic.is_none(), "{format:?} {result:?}");
        let mut end = 0;
        for token in &result.tokens {
            assert!(token.bytes.start >= end && !token.bytes.is_empty());
            assert!(text.get(token.bytes.clone()).is_some());
            end = token.bytes.end;
        }
        assert!(
            result
                .tokens
                .iter()
                .any(|token| { token.kind == kind && &text[token.bytes.clone()] == sample }),
            "{format:?} {result:?}"
        );
    }
}

#[test]
fn folds_use_complete_interior_lines_even_in_a_nested_http_body() {
    let text = "POST / HTTP/1.1\r\n\r\n{\r\n  \"값\": [\r\n    1\r\n  ]\r\n}";
    let result = syntax(Http, text);
    let hidden: Vec<_> = result.folds.into_iter().map(|r| &text[r]).collect();
    assert_eq!(hidden, ["  \"값\": [\r\n    1\r\n  ]\r\n", "    1\r\n"]);
    assert!(syntax(Json, "[1,\n2]").folds.is_empty());
    let code = "fn greet() {\n    // 한글\n    call();\n}\n";
    let folds = syntax(Rust, code).folds;
    assert_eq!(&code[folds[0].clone()], "    // 한글\n    call();\n");
}

#[test]
fn reports_invalid_code_at_a_source_boundary() {
    for (format, text) in [
        (Rust, "fn f() { let x = ; }"),
        (Python, "def broken(:\n    pass\n"),
        (JavaScript, "const x = ;"),
        (TypeScript, "interface A { x: }"),
        (GraphQl, "query Test { field( }"),
        (GraphQl, r#"{ search(q: "bad\q") }"#),
        (Sql, "SELECT name FROM users WHERE (age > 3;"),
        (Shell, "if true; then echo broken\n"),
        (Html, "<p>가</div>"),
    ] {
        let error = syntax(format, text)
            .diagnostic
            .unwrap_or_else(|| panic!("{format:?}"));
        assert!(text.is_char_boundary(error.offset) && !error.message.is_empty());
    }
    let prefix = "// 한글 📝\r\n";
    let error = syntax(JavaScript, &format!("{prefix}const x = ;"))
        .diagnostic
        .unwrap();
    assert!(error.offset >= prefix.len());
}
