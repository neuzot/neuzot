use crate::{Format, can_format, format_text};

fn formatted(format: Format, text: &str) -> String {
    assert!(can_format(format));
    let out = format_text(format, text).unwrap();
    assert_eq!(format_text(format, &out).unwrap(), out);
    out
}

#[test]
fn json_changes_only_layout_including_duplicate_keys_and_huge_numbers() {
    let source =
        r#"{"z":-0.00e+10,"a":"\\\" , {:} \uD55C","z":123456789012345678901234567890,"b":[{},[]]}"#;
    let out = formatted(Format::Json, source);
    assert_eq!(
        out,
        r#"{
  "z": -0.00e+10,
  "a": "\\\" , {:} \uD55C",
  "z": 123456789012345678901234567890,
  "b": [
    {},
    []
  ]
}"#
    );
    let rpc = "{\"jsonrpc\":\"2.0\",\"method\":\"메모\",\"id\":1e25}\r\n";
    let out = formatted(Format::JsonRpc, rpc);
    assert!(out.ends_with("  \"id\": 1e25\r\n}\r\n"));
    assert!(format_text(Format::Json, "{\"a\":1,}").is_err());
}

#[test]
fn json_lines_retains_record_boundaries() {
    let source = " { \"b\" : 2, \"b\" : -0 }\r\n[ 1, \"a b\" ]\r\n";
    assert_eq!(
        formatted(Format::JsonLines, source),
        "{\"b\":2,\"b\":-0}\r\n[1,\"a b\"]\r\n"
    );
    assert!(format_text(Format::JsonLines, "1\n\n2").is_err());
}

#[test]
fn http_lengths_count_utf8_bytes_after_layout() {
    let body = r#"{"x":"한글"}"#;
    let headers = "POST / HTTP/1.1\r\nContent-Type: application/problem+json; charset=UTF-8\r\n";
    let request = |body: &str| format!("{headers}Content-Length:\t{}\r\n\r\n{body}", body.len());
    let out = formatted(Format::Http, &request(body));
    assert_eq!(out, request("{\r\n  \"x\": \"한글\"\r\n}"));
    for header in [
        "Content-Length: 1",
        "Content-Length: 2\r\nContent-Length: 2",
        "Transfer-Encoding: chunked",
        "Content-Encoding: gzip",
        "Content-Type: text/plain",
    ] {
        let text = format!("{headers}{header}\r\n\r\n{{}}");
        assert!(format_text(Format::Http, &text).is_err());
    }
}

#[test]
fn table_requotes_only_when_needed_preserving_multiline_fields() {
    for (format, sep) in [(Format::Csv, ','), (Format::Tsv, '\t')] {
        let fields = format!("{sep}\"a{sep}b\"\"c\"\r\n\"x\ny\"{sep}");
        let text = format!("\"이름\"{fields}\"한글\"");
        assert_eq!(formatted(format, &text), format!("이름{fields}한글"));
        assert!(format_text(format, "\"unclosed").is_err());
    }
}

#[test]
fn yaml_and_toml_preserve_comments_and_multiline_values() {
    let yaml = "# before\r\nkey:    [1,2] # list\r\ntext: |\r\n  a  b\r\n";
    let out = formatted(Format::Yaml, yaml);
    assert!(out.starts_with("# before\r\nkey: [1, 2] # list"));
    assert!(out.ends_with("  a  b\r\n"));
    let anchored = formatted(Format::Yaml, "first: &items [1,2]\nsecond: *items");
    assert_eq!(anchored, "first: &items [1, 2]\nsecond: *items");
    let toml = "# keep\nx={a=1,b=[2,3]} # values\nname='''a=b\n# literal'''";
    assert_eq!(
        formatted(Format::Toml, toml),
        "# keep\nx = { a = 1, b = [2, 3] } # values\nname = '''a=b\n# literal'''"
    );
}

#[test]
fn xml_leaves_mixed_content_preserved_space_and_cdata_untouched() {
    let mixed = "<m> a <b/> &amp; b </m>";
    let cdata = "<c> <![CDATA[ ]]><b/></c>";
    let preserve = r#"<p xml:space="preserve"><a/> <b/></p>"#;
    let source = format!("<r>{mixed}{cdata}{preserve}<!--keep--></r>\r\n");
    assert_eq!(
        formatted(Format::Xml, &source),
        format!("<r>\r\n  {mixed}\r\n  {cdata}\r\n  {preserve}\r\n  <!--keep-->\r\n</r>\r\n")
    );
}

#[test]
fn sql_rejects_an_output_that_would_drop_directives() {
    let out = formatted(Format::Sql, "SELECT a,'x  y' FROM notes WHERE n=1;\r\n");
    assert!(out.contains("\r\n  a,"));
    assert!(out.contains("'x  y'"));
    assert!(out.ends_with(";\r\n"));
    assert!(format_text(Format::Sql, "-- fmt: off\nSELECT 1;").is_err());
}

#[test]
fn graphql_uses_selection_boundaries_and_preserves_comments() {
    let query = "query Q($id:ID!){user(id:$id){name # keep\nalias:note(text:\"} {\")}}";
    assert_eq!(
        formatted(Format::GraphQl, query),
        "query Q($id: ID!) {\n  user(id: $id) {\n    name # keep\n    alias: note(text: \"} {\")\n  }\n}"
    );
}

#[test]
fn unsupported_text_stays_unavailable() {
    assert!(!can_format(Format::Plain));
    assert!(format_text(Format::Plain, "  keep  ").is_err());
}

#[test]
fn table_keeps_blank_records_and_each_separator() {
    let source = "\r\n\"이름\",\"메모\"\r\n\r\n\"a\",\"한\n줄\"\n\"b\",\" 다시 \"\n\n";
    assert_eq!(
        formatted(Format::Csv, source),
        "\r\n이름,메모\r\n\r\na,\"한\n줄\"\nb,\" 다시 \"\n\n"
    );
}
