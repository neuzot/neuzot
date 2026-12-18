//! Secrets travel through pipes, never command arguments, files or diagnostic output.
use super::{Error, Result};
use serde_json::Value;
use std::{
    io::Write,
    process::{Command, Stdio},
};

pub(super) fn run(tool: &str, args: &[&str], input: &str) -> Result<Vec<u8>> {
    let mut child = Command::new("/usr/bin/timeout")
        .args(["-k", "1", "18", tool])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Error::Unavailable)?;
    let wrote = child
        .stdin
        .take()
        .ok_or(Error::Unavailable)?
        .write_all(input.as_bytes());
    let out = child.wait_with_output().map_err(|_| Error::Unavailable)?;
    if wrote.is_ok() && out.status.success() {
        Ok(out.stdout)
    } else {
        Err(Error::Retry)
    }
}

pub(super) fn escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char)
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn quoted(s: &str) -> Result<String> {
    if s.chars().any(char::is_control) {
        return Err(Error::Invalid);
    }
    Ok(s.replace('\\', "\\\\").replace('"', "\\\""))
}

pub(super) fn request(
    url: &str,
    method: &str,
    token: Option<&str>,
    etag: Option<&str>,
    data: Option<&str>,
) -> Result<(u16, Value)> {
    let mut config = String::new();
    if let Some(t) = token {
        config.push_str(&format!(
            "header = \"Authorization: Bearer {}\"\n",
            quoted(t)?
        ));
        config.push_str("header = \"Content-Type: application/json\"\n");
    }
    if let Some(tag) = etag {
        config.push_str(&format!("header = \"If-Match: {}\"\n", quoted(tag)?));
    }
    if let Some(s) = data {
        config.push_str(&format!("data-binary = \"{}\"\n", quoted(s)?));
    }
    let bytes = run(
        "/usr/bin/curl",
        &[
            "-q",
            "--silent",
            "--globoff",
            "--proto",
            "=https",
            "--connect-timeout",
            "5",
            "--max-time",
            "15",
            "--max-filesize",
            "1048576",
            "--write-out",
            "\n%{http_code}",
            "--request",
            method,
            "--config",
            "-",
            url,
        ],
        &config,
    )?;
    let text = std::str::from_utf8(&bytes).map_err(|_| Error::Retry)?;
    let (body, code) = text.rsplit_once('\n').ok_or(Error::Retry)?;
    let code = code.parse().map_err(|_| Error::Retry)?;
    let body = serde_json::from_str(body).unwrap_or(Value::Null);
    Ok((code, body))
}

pub(super) fn field(v: &Value, k: &str) -> Result<String> {
    v[k].as_str()
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
        .map(str::to_owned)
        .ok_or(Error::Invalid)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn config_blocks_header_injection() {
        assert!(quoted("token\r\nurl=x").is_err());
        assert_eq!(quoted("\"abc\"").unwrap(), "\\\"abc\\\"");
        assert_eq!(escape("x+y&z@a"), "x%2By%26z%40a");
    }
}
