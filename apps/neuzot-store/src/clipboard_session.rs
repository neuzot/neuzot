use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::OwnedFd as StdOwnedFd;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use wl_clipboard_rs::{
    copy::{self, MimeSource, MimeType, Options, Seat as CopySeat, Source},
    paste::Seat as WatchSeat,
    utils::is_text,
    watch::{ClipboardEvent, ClipboardType, Watcher},
};
use zbus::{
    blocking::{Connection, Proxy},
    zvariant::OwnedFd,
};

const BUS: &str = "org.neuzot.Clipboard";
const PATH: &str = "/org/neuzot/Clipboard";
const IFACE: &str = "org.neuzot.Clipboard";
const MAX_FORMATS: usize = 32;
const MAX_FORMAT_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SELECTION_BYTES: u64 = 128 * 1024 * 1024;

type FormatData = Vec<(String, Vec<u8>)>;

enum SessionEvent {
    Changed(FormatData),
    Cleared,
    WatcherStopped,
}

pub fn run() -> Result<(), String> {
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    let connection = loop {
        match Connection::session() {
            Ok(connection) => break connection,
            Err(err) if std::time::Instant::now() < deadline => {
                eprintln!("[neuzot-clipboard] waiting for session bus: {err}");
                thread::sleep(Duration::from_millis(500));
            }
            Err(err) => return Err(format!("D-Bus: {err}")),
        }
    };
    let proxy = Proxy::new(&connection, BUS, PATH, IFACE).map_err(|e| e.to_string())?;
    let session_id: String = loop {
        match proxy.call("RegisterSession", &()) {
            Ok(id) => break id,
            Err(err) if std::time::Instant::now() < deadline => {
                eprintln!("[neuzot-clipboard] waiting for clipboard service: {err}");
                thread::sleep(Duration::from_millis(500));
            }
            Err(err) => return Err(format!("RegisterSession: {err}")),
        }
    };
    let _registration = SessionRegistration {
        connection: &connection,
        session_id: session_id.clone(),
    };

    let (event_tx, event_rx) = mpsc::channel();
    thread::Builder::new()
        .name("neuzot-clipboard-watch".into())
        .spawn(move || watch_session(event_tx))
        .map_err(|e| e.to_string())?;

    let mut revision = 0u64;
    let mut last_published: Option<FormatData> = None;
    sync_current(&proxy, &mut revision, &mut last_published, false)?;

    loop {
        match event_rx.recv_timeout(Duration::from_millis(250)) {
            Ok(SessionEvent::Changed(formats)) => {
                if formats.is_empty() {
                    continue;
                }
                sync_current(&proxy, &mut revision, &mut last_published, false)?;
                if last_published
                    .as_ref()
                    .is_some_and(|last| formats_equivalent(last, &formats))
                {
                    continue;
                }
                let fds = formats_to_fds(&formats)?;
                let new_revision: u64 = proxy
                    .call("ImportCurrent", &(session_id.as_str(), fds))
                    .map_err(|e| format!("ImportCurrent: {e}"))?;
                revision = new_revision;
                last_published = Some(expand_text_formats(&formats));
                publish(&formats)?;
            }
            Ok(SessionEvent::Cleared) => {
                // Clipboard persistence restores the last global item when an
                // application drops ownership or exits.
                sync_current(&proxy, &mut revision, &mut last_published, true)?;
            }
            Ok(SessionEvent::WatcherStopped) => {
                return Err("Wayland clipboard watcher stopped".into());
            }
            Err(RecvTimeoutError::Timeout) => {
                sync_current(&proxy, &mut revision, &mut last_published, false)?;
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err("clipboard watcher disconnected".into());
            }
        }
    }
}

struct SessionRegistration<'a> {
    connection: &'a Connection,
    session_id: String,
}

impl Drop for SessionRegistration<'_> {
    fn drop(&mut self) {
        if let Ok(proxy) = Proxy::new(self.connection, BUS, PATH, IFACE) {
            let _ = proxy.call::<_, _, ()>("UnregisterSession", &(self.session_id.as_str(),));
        }
    }
}

fn watch_session(tx: Sender<SessionEvent>) {
    let Ok(mut watcher) = Watcher::new(ClipboardType::Regular, WatchSeat::Unspecified) else {
        let _ = tx.send(SessionEvent::WatcherStopped);
        return;
    };
    loop {
        let event = match watcher.next_event() {
            Ok(Some(event)) => event,
            Ok(None) | Err(_) => {
                let _ = tx.send(SessionEvent::WatcherStopped);
                return;
            }
        };
        match event {
            ClipboardEvent::Changed {
                mime_types,
                mut offer,
                ..
            } => {
                let mut formats = Vec::new();
                let mut total = 0u64;
                for mime in deduplicate_valid_mimes(mime_types) {
                    let Ok(mut pipe) = offer.receive(&mime) else {
                        continue;
                    };
                    let mut bytes = Vec::new();
                    if pipe
                        .by_ref()
                        .take(MAX_FORMAT_BYTES + 1)
                        .read_to_end(&mut bytes)
                        .is_err()
                        || bytes.len() as u64 > MAX_FORMAT_BYTES
                    {
                        continue;
                    }
                    total = total.saturating_add(bytes.len() as u64);
                    if total > MAX_SELECTION_BYTES {
                        break;
                    }
                    formats.push((mime, bytes));
                }
                let _ = tx.send(SessionEvent::Changed(formats));
            }
            ClipboardEvent::Cleared { .. } => {
                let _ = tx.send(SessionEvent::Cleared);
            }
        }
    }
}

