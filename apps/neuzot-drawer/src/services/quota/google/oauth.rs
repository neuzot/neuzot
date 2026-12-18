//! Desktop OAuth with a one-use loopback listener and PKCE.
use super::{
    Error, Result,
    http::{escape, field, request, run},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const SCOPE: &str = "https://www.googleapis.com/auth/calendar.app.created";
const TOKEN: &str = "https://oauth2.googleapis.com/token";

pub(super) fn random() -> Result<String> {
    let mut bytes = [0; 32];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|_| Error::Unavailable)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn decode(s: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut b = s.bytes();
    while let Some(c) = b.next() {
        out.push(match c {
            b'%' => {
                u8::from_str_radix(std::str::from_utf8(&[b.next()?, b.next()?]).ok()?, 16).ok()?
            }
            b'+' => b' ',
            x => x,
        });
    }
    String::from_utf8(out).ok()
}

fn callback(line: &str, state: &str) -> Option<Result<String>> {
    let q = line.strip_prefix("GET /?")?.split_once(' ')?.0;
    let param = |key: &str| {
        let mut it = q
            .split('&')
            .filter_map(|s| s.split_once('='))
            .filter(|(k, _)| *k == key);
        let value = it.next()?.1;
        if it.next().is_some() {
            return None;
        }
        decode(value)
    };
    if param("state")?.as_str() != state {
        return None;
    }
    Some(param("code").filter(|c| !c.is_empty()).ok_or(Error::Auth))
}

fn listen(socket: TcpListener, state: &str, mut active: impl FnMut() -> bool) -> Result<String> {
    socket
        .set_nonblocking(true)
        .map_err(|_| Error::Unavailable)?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(180) && active() {
        match socket.accept() {
            Ok((mut client, _)) => {
                client
                    .set_read_timeout(Some(Duration::from_secs(1)))
                    .map_err(|_| Error::Unavailable)?;
                let mut line = String::new();
                if BufReader::new((&client).take(8192))
                    .read_line(&mut line)
                    .is_err()
                {
                    continue;
                }
                if let Some(r) = callback(&line, state) {
                    let _=client.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\nConnection: close\r\n\r\nReturn to Neuzot to check the connection.");
                    return r;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(100))
            }
            _ => return Err(Error::Unavailable),
        }
    }
    Err(Error::Auth)
}

fn token(client: &Path, grant: &str) -> Result<Value> {
    let installed = credentials(client)?;
    let mut form = format!(
        "client_id={}&{grant}",
        escape(&field(&installed, "client_id")?)
    );
    if let Some(secret) = installed["client_secret"].as_str() {
        form.push_str("&client_secret=");
        form.push_str(&escape(secret));
    }
    let (code, v) = request(TOKEN, "POST", None, None, Some(&form))?;
    match code {
        200 => Ok(v),
        400 | 401 | 403 => Err(Error::Auth),
        _ => Err(Error::Retry),
    }
}

fn credentials(path: &Path) -> Result<Value> {
    if !fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= 65536) {
        return Err(Error::Setup);
    }
    let data = fs::read(path).map_err(|_| Error::Setup)?;
    let mut v: Value = serde_json::from_slice(&data).map_err(|_| Error::Setup)?;
    let installed = v.get_mut("installed").ok_or(Error::Setup)?.take();
    if !field(&installed, "client_id").is_ok_and(|id| id.ends_with(".apps.googleusercontent.com")) {
        return Err(Error::Setup);
    }
    Ok(installed)
}

pub(super) fn authorize(
    client: &Path,
    mut active: impl FnMut() -> bool,
) -> Result<(String, String)> {
    let id = field(&credentials(client)?, "client_id")?;
    let socket = TcpListener::bind(("127.0.0.1", 0)).map_err(|_| Error::Unavailable)?;
    let redirect = escape(&format!(
        "http://{}/",
        socket.local_addr().map_err(|_| Error::Unavailable)?
    ));
    let state = random()?;
    let verifier = random()?;
    let challenge = challenge(&verifier);
    let url = format!(
        "https://accounts.google.com/o/oauth2/v2/auth?client_id={}&redirect_uri={redirect}&response_type=code&scope={}&access_type=offline&prompt=consent&state={state}&code_challenge={challenge}&code_challenge_method=S256",
        escape(&id),
        escape(SCOPE)
    );
    if !active() {
        return Err(Error::Cancelled);
    }
    // A newly launched browser may outlive the drawer. Do not let it keep
    // a captured stdout pipe open while this worker waits for the redirect.
    if !Command::new("/usr/bin/timeout")
        .args(["-k", "1", "15", "/usr/bin/xdg-open", &url])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
    {
        return Err(Error::Unavailable);
    }

    let code = listen(socket, &state, &mut active)?;
    if !active() {
        return Err(Error::Cancelled);
    }
    let v = token(
        client,
        &format!(
            "grant_type=authorization_code&redirect_uri={redirect}&code={}&code_verifier={verifier}",
            escape(&code)
        ),
    )?;
    Ok((field(&v, "access_token")?, field(&v, "refresh_token")?))
}

pub(super) fn refresh(client: &Path, key: &str) -> Result<String> {
    let secret = run(
        "/usr/bin/secret-tool",
        &["lookup", "application", "neuzot-quota", "connection", key],
        "",
    )
    .map_err(|_| Error::Keyring)?;
    let refresh = std::str::from_utf8(&secret)
        .map_err(|_| Error::Keyring)?
        .trim();
    let v = token(
        client,
        &format!("grant_type=refresh_token&refresh_token={}", escape(refresh)),
    )?;
    field(&v, "access_token")
}

pub(super) fn store(key: &str, refresh: &str) -> Result<()> {
    run(
        "/usr/bin/secret-tool",
        &[
            "store",
            "--label=Neuzot Calendar",
            "application",
            "neuzot-quota",
            "connection",
            key,
        ],
        refresh,
    )
    .map_err(|_| Error::Keyring)?;
    Ok(())
}

pub(super) fn clear(key: &str) -> Result<()> {
    run(
        "/usr/bin/secret-tool",
        &["clear", "application", "neuzot-quota", "connection", key],
        "",
    )
    .map_err(|_| Error::Keyring)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn require_one_matching_state_and_code() {
        assert_eq!(
            callback("GET /?code=4%2Fxyz%2B&state=s HTTP/1.1", "s")
                .unwrap()
                .unwrap(),
            "4/xyz+"
        );
        assert!(callback("GET /?code=c&state=other HTTP/1.1", "s").is_none());
        assert!(callback("GET /?code=c&state=s&state=x HTTP/1.1", "s").is_none());
        assert!(
            callback("GET /?error=denied&state=s HTTP/1.1", "s")
                .unwrap()
                .is_err()
        );
        assert!(
            callback("GET /?code=c&code=d&state=s HTTP/1.1", "s")
                .unwrap()
                .is_err()
        );
        assert!(
            callback("GET /?code=%ZZ&state=s HTTP/1.1", "s")
                .unwrap()
                .is_err()
        );
    }
    #[test]
    fn pkce_matches_rfc7636_appendix_b() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }
}
