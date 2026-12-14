use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecParse {
    Argv(Vec<String>),
    Fallback(String),
}

pub fn parse_exec(raw: &str) -> ExecParse {
    let raw = raw.trim();
    if raw.is_empty() {
        return ExecParse::Fallback(String::new());
    }

    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut chars = raw.chars().peekable();
    let mut malformed = false;

    while let Some(ch) = chars.next() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else if ch == '\\' && q == '"' {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    } else {
                        malformed = true;
                    }
                } else {
                    cur.push(ch);
                }
            }
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '\\' => {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    } else {
                        malformed = true;
                    }
                }
                c if c.is_whitespace() => {
                    if !cur.is_empty() {
                        tokens.push(std::mem::take(&mut cur));
                    }
                }
                _ => cur.push(ch),
            },
        }
    }
    if quote.is_some() {
        malformed = true;
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }

    let filtered: Vec<String> = tokens
        .into_iter()
        .filter(|tok| !is_field_code(tok))
        .collect();

    if malformed || filtered.is_empty() {
        ExecParse::Fallback(clean_exec_legacy(raw))
    } else {
        ExecParse::Argv(filtered)
    }
}

fn is_field_code(tok: &str) -> bool {
    matches!(
        tok,
        "%f" | "%F" | "%u" | "%U" | "%i" | "%c" | "%k" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m"
    )
}

pub fn clean_exec_legacy(raw: &str) -> String {
    raw.split_whitespace()
        .filter(|tok| !is_field_code(tok))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Backward-compatible helper used by desktop parsing.
#[allow(dead_code)]
pub fn clean_exec(raw: &str) -> String {
    match parse_exec(raw) {
        ExecParse::Argv(argv) => argv.join(" "),
        ExecParse::Fallback(cmd) => cmd,
    }
}

#[allow(dead_code)]
pub fn launch_app(exec_cmd: &str) {
    launch_app_with_fallback(None, Some(exec_cmd));
}

pub fn launch_app_with_fallback(exec_argv: Option<&[String]>, fallback_cmd: Option<&str>) {
    if let Some(argv) = exec_argv
        && !argv.is_empty()
    {
        let mut cmd = Command::new(&argv[0]);
        if argv.len() > 1 {
            cmd.args(&argv[1..]);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match cmd.spawn() {
            Ok(_) => return,
            Err(e) => {
                eprintln!("[apps] argv launch failed ({:?}): {e}", argv.first());
                // Never reinterpret a parsed filename as shell code after a launch error.
                return;
            }
        }
    }

    let Some(raw) = fallback_cmd.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let _ = Command::new("bash")
        .args(["-c", &format!("nohup {raw} >/dev/null 2>&1 &")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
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
}