fn deduplicate_valid_mimes(mime_types: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    mime_types
        .into_iter()
        .filter(|mime| {
            !mime.is_empty() && mime.len() <= 255 && mime.bytes().all(|b| b.is_ascii_graphic())
        })
        .filter(|mime| seen.insert(mime.clone()))
        .take(MAX_FORMATS)
        .collect()
}

fn expand_text_formats(formats: &FormatData) -> FormatData {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut text_bytes: Option<&[u8]> = None;
    for (mime, bytes) in formats {
        if out.len() >= MAX_FORMATS {
            break;
        }
        if seen.insert(mime.clone()) {
            if text_bytes.is_none() && is_text(mime) {
                text_bytes = Some(bytes.as_slice());
            }
            out.push((mime.clone(), bytes.clone()));
        }
    }
    if let Some(bytes) = text_bytes {
        for alias in [
            "text/plain;charset=utf-8",
            "text/plain",
            "STRING",
            "UTF8_STRING",
            "TEXT",
        ] {
            if out.len() >= MAX_FORMATS {
                break;
            }
            if seen.insert(alias.to_string()) {
                out.push((alias.to_string(), bytes.to_vec()));
            }
        }
    }
    out
}

fn formats_equivalent(a: &FormatData, b: &FormatData) -> bool {
    let to_map = |formats: &FormatData| -> BTreeMap<String, Vec<u8>> {
        expand_text_formats(formats).into_iter().collect()
    };
    to_map(a) == to_map(b)
}

fn sync_current(
    proxy: &Proxy<'_>,
    revision: &mut u64,
    last: &mut Option<FormatData>,
    force: bool,
) -> Result<(), String> {
    let (new_revision, metadata): (u64, Vec<(String, u64)>) =
        proxy.call("GetCurrent", &()).map_err(|e| e.to_string())?;
    if new_revision == *revision && !force {
        return Ok(());
    }
    if metadata.is_empty() {
        if !force {
            let _ = copy::clear(copy::ClipboardType::Regular, CopySeat::All);
        }
        *revision = new_revision;
        *last = None;
        return Ok(());
    }
    let mut formats = Vec::with_capacity(metadata.len());
    for (mime, _) in metadata {
        let fd: OwnedFd = match proxy.call("ReadCurrent", &(new_revision, mime.as_str())) {
            Ok(fd) => fd,
            Err(err) if err.to_string().contains("StaleRevision") => return Ok(()),
            Err(err) => return Err(err.to_string()),
        };
        let std_fd: StdOwnedFd = fd.into();
        let file = File::from(std_fd);
        let mut bytes = Vec::new();
        file.take(MAX_FORMAT_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() as u64 > MAX_FORMAT_BYTES {
            return Err("clipboard format exceeds size limit".into());
        }
        formats.push((mime, bytes));
    }
    *revision = new_revision;
    *last = Some(expand_text_formats(&formats));
    publish(&formats)
}

fn publish(formats: &FormatData) -> Result<(), String> {
    if formats.is_empty() {
        copy::clear(copy::ClipboardType::Regular, CopySeat::All).map_err(|e| e.to_string())?;
        return Ok(());
    }
    let expanded = expand_text_formats(formats);
    let sources = expanded
        .into_iter()
        .map(|(mime, bytes)| MimeSource {
            source: Source::Bytes(bytes.into_boxed_slice()),
            mime_type: MimeType::Specific(mime),
        })
        .collect();
    let mut options = Options::new();
    options.omit_additional_text_mime_types(true);
    options.copy_multi(sources).map_err(|e| e.to_string())
}

fn formats_to_fds(formats: &FormatData) -> Result<Vec<(String, OwnedFd)>, String> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let mut result = Vec::with_capacity(formats.len());
    for (mime, bytes) in formats {
        let path = std::env::temp_dir().join(format!(
            "neuzot-clip-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true).mode(0o600);
        let mut file = options.open(&path).map_err(|e| e.to_string())?;
        file.write_all(bytes).map_err(|e| e.to_string())?;
        drop(file);
        let reader = File::open(&path).map_err(|e| e.to_string())?;
        let _ = fs::remove_file(path);
        let fd: StdOwnedFd = reader.into();
        result.push((mime.clone(), fd.into()));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deduplicate_valid_mimes_drops_duplicates_and_invalid_entries() {
        let input = vec![
            "".to_string(),
            "text/plain".to_string(),
            "text/plain".to_string(),
            "bad mime".to_string(),
            "text/plain;charset=utf-8".to_string(),
            "UTF8_STRING".to_string(),
            "text/plain;charset=utf-8".to_string(),
        ];
        assert_eq!(
            deduplicate_valid_mimes(input),
            vec![
                "text/plain".to_string(),
                "text/plain;charset=utf-8".to_string(),
                "UTF8_STRING".to_string(),
            ]
        );
    }

    #[test]
    fn formats_equivalent_matches_single_text_mime_and_reordered_wayland_offers() {
        let payload = b"  \xed\x95\x9c\xea\xb8\x80 \xeb\xac\xb8\xec\x9e\x90\xec\x97\xb4 \xf0\x9f\x99\x82\nsecond line\n\n".to_vec();
        let from_set_current = vec![("text/plain;charset=utf-8".to_string(), payload.clone())];
        let from_wayland_reordered = vec![
            ("UTF8_STRING".to_string(), payload.clone()),
            ("text/plain".to_string(), payload.clone()),
            ("TEXT".to_string(), payload.clone()),
            ("STRING".to_string(), payload.clone()),
            ("text/plain;charset=utf-8".to_string(), payload.clone()),
        ];
        assert!(formats_equivalent(&from_set_current, &from_wayland_reordered));

        let modified = vec![("text/plain;charset=utf-8".to_string(), b"other".to_vec())];
        assert!(!formats_equivalent(&from_set_current, &modified));
    }
}
