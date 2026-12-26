//! Resolve only the text requested by the user. A missing application bridge
//! is distinct from a refusal, a blank hit, and a failed or stale request.
use crate::{cursor_ocr, comp_ipc::query_comp_json};
use neuzot_shell_common::services::translate_provider::BrowserContext;
use serde_json::Value;
use std::{
    env,
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

/// None means the terminal is inactive. An active, empty terminal must
/// never fall through to a PRIMARY offer from another client.
fn pty_selection() -> io::Result<Option<bool>> {
    let query = || -> io::Result<String> {
        let mut stream = neuzot_shell_common::drawer_socket::endpoint().connect()?;
        let timeout = Some(Duration::from_millis(120));
        stream.set_read_timeout(timeout)?;
        stream.set_write_timeout(timeout)?;
        writeln!(stream, "text-pty status")?;
        let mut reply = String::new();
        BufReader::new(stream).read_line(&mut reply)?;
        Ok(reply.trim().to_owned())
    };
    match query() {
        Ok(s) if s == "null" => Ok(None),
        Ok(s) if s == "false" => Ok(Some(false)),
        Ok(s) if s.starts_with('{') => Ok(Some(true)),
        Ok(_) => Err(io::ErrorKind::InvalidData.into()),
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused) => {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Selection,
    Word,
}

impl Scope {
    fn command(self) -> &'static str {
        match self {
            Self::Selection => "text-target selection",
            Self::Word => "text-target pointer",
        }
    }

    fn unit(self) -> &'static str {
        match self {
            Self::Selection => "selection",
            Self::Word => "word",
        }
    }
}

pub struct Extracted {
    pub text: String,
    pub context: Option<Box<BrowserContext>>,
}

impl Extracted {
    fn plain(text: String) -> Self {
        Self {
            text,
            context: None,
        }
    }
}

#[derive(Debug, PartialEq)]
enum Route {
    Primary(u64),
    LegacyCursor,
    Service {
        path: PathBuf,
        fallback: Option<(u32, Value)>,
    },
}

fn route(scope: Scope) -> Option<Route> {
    let configured = env::var_os("NEUZOT_TEXT_SOCKET");
    if scope == Scope::Word && configured.as_ref().is_some_and(|p| p.is_empty()) {
        return Some(Route::LegacyCursor);
    }
    let cursor = query_comp_json("cursor")?;
    if cursor.get("error").is_some() || !cursor["x"].is_number() || !cursor["y"].is_number() {
        return None;
    }
    let revision = cursor["primary_revision"].as_u64();
    // A failed query or an unknown protocol version is not a legacy compositor.
    if configured.as_ref().is_some_and(|p| p.is_empty())
        || (configured.is_none() && cursor.get("text_target_version").is_none())
    {
        return match scope {
            Scope::Selection => revision.map(Route::Primary),
            Scope::Word => Some(Route::LegacyCursor),
        };
    }
    if configured.is_none() && cursor["text_target_version"] != 1 {
        return None;
    }
    let target = query_comp_json(scope.command())?;
    let path = match &configured {
        Some(path) => PathBuf::from(path),
        None => PathBuf::from(env::var_os("XDG_RUNTIME_DIR")?).join("neuzot-text/extractor.sock"),
    };
    if scope == Scope::Selection && target.is_null() {
        // A real PRIMARY offer can lack a unique window (XWayland, or two
        // windows on one connection). Never guess which window owns it.
        return match pty_selection().ok()? {
            Some(true) => Some(Route::Service {
                path,
                fallback: None,
            }),
            Some(false) => None,
            None if configured.is_none() => revision.map(Route::Primary),
            None => None,
        };
    }
    let pid = target_pid(scope, &target, revision)?;
    let local = configured.is_none() && browser_absent(pid);
    Some(Route::Service {
        path,
        fallback: local.then_some((pid, target)),
    })
}

fn target_pid(scope: Scope, target: &Value, revision: Option<u64>) -> Option<u32> {
    if target["sensitive"] != false || target.get("error").is_some() {
        return None;
    }
    let id = target["identity"]["window_id"].as_str()?;
    let pid = u32::try_from(target["identity"]["pid"].as_u64()?).ok()?;
    let valid = match scope {
        Scope::Selection => {
            let selection = &target["target"]["selection"];
            selection["owner"] == id && selection["serial"].as_u64()? == revision?
        }
        Scope::Word => {
            let pointer = &target["target"]["pointer"];
            pointer["scale"].as_f64()? > 0.0
                && ["local", "global"].iter().all(|&point| {
                    pointer[point]["x"].is_number() && pointer[point]["y"].is_number()
                })
        }
    };
    (valid && !id.is_empty() && pid > 0).then_some(pid)
}

pub fn has_selection() -> bool {
    route(Scope::Selection).is_some()
}

