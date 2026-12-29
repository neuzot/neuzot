use super::*;

#[test]
fn parse_exec_handles_quotes_and_field_codes() {
    let p = parse_exec(r#"/usr/bin/app --name "My App" %f"#);
    assert_eq!(
        p,
        ExecParse::Argv(vec![
            "/usr/bin/app".into(),
            "--name".into(),
            "My App".into()
        ])
    );
}

#[test]
fn parse_exec_preserves_env_prefix() {
    let p = parse_exec("env FOO=bar /usr/bin/app --flag");
    assert_eq!(
        p,
        ExecParse::Argv(vec![
            "env".into(),
            "FOO=bar".into(),
            "/usr/bin/app".into(),
            "--flag".into()
        ])
    );
}

#[test]
fn parse_exec_falls_back_on_malformed_quotes() {
    let p = parse_exec("/usr/bin/app \"unterminated");
    assert!(matches!(p, ExecParse::Fallback(_)));
}
