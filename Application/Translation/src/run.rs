//! Only this process holds provider handles. A disconnect, timeout or failed
//! write drops this operation's guard, including while the child is starting.
use crate::{cache::{self, Lookup, TranslationCache}, provider, session::fail};
use neuzot_llm::{StreamEvent, Report, kill_group};
use neuzot_shell_common::{
    config::UiLanguage,
    services::ai_backend::error_message,
    translate_state::{Frame, routing::Plan},
};
use neuzot_translation::document::MAX_RESULT;
use neuzot_translation_protocol::{self as ipc, stream::peer_waiting};
use std::{
    io,
    os::unix::net::UnixStream,
    sync::{Arc, Mutex, atomic::AtomicU32, mpsc},
    time::{Duration, Instant},
};

#[derive(Default)]
struct Running(Arc<AtomicU32>);

impl Drop for Running {
    fn drop(&mut self) {
        kill_group(&self.0);
    }
}

pub(crate) fn translate(
    stream: &mut UnixStream,
    plan: &Plan,
    cache: &Mutex<TranslationCache>,
    lang: UiLanguage,
    bus: &zbus::Connection,
) -> io::Result<()> {
    let selection = &plan.selection;
    let lookup = cache.lock().map_err(|_| io::Error::other("Cache unavailable"))?
        .begin(&plan.req, &selection.provider, &selection.label());
    let mut pending = match lookup {
        Lookup::Hit(hit) => {
            ipc::send(stream, &Frame::Chunk(hit))?;
            return ipc::send(stream, &Frame::Done {
                ok: true,
                err: None,
                report: Report { local_cache: true, ..Report::default() },
            });
        }
        Lookup::Miss(entry) => Some(entry),
        Lookup::Bypass => None,
    };

    let running = Running::default();
    let (tx, rx) = mpsc::sync_channel(32);
    if !peer_waiting(stream) {
        return Ok(());
    }
    if let Err(error) = provider::start(&plan.req, selection, running.0.clone(), tx, bus) {
        return fail(stream, error);
    }
    let deadline = Instant::now() + ipc::RUN_TIMEOUT;
    let mut result = String::new();
    let mut bytes = 0;
    let mut received = false;
    loop {
        if !peer_waiting(stream) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return fail(stream, lang.pick("번역 시간이 초과되었습니다.", "Translation timed out."));
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(StreamEvent::Chunk(text)) => {
                bytes += text.len();
                if bytes > MAX_RESULT {
                    return fail(stream, lang.pick(
                        "번역 결과가 너무 큽니다. 원문을 나눠 주세요.",
                        "Translation too large. Split the source and try again.",
                    ));
                }
                received |= !text.trim().is_empty();
                if bytes > cache::MAX_BYTES {
                    pending = None;
                } else if pending.is_some() {
                    result.push_str(&text);
                }
                ipc::send(stream, &Frame::Chunk(text))?;
            }
            Ok(StreamEvent::Stderr(_)) => continue,
            Ok(StreamEvent::Done { error, report }) => {
                let err = error.as_ref().map(|e| error_message(e, lang));
                let ok = err.is_none() && received;
                let err = (!ok).then(|| {
                    let mut message = err.unwrap_or_else(|| lang.pick(
                        "번역 응답이 비어 있거나 중단됐습니다.",
                        "Empty or interrupted translation.",
                    ).to_owned());
                    message.truncate(message.floor_char_boundary(4096));
                    message
                });
                if !peer_waiting(stream) {
                    return Ok(());
                }
                ipc::send(stream, &Frame::Done { ok, err, report })?;
                // Do not retain partial output or a result the client could
                // not receive. The lock is never held across provider or IPC I/O.
                if ok && let Some(entry) = pending && let Ok(mut cache) = cache.lock() {
                    cache.finish(*entry, result);
                }
                return Ok(());
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            _ => return fail(stream, lang.pick(
                "번역 제공자 연결이 끊겼습니다.",
                "The translation provider disconnected.",
            )),
        }
    }
}