fn browser_absent(pid: u32) -> bool {
    env::var_os("XDG_RUNTIME_DIR").is_some_and(|dir| {
        PathBuf::from(dir)
            .join(format!("neuzot-browser-{pid}.sock"))
            .try_exists()
            .is_ok_and(|found| !found)
    })
}

// Only an unregistered process is eligible. The v1 extractor also reports
// "unsupported" for restricted browser pages and inaccessible widgets.
// Inspect registration only, never application contents or accessibility settings.
fn atspi_absent(pid: u32, cancelled: &AtomicBool) -> zbus::Result<bool> {
    use zbus::blocking::{connection::Builder, fdo::DBusProxy};
    use zbus::zvariant::OwnedObjectPath;
    let budget = Duration::from_millis(300);
    let start = Instant::now();
    let session = Builder::session()?.method_timeout(budget).build()?;
    let address: String = session
        .call_method(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            Some("org.a11y.Bus"),
            "GetAddress",
            &(),
        )?
        .body()
        .deserialize()?;
    let bus = Builder::address(address.as_str())?
        .method_timeout(budget)
        .build()?;
    let apps: Vec<(String, OwnedObjectPath)> = bus
        .call_method(
            Some("org.a11y.atspi.Registry"),
            "/org/a11y/atspi/accessible/root",
            Some("org.a11y.atspi.Accessible"),
            "GetChildren",
            &(),
        )?
        .body()
        .deserialize()?;
    let dbus = DBusProxy::new(&bus)?;
    for (name, _) in apps {
        if cancelled.load(Ordering::Acquire)
            || start.elapsed() >= budget
            || dbus.get_connection_unix_process_id(name.as_str().try_into()?)? == pid
        {
            return Ok(false);
        }
    }
    Ok(true)
}

pub fn resolve(scope: Scope, cancelled: &AtomicBool) -> Result<Option<Extracted>, String> {
    if cancelled.load(Ordering::Acquire) {
        return Ok(None);
    }
    let Some(route) = route(scope) else {
        return Ok(None);
    };
    let fallback = match route {
        Route::Primary(revision) => return Ok(current_selection(revision, cancelled)),
        Route::LegacyCursor => {
            return cursor_ocr::word(None, cancelled).map(|s| s.map(Extracted::plain));
        }
        Route::Service { path, fallback } => match extract(&path, scope.unit(), cancelled) {
            Some(Reply::Text(text)) => return Ok(Some(text)),
            Some(Reply::Unsupported) => fallback,
            None => return Ok(None),
        },
    };
    let Some((pid, target)) = fallback else {
        return Ok(None);
    };
    let unchanged = || {
        !cancelled.load(Ordering::Acquire)
            && browser_absent(pid)
            && query_comp_json(scope.command()).as_ref() == Some(&target)
    };
    if cancelled.load(Ordering::Acquire)
        || !atspi_absent(pid, cancelled).unwrap_or(false)
        || !unchanged()
    {
        return Ok(None);
    }
    let result = match scope {
        Scope::Selection => target["target"]["selection"]["serial"]
            .as_u64()
            .and_then(|revision| current_selection(revision, cancelled)),
        Scope::Word => cursor_ocr::word(Some(&target), cancelled)?.map(Extracted::plain),
    };
    Ok(result.filter(|_| unchanged()))
}

enum Reply {
    Text(Extracted),
    Unsupported,
}

fn extract(path: &Path, unit: &str, cancelled: &AtomicBool) -> Option<Reply> {
    let mut stream = UnixStream::connect(path).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_millis(50)))
        .ok()?;
    stream
        .set_write_timeout(Some(Duration::from_millis(100)))
        .ok()?;
    let data = serde_json::to_vec(unit).ok()?;
    stream.write_all(&(data.len() as u32).to_be_bytes()).ok()?;
    stream.write_all(&data).ok()?;
    let start = Instant::now();
    let mut read = |mut buf: &mut [u8]| {
        while !buf.is_empty() {
            if cancelled.load(Ordering::Acquire) || start.elapsed().as_secs() >= 4 {
                return None;
            }
            match stream.read(buf) {
                Ok(0) => return None,
                Ok(n) => buf = &mut buf[n..],
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    continue;
                }
                Err(_) => return None,
            }
        }
        Some(())
    };
    let mut header = [0; 4];
    read(&mut header)?;
    let size = u32::from_be_bytes(header) as usize;
    if size > 1024 * 1024 {
        return None;
    }
    let mut body = vec![0; size];
    read(&mut body)?;
    decode(&body, unit)
}

fn decode(bytes: &[u8], unit: &str) -> Option<Reply> {
    let result: Result<Value, String> = serde_json::from_slice(bytes).ok()?;
    let success = match result {
        Err(reason) if reason == "unsupported" => return Some(Reply::Unsupported),
        Err(_) => return None,
        Ok(value) => value,
    };
    let content = &success["content"];
    let text = content["text"].as_str()?;
    if success["unit"] != unit || text.trim().is_empty() || text.contains('\0') {
        return None;
    }
    Some(Reply::Text(Extracted {
        text: text.to_owned(),
        context: BrowserContext::from_content(content),
    }))
}

