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

fn clean_exec_legacy(raw: &str) -> String {
    raw.split_whitespace()
        .filter(|tok| !is_field_code(tok))
        .collect::<Vec<_>>()
        .join(" ")
}



#[cfg(test)]
mod tests;

/// Use only the local catalog's parsed arguments or an actual desktop entry.
/// Never turn a host label, search query or malformed Exec line into shell code.
pub fn start(app: &super::model::AppEntry) -> std::io::Result<()> {
    use std::process::Command;
    let mut command;
    if let Some((program, args)) = app.exec_argv.split_first() {
        command = Command::new(program);
        command.args(args);
    } else if app.desktop_file.is_absolute() {
        command = Command::new("gio");
        command.arg("launch").arg(&app.desktop_file);
    } else {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    crate::start(command)
}
