use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd as StdOwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, poll};
use wl_clipboard_rs::{
    copy::{self, MimeSource, MimeType, Options, Seat as CopySeat, Source},
    paste::{self, Seat as WatchSeat},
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
    Receiving,
    Changed(FormatData),
    Cleared,
    Poll,
}

pub fn run() -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let connection = loop {
        match Connection::session() {
            Ok(connection) => break connection,
            Err(err) if Instant::now() < deadline => {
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
            Err(err) if Instant::now() < deadline => {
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

    // Watcher reports the live selection first. Do not replace it with an
    // older saved entry on startup or while the owner is still transferring.
    let (event_tx, event_rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("neuzot-clipboard-watch".into())
        .spawn(move || watch_session(event_tx))
        .map_err(|e| e.to_string())?;

    let restore_hint = std::env::var("NEUZOT_CLIPBOARD_RESTORE_HINT").ok();
    let mut current = Snapshot::default();
    let mut receiving = true;
    loop {
        let event = match event_rx.recv_timeout(Duration::from_millis(250)) {
            Ok(SessionEvent::Receiving) => {
                receiving = true;
                continue;
            }
            Ok(event) => {
                receiving = false;
                event
            }
            Err(RecvTimeoutError::Timeout) if receiving => continue,
            Err(RecvTimeoutError::Timeout) => SessionEvent::Poll,
            Err(RecvTimeoutError::Disconnected) => {
                return Err("Wayland clipboard watcher stopped".into());
            }
        };

        // Reading the latest revision must not itself take Wayland ownership.
        // The drawer can write the vault and Wayland in the same operation.
        let updated = current.refresh(&proxy)?;
        match event.action(&current.formats, updated) {
            Action::Import(formats) => {
                let fds = formats_to_fds(&formats)?;
                current.revision = proxy
                    .call("ImportCurrent", &(session_id.as_str(), fds))
                    .map_err(|e| format!("ImportCurrent: {e}"))?;
                current.formats = formats;
            }
            Action::Restore => {
                // The compositor can reject stale restores atomically. When
                // running standalone, at least check the seat before writing.
                if restore_hint.is_some()
                    || matches!(
                        paste::get_mime_types(
                            paste::ClipboardType::Regular,
                            WatchSeat::Unspecified
                        ),
                        Err(paste::Error::ClipboardEmpty)
                    )
                {
                    publish(&current.formats, restore_hint.as_deref())?;
                }
            }
            Action::Publish => publish(&current.formats, None)?,
            Action::Keep => {}
        }
    }
}

#[derive(Default)]
struct Snapshot {
    revision: u64,
    formats: FormatData,
}

#[derive(Debug, PartialEq)]
enum Action {
    Import(FormatData),
    Restore,
    Publish,
    Keep,
}

impl SessionEvent {
    fn action(self, current: &FormatData, updated: bool) -> Action {
        match self {
            // An observed offer belongs to the app. Re-publishing here cancels
            // the source and can turn queued reads into empty self-copies.
            Self::Changed(formats)
                if !formats.is_empty() && !formats_equivalent(current, &formats) =>
            {
                Action::Import(formats)
            }
            Self::Cleared if !current.is_empty() => Action::Restore,
            Self::Poll if updated => Action::Publish,
            _ => Action::Keep,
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

fn watch_session(tx: SyncSender<SessionEvent>) {
    let Ok(mut watcher) = Watcher::new(ClipboardType::Regular, WatchSeat::Unspecified) else {
        return;
    };
    while let Ok(Some(event)) = watcher.next_event() {
        let event = match event {
            ClipboardEvent::Changed {
                mime_types,
                mut offer,
                ..
            } => {
                if tx.send(SessionEvent::Receiving).is_err() {
                    return;
                }
                let deadline = Instant::now() + Duration::from_secs(3);
                let formats = collect_offer(mime_types, |mime, limit| {
                    if Instant::now() >= deadline {
                        return None;
                    }
                    let pipe = offer.receive(mime).ok()?;
                    read_transfer(pipe, limit, deadline)
                });
                SessionEvent::Changed(formats)
            }
            ClipboardEvent::Cleared { .. } => SessionEvent::Cleared,
        };
        if tx.send(event).is_err() {
            break;
        }
    }
}

// A client may exit without writing, or leave a pipe open indefinitely.
// Bound the entire offer, including any partial transfer, by a single deadline.
fn read_transfer(mut pipe: impl AsFd + Read, limit: u64, deadline: Instant) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        let remaining = deadline.checked_duration_since(Instant::now())?;
        let timeout = remaining.try_into().ok()?;
        let mut fds = [PollFd::new(&pipe, PollFlags::IN)];
        match poll(&mut fds, Some(&timeout)) {
            Err(rustix::io::Errno::INTR) => continue,
            Err(_) | Ok(0) => return None,
            Ok(_) => {}
        }
        match pipe.read(&mut buf) {
            Ok(0) => return Some(bytes),
            Ok(n) if (bytes.len() + n) as u64 <= limit => bytes.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            _ => return None,
        }
    }
}

fn collect_offer(
    mime_types: Vec<String>,
    mut receive: impl FnMut(&str, u64) -> Option<Vec<u8>>,
) -> FormatData {
    let mut formats = Vec::new();
    let mut remaining = MAX_SELECTION_BYTES;
    for mime in deduplicate_valid_mimes(mime_types) {
        let Some(bytes) = receive(&mime, remaining.min(MAX_FORMAT_BYTES)) else {
            continue;
        };
        if bytes.is_empty() {
            continue;
        }
        remaining -= bytes.len() as u64;
        formats.push((mime, bytes));
        if remaining == 0 {
            break;
        }
    }
    usable_formats(formats)
}

// Browser origin metadata can still arrive when the actual transfer failed.
// Keep it alongside useful data, never as a standalone clipboard item.
fn usable_formats(mut formats: FormatData) -> FormatData {
    if formats.iter().all(|(mime, _)| {
        matches!(
            mime.as_str(),
            "text/x-moz-url-priv"
                | "chromium/x-source-url"
                | "chromium/x-internal-source-rfh-token"
        )
    }) {
        formats.clear();
    }
    formats
}

const TEXT_ALIASES: [&str; 5] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "TEXT",
    "STRING",
];

fn text_priority(mime: &str) -> usize {
    TEXT_ALIASES
        .iter()
        .position(|alias| mime.eq_ignore_ascii_case(alias))
        .unwrap_or(TEXT_ALIASES.len())
}

fn is_payload(mime: &str) -> bool {
    !matches!(
        mime,
        "SAVE_TARGETS" | "TARGETS" | "TIMESTAMP" | "MULTIPLE" | "INCR"
    )
}

fn deduplicate_valid_mimes(mime_types: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut mimes: Vec<_> = mime_types
        .into_iter()
        .filter(|mime| {
            !mime.is_empty()
                && mime.len() <= 255
                && mime.bytes().all(|b| b.is_ascii_graphic())
                && is_payload(mime)
        })
        .filter(|mime| seen.insert(mime.clone()))
        .collect();
    // Read plain text before private browser metadata or legacy conversions.
    mimes.sort_by_key(|mime| text_priority(mime));
    mimes.truncate(MAX_FORMATS);
    mimes
}

// Borrow payloads while comparing aliases. HTML and private browser URLs
// must never become plain text just because they were offered first.
fn expanded_formats(formats: &FormatData) -> BTreeMap<&str, &[u8]> {
    let mut out: BTreeMap<_, _> = formats
        .iter()
        .map(|(mime, bytes)| (mime.as_str(), bytes.as_slice()))
        .collect();
    let text = out
        .iter()
        .filter(|(mime, _)| text_priority(mime) < TEXT_ALIASES.len())
        .min_by_key(|(mime, _)| text_priority(mime))
        .map(|(_, bytes)| *bytes);
    if let Some(bytes) = text {
        for alias in TEXT_ALIASES {
            if out.len() >= MAX_FORMATS {
                break;
            }
            out.entry(alias).or_insert(bytes);
        }
    }
    out
}

fn formats_equivalent(a: &FormatData, b: &FormatData) -> bool {
    expanded_formats(a) == expanded_formats(b)
}

impl Snapshot {
    fn refresh(&mut self, proxy: &Proxy<'_>) -> Result<bool, String> {
        let (revision, metadata): (u64, Vec<(String, u64)>) =
            proxy.call("GetCurrent", &()).map_err(|e| e.to_string())?;
        if revision == self.revision {
            return Ok(false);
        }
        let cleared = metadata.is_empty();
        let mut formats = Vec::with_capacity(metadata.len());
        for (mime, size) in metadata {
            // Old vaults may contain empty aliases from cancelled transfers.
            if size == 0 || !is_payload(&mime) {
                continue;
            }
            let fd: OwnedFd = match proxy.call("ReadCurrent", &(revision, mime.as_str())) {
                Ok(fd) => fd,
                Err(err) if err.to_string().contains("StaleRevision") => return Ok(false),
                Err(err) => return Err(err.to_string()),
            };
            let std_fd: StdOwnedFd = fd.into();
            let mut bytes = Vec::new();
            File::from(std_fd)
                .take(MAX_FORMAT_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            if bytes.len() as u64 == size && size <= MAX_FORMAT_BYTES {
                formats.push((mime, bytes));
            }
        }
        self.revision = revision;
        self.formats = usable_formats(formats);
        // Explicit clearing is different from an unreadable historical entry.
        Ok(cleared || !self.formats.is_empty())
    }
}

fn publish(formats: &FormatData, restore_hint: Option<&str>) -> Result<(), String> {
    if formats.is_empty() {
        copy::clear(copy::ClipboardType::Regular, CopySeat::All).map_err(|e| e.to_string())?;
        return Ok(());
    }
    let expanded = expanded_formats(formats);
    let mut sources: Vec<_> = expanded
        .into_iter()
        .map(|(mime, bytes)| MimeSource {
            source: Source::Bytes(bytes.into()),
            mime_type: MimeType::Specific(mime.into()),
        })
        .collect();
    if let Some(hint) = restore_hint {
        sources.push(MimeSource {
            source: Source::Bytes(Box::default()),
            mime_type: MimeType::Specific(hint.into()),
        });
    }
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

    fn text(value: &str) -> FormatData {
        vec![("text/plain;charset=utf-8".into(), value.as_bytes().to_vec())]
    }

    #[test]
    fn local_copy_imports_without_reclaiming_the_selection() {
        let mut current = text("old");
        for value in ["first", "한글\n🙂", "old", "last"] {
            let next = text(value);
            assert_eq!(
                SessionEvent::Changed(next.clone()).action(&current, true),
                Action::Import(next.clone())
            );
            current = next;
            assert_eq!(SessionEvent::Poll.action(&current, false), Action::Keep);
            assert_eq!(
                SessionEvent::Changed(current.clone()).action(&current, false),
                Action::Keep
            );
        }
        assert_eq!(
            SessionEvent::Cleared.action(&current, false),
            Action::Restore
        );
        assert_eq!(SessionEvent::Poll.action(&current, true), Action::Publish);
        assert_eq!(
            SessionEvent::Cleared.action(&Vec::new(), true),
            Action::Keep
        );
    }

    #[test]
    fn cancelled_browser_offers_never_replace_a_good_copy() {
        let saved = text("original");
        for types in [
            vec![
                "UTF8_STRING",
                "SAVE_TARGETS",
                "COMPOUND_TEXT",
                "text/plain",
                "text/x-moz-url-priv",
            ],
            vec![
                "chromium/x-source-url",
                "chromium/x-internal-source-rfh-token",
                "TEXT",
            ],
            vec!["text/plain;charset=utf-8", "text/plain", "STRING"],
        ] {
            let formats =
                collect_offer(types.into_iter().map(String::from).collect(), |mime, _| {
                    assert_ne!(mime, "SAVE_TARGETS");
                    Some(Vec::new())
                });
            assert_eq!(
                SessionEvent::Changed(formats).action(&saved, false),
                Action::Keep
            );
        }
    }

    #[test]
    fn private_browser_metadata_alone_cannot_become_the_current_copy() {
        let mimes = [
            "text/plain",
            "chromium/x-source-url",
            "chromium/x-internal-source-rfh-token",
        ];
        let captured = collect_offer(mimes.map(String::from).into(), |mime, _| {
            (mime != "text/plain").then(|| b"metadata".to_vec())
        });
        assert!(captured.is_empty());
    }

    #[test]
    fn restored_text_prefers_live_utf8_over_private_metadata_or_empty_aliases() {
        let data = "한글\nsecond line\n".as_bytes();
        let mimes = [
            "text/x-moz-url-priv",
            "TEXT",
            "text/plain;charset=utf-8",
            "UTF8_STRING",
            "text/plain",
        ];
        let mut requests = Vec::new();
        let formats = collect_offer(mimes.map(String::from).into(), |mime, _| {
            requests.push(mime.to_string());
            match mime {
                "UTF8_STRING" => Some(data.to_vec()),
                "text/x-moz-url-priv" => Some(b"internal".to_vec()),
                "TEXT" => None,
                _ => Some(Vec::new()),
            }
        });
        assert_eq!(&requests[..2], ["text/plain;charset=utf-8", "UTF8_STRING"]);
        let published = expanded_formats(&formats);
        for alias in TEXT_ALIASES {
            assert_eq!(published[alias], data);
        }
        assert_eq!(published["text/x-moz-url-priv"], b"internal");
        let echo = published
            .iter()
            .map(|(m, b)| (m.to_string(), b.to_vec()))
            .collect();
        assert_eq!(
            SessionEvent::Changed(echo).action(&formats, false),
            Action::Keep
        );
    }

    #[test]
    fn binary_and_rich_formats_are_not_relabelled_plain_text() {
        let formats = vec![
            ("image/png".into(), vec![0, 255, 0, 1]),
            ("text/html".into(), b"<i>example</i>".to_vec()),
            ("text/x-moz-url-priv".into(), b"metadata".to_vec()),
        ];
        let published = expanded_formats(&formats);
        assert_eq!(published.len(), formats.len());
        assert_eq!(published["image/png"], [0, 255, 0, 1]);
        assert!(!published.contains_key("text/plain"));
    }

    #[test]
    fn stalled_and_oversize_transfers_do_not_block_the_next_copy() {
        use std::os::unix::net::UnixStream;
        let (reader, mut writer) = UnixStream::pair().unwrap();
        writer.write_all(b"partial").unwrap();
        assert!(read_transfer(reader, 20, Instant::now() + Duration::from_millis(30)).is_none());
        for limit in [3, 4] {
            let (reader, mut writer) = UnixStream::pair().unwrap();
            writer.write_all(b"copy").unwrap();
            drop(writer);
            let result = read_transfer(reader, limit, Instant::now() + Duration::from_secs(1));
            assert_eq!(result, (limit == 4).then(|| b"copy".to_vec()));
        }
    }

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
                "text/plain;charset=utf-8".to_string(),
                "UTF8_STRING".to_string(),
                "text/plain".to_string(),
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
        assert!(formats_equivalent(
            &from_set_current,
            &from_wayland_reordered
        ));

        let modified = vec![("text/plain;charset=utf-8".to_string(), b"other".to_vec())];
        assert!(!formats_equivalent(&from_set_current, &modified));
    }
}