fn primary_revision() -> Option<u64> {
    query_comp_json("cursor")?["primary_revision"].as_u64()
}

fn current_selection(revision: u64, cancelled: &AtomicBool) -> Option<Extracted> {
    if cancelled.load(Ordering::Acquire) || primary_revision() != Some(revision) {
        return None;
    }
    // Match the extractor's bounded PRIMARY reader. Drop the pipe on
    // overflow before waiting for the child, even for a broken client.
    const LIMIT: usize = 512 * 1024;
    let mut child = Command::new("timeout")
        .args([
            "-k",
            "0.1",
            "0.5",
            "wl-paste",
            "--primary",
            "--no-newline",
            "--type",
            "text",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes);
    if !child.wait().ok()?.success()
        || read.ok()? > LIMIT
        || cancelled.load(Ordering::Acquire)
        || primary_revision() != Some(revision)
    {
        return None;
    }
    let text = String::from_utf8(bytes).ok()?;
    (!text.trim().is_empty() && !text.contains('\0')).then(|| Extracted::plain(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn require_a_stable_nonsensitive_selection() {
        let mut target = json!({
            "identity":{"window_id":"7","pid":123},
            "target":{"selection":{"owner":"7","serial":41}},
            "sensitive":false
        });
        let pid = |target: &Value, revision| target_pid(Scope::Selection, target, revision);
        assert_eq!(pid(&target, Some(41)), Some(123));
        assert_eq!(pid(&target, Some(42)), None);
        assert_eq!(pid(&target, None), None);
        assert_eq!(target_pid(Scope::Word, &target, None), None);
        target["identity"]["window_id"] = "8".into();
        assert_eq!(pid(&target, Some(41)), None);
        target["identity"]["window_id"] = "7".into();
        target["sensitive"] = true.into();
        assert_eq!(pid(&target, Some(41)), None);
        target["sensitive"] = Value::Null;
        assert_eq!(pid(&target, Some(41)), None);
    }

    #[test]
    fn reject_incomplete_or_blocked_pointer_targets() {
        let mut target = json!({
            "identity":{"window_id":"8","pid":123},
            "target":{"pointer":{"global":{"x":100,"y":200},"local":{"x":10,"y":20},"scale":1.5}},
            "sensitive":false
        });
        let pid = |target: &Value| target_pid(Scope::Word, target, None);
        assert_eq!(pid(&target), Some(123));
        assert_eq!(pid(&Value::Null), None);
        target["sensitive"] = true.into();
        assert_eq!(pid(&target), None);
        target["sensitive"] = false.into();
        target["target"]["pointer"]["global"]["x"] = Value::Null;
        assert_eq!(pid(&target), None);
    }

    #[test]
    fn only_explicit_unsupported_can_request_a_bridge_check() {
        assert!(matches!(
            decode(br#"{"Err":"unsupported"}"#, "word"),
            Some(Reply::Unsupported)
        ));
        for reason in [
            "forbidden",
            "stale",
            "no_target",
            "cancelled",
            "timeout",
            "extraction",
            "unknown",
        ] {
            let bytes = serde_json::to_vec(&json!({"Err":reason})).unwrap();
            assert!(decode(&bytes, "word").is_none());
        }
        for malformed in [
            "",
            "null",
            "{}",
            r#"{"Err":null}"#,
            r#"{"Err":"unsupported","Ok":{}}"#,
            r#"{"Err":"unsupported","Err":"forbidden"}"#,
            r#"{"Ok":{"unit":"word","content":{"text":" \t"}}}"#,
            r#"{"Ok":{"unit":"word","content":{"text":"x\u0000y"}}}"#,
        ] {
            assert!(decode(malformed.as_bytes(), "word").is_none());
        }
    }

    #[test]
    fn only_matching_units_preserve_original_text_and_web_context() {
        let payload = json!({"Ok":{"unit":"selection","content":{
            "text":" 원문\n","source":"browser","metadata":{
                "role":"code","context":{"before":"git","after":"now"}
            }
        }}})
        .to_string();
        assert!(decode(payload.as_bytes(), "word").is_none());
        let Some(Reply::Text(hit)) = decode(payload.as_bytes(), "selection") else {
            panic!("expected browser selection");
        };
        assert_eq!(hit.text, " 원문\n");
        assert_eq!(hit.context.unwrap().before, "git");
        assert!(Extracted::plain("원문".into()).context.is_none());
    }

    #[test]
    fn a_cancelled_lookup_never_starts_a_provider() {
        for scope in [Scope::Word, Scope::Selection] {
            assert!(resolve(scope, &AtomicBool::new(true)).unwrap().is_none());
        }
    }
}
