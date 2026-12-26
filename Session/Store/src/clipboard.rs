use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::OwnedFd as StdOwnedFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex as AsyncMutex;
use zbus::{fdo, interface, message::Header, object_server::SignalEmitter, zvariant::OwnedFd};

const MAX_FORMATS: usize = 32;
const MAX_FORMAT_BYTES: u64 = 64 * 1024 * 1024;
const MAX_SELECTION_BYTES: u64 = 128 * 1024 * 1024;
const MAX_HISTORY_BYTES: u64 = 512 * 1024 * 1024;
const MAX_HISTORY_ITEMS: usize = 100;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredFormat {
    mime_type: String,
    size_bytes: u64,
    file_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredEntry {
    id: u64,
    preview: String,
    pinned: bool,
    copied_at: i64,
    formats: Vec<StoredFormat>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct DiskState {
    revision: u64,
    next_id: u64,
    origin_session_id: String,
    current: Option<StoredEntry>,
    history: Vec<StoredEntry>,
}

type HistoryItem = (u64, String, bool, i64, Vec<(String, u64)>);

#[derive(Clone)]
pub struct ClipboardVault {
    root: PathBuf,
    state: DiskState,
}

impl ClipboardVault {
    pub fn open_default() -> Result<Self, String> {
        let state_home = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
            })
            .unwrap_or_else(std::env::temp_dir);
        let root = state_home.join("neuzot/clipboard");
        Self::open(root)
    }

    fn open(root: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(root.join("payloads")).map_err(|e| e.to_string())?;
        let state_path = root.join("state.json");
        let state = match fs::read(&state_path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| format!("Invalid clipboard state: {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if fs::read_dir(root.join("payloads"))
                    .map_err(|e| e.to_string())?
                    .next()
                    .is_some()
                {
                    return Err("Clipboard metadata missing, preserving payloads".into());
                }
                let vault = Self {
                    root,
                    state: DiskState::default(),
                };
                vault.save()?;
                return Ok(vault);
            }
            Err(e) => return Err(e.to_string()),
        };
        let vault = Self { root, state };
        vault.remove_orphan_payloads();
        Ok(vault)
    }

    fn save(&self) -> Result<(), String> {
        let path = self.root.join("state.json");
        let temp = self.root.join("state.json.tmp");
        let bytes = serde_json::to_vec(&self.state).map_err(|e| e.to_string())?;
        fs::write(&temp, bytes).map_err(|e| e.to_string())?;
        fs::rename(temp, path).map_err(|e| e.to_string())
    }

    fn payload_path(&self, format: &StoredFormat) -> PathBuf {
        self.root.join("payloads").join(&format.file_name)
    }

    pub fn current_metadata(&self) -> (u64, String, Vec<(String, u64)>) {
        let formats = self.state.current.as_ref().map_or_else(Vec::new, |entry| {
            entry
                .formats
                .iter()
                .map(|f| (f.mime_type.clone(), f.size_bytes))
                .collect()
        });
        (
            self.state.revision,
            self.state.origin_session_id.clone(),
            formats,
        )
    }

    pub fn current_payload(&self, revision: u64, mime: &str) -> Result<Vec<u8>, String> {
        if self.state.revision != revision {
            return Err("StaleRevision".into());
        }
        let entry = self.state.current.as_ref().ok_or("NotFound")?;
        let format = entry
            .formats
            .iter()
            .find(|f| f.mime_type == mime)
            .ok_or("NotFound")?;
        fs::read(self.payload_path(format)).map_err(|e| e.to_string())
    }

    pub fn history(&self, limit: u32) -> Vec<HistoryItem> {
        self.state
            .history
            .iter()
            .take(limit.min(MAX_HISTORY_ITEMS as u32) as usize)
            .map(|entry| {
                (
                    entry.id,
                    entry.preview.clone(),
                    entry.pinned,
                    entry.copied_at,
                    entry
                        .formats
                        .iter()
                        .map(|f| (f.mime_type.clone(), f.size_bytes))
                        .collect(),
                )
            })
            .collect()
    }

    pub fn history_payload(&self, id: u64, mime: &str) -> Result<Vec<u8>, String> {
        let entry = self
            .state
            .history
            .iter()
            .find(|entry| entry.id == id)
            .ok_or("NotFound")?;
        let format = entry
            .formats
            .iter()
            .find(|f| f.mime_type == mime)
            .ok_or("NotFound")?;
        fs::read(self.payload_path(format)).map_err(|e| e.to_string())
    }

    pub fn set_current(
        &mut self,
        origin: &str,
        formats: Vec<(String, Vec<u8>)>,
    ) -> Result<u64, String> {
        let mut staged = self.clone();
        let result = staged.apply_set_current(origin, formats)?;
        *self = staged;
        Ok(result)
    }

    // Compare and commit under the same vault lock, after reading every FD.
    // A slow transfer must never undo a newer selection or an explicit clear.
    fn commit_current(
        &mut self,
        origin: &str,
        expected: u64,
        formats: Vec<(String, Vec<u8>)>,
    ) -> Result<u64, String> {
        if expected != self.state.revision {
            return Err("StaleRevision".into());
        }
        self.set_current(origin, formats)
    }

    fn apply_set_current(
        &mut self,
        origin: &str,
        formats: Vec<(String, Vec<u8>)>,
    ) -> Result<u64, String> {
        validate_formats(&formats)?;
        // Reuse history bytes, but never conflate two independent copy
        // operations. Even selecting the same data invalidates older writers.
        if let Some(existing_index) = self
            .state
            .history
            .iter()
            .position(|entry| self.entry_matches(entry, &formats))
        {
            let mut entry = self.state.history.remove(existing_index);
            entry.copied_at = now_unix();
            self.state.current = Some(entry.clone());
            self.state.history.insert(0, entry);
            self.state.revision = self
                .state
                .revision
                .checked_add(1)
                .ok_or("RevisionExhausted")?;
            self.state.origin_session_id = origin.to_string();
            self.save()?;
            return Ok(self.state.revision);
        }

        let id = self.state.next_id.max(1);
        let now = now_unix();
        let mut stored_formats = Vec::with_capacity(formats.len());
        for (index, (mime, bytes)) in formats.iter().enumerate() {
            let file_name = format!("{id}-{index}.bin");
            let temp_path = self.root.join("payloads").join(format!("{file_name}.tmp"));
            let path = self.root.join("payloads").join(&file_name);
            fs::write(&temp_path, bytes).map_err(|e| e.to_string())?;
            if let Err(err) = fs::rename(&temp_path, &path) {
                let _ = fs::remove_file(temp_path);
                return Err(err.to_string());
            }
            stored_formats.push(StoredFormat {
                mime_type: mime.clone(),
                size_bytes: bytes.len() as u64,
                file_name,
            });
        }

        let text = formats
            .iter()
            .find(|(mime, _)| mime.starts_with("text/plain"))
            .and_then(|(_, bytes)| String::from_utf8(bytes.clone()).ok())
            .unwrap_or_default();
        let preview = if !text.trim().is_empty() {
            text.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join(" ↵ ")
                .chars()
                .take(80)
                .collect()
        } else {
            formats
                .first()
                .map(|(mime, _)| format!("Clipboard · {mime}"))
                .unwrap_or_else(|| "Clipboard".into())
        };
        let entry = StoredEntry {
            id,
            preview,
            pinned: false,
            copied_at: now,
            formats: stored_formats,
        };
        self.state.next_id = id.saturating_add(1);
        self.state.revision = self
            .state
            .revision
            .checked_add(1)
            .ok_or("RevisionExhausted")?;
        self.state.origin_session_id = origin.to_string();
        self.state.current = Some(entry.clone());
        self.state.history.insert(0, entry);
        self.enforce_history_limit();
        self.save()?;
        self.remove_orphan_payloads();
        Ok(self.state.revision)
    }

    pub fn clear_current(&mut self, origin: &str) -> Result<u64, String> {
        let mut staged = self.clone();
        let result = staged.apply_clear_current(origin)?;
        *self = staged;
        Ok(result)
    }

    fn apply_clear_current(&mut self, origin: &str) -> Result<u64, String> {
        self.state.current = None;
        self.state.origin_session_id = origin.to_string();
        self.state.revision = self
            .state
            .revision
            .checked_add(1)
            .ok_or("RevisionExhausted")?;
        self.save()?;
        self.remove_orphan_payloads();
        Ok(self.state.revision)
    }

    pub fn restore(&mut self, id: u64) -> Result<u64, String> {
        let mut staged = self.clone();
        let result = staged.apply_restore(id)?;
        *self = staged;
        Ok(result)
    }

    fn apply_restore(&mut self, id: u64) -> Result<u64, String> {
        let entry = self
            .state
            .history
            .iter()
            .find(|entry| entry.id == id)
            .cloned()
            .ok_or("NotFound")?;
        if entry.formats.iter().all(|format| format.size_bytes == 0) {
            return Err("InvalidFormat".into());
        }
        self.state.current = Some(entry);
        self.state.origin_session_id.clear();
        self.state.revision = self
            .state
            .revision
            .checked_add(1)
            .ok_or("RevisionExhausted")?;
        self.save()?;
        Ok(self.state.revision)
    }

    pub fn delete_history(&mut self, id: u64) -> Result<bool, String> {
        let mut staged = self.clone();
        let result = staged.apply_delete_history(id)?;
        *self = staged;
        Ok(result)
    }

    fn apply_delete_history(&mut self, id: u64) -> Result<bool, String> {
        let before = self.state.history.len();
        self.state.history.retain(|entry| entry.id != id);
        if before != self.state.history.len() {
            self.save()?;
            self.remove_orphan_payloads();
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn set_pinned(&mut self, id: u64, pinned: bool) -> Result<bool, String> {
        let mut staged = self.clone();
        let result = staged.apply_set_pinned(id, pinned)?;
        *self = staged;
        Ok(result)
    }

    fn apply_set_pinned(&mut self, id: u64, pinned: bool) -> Result<bool, String> {
        let Some(entry) = self.state.history.iter_mut().find(|entry| entry.id == id) else {
            return Ok(false);
        };
        entry.pinned = pinned;
        self.save()?;
        Ok(pinned)
    }

    fn entry_matches(&self, entry: &StoredEntry, formats: &[(String, Vec<u8>)]) -> bool {
        if entry.formats.len() != formats.len() {
            return false;
        }
        entry.formats.iter().all(|format| {
            formats
                .iter()
                .find(|(mime, _)| mime == &format.mime_type)
                .is_some_and(|(_, bytes)| {
                    bytes.len() as u64 == format.size_bytes
                        && fs::read(self.payload_path(format)).is_ok_and(|stored| stored == *bytes)
                })
        })
    }

    fn enforce_history_limit(&mut self) {
        while self.state.history.len() > MAX_HISTORY_ITEMS
            || history_bytes(&self.state.history) > MAX_HISTORY_BYTES
        {
            let Some(index) = self.state.history.iter().rposition(|entry| !entry.pinned) else {
                break;
            };
            self.state.history.remove(index);
        }
    }

    fn remove_orphan_payloads(&self) {
        let mut live = HashSet::new();
        if let Some(current) = &self.state.current {
            live.insert(current.id);
        }
        live.extend(self.state.history.iter().map(|entry| entry.id));
        let dir = self.root.join("payloads");
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if let Some(id) = name.split('-').next().and_then(|s| s.parse::<u64>().ok())
                    && !live.contains(&id)
                {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }
}

fn history_bytes(entries: &[StoredEntry]) -> u64 {
    entries
        .iter()
        .flat_map(|entry| &entry.formats)
        .map(|format| format.size_bytes)
        .sum()
}

fn validate_formats(formats: &[(String, Vec<u8>)]) -> Result<(), String> {
    if formats.len() > MAX_FORMATS || formats.iter().all(|(_, bytes)| bytes.is_empty()) {
        return Err("InvalidFormat".into());
    }
    let mut total = 0u64;
    let mut seen = HashSet::new();
    for (mime, bytes) in formats {
        if mime.is_empty()
            || mime.len() > 255
            || !mime.bytes().all(|b| b.is_ascii_graphic())
            || !seen.insert(mime)
        {
            return Err("InvalidFormat".into());
        }
        let size = bytes.len() as u64;
        if size > MAX_FORMAT_BYTES {
            return Err("TooLarge".into());
        }
        total = total.checked_add(size).ok_or("TooLarge")?;
    }
    if total > MAX_SELECTION_BYTES {
        return Err("TooLarge".into());
    }
    Ok(())
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

struct Registration {
    caller: String,
    observed: AtomicU64,
}

pub struct ClipboardService {
    vault: AsyncMutex<ClipboardVault>,
    sessions: Mutex<HashMap<String, Arc<Registration>>>,
    next_session: AtomicU64,
}

impl ClipboardService {
    pub fn new(vault: ClipboardVault) -> Self {
        Self {
            vault: AsyncMutex::new(vault),
            sessions: Mutex::new(HashMap::new()),
            next_session: AtomicU64::new(1),
        }
    }

    async fn register(&self, header: &Header<'_>) -> fdo::Result<(String, u64)> {
        let caller = header
            .sender()
            .ok_or_else(|| fdo::Error::Failed("InvalidSession".into()))?;
        let epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let id = format!(
            "{epoch:x}-{:x}",
            self.next_session.fetch_add(1, Ordering::Relaxed)
        );
        // Serialize registration and its baseline with every commit. Keep
        // the vault -> sessions lock order used by update_session.
        let vault = self.vault.lock().await;
        let observed = vault.state.revision;
        let registration = Registration {
            caller: caller.as_str().to_owned(),
            observed: AtomicU64::new(observed),
        };
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.clone(), Arc::new(registration));
        Ok((id, observed))
    }

    fn check_session(&self, id: &str, header: &Header<'_>) -> fdo::Result<Arc<Registration>> {
        // The origin is visible in change events. It is not a bearer secret.
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions
            .get(id)
            .filter(|s| {
                header
                    .sender()
                    .is_some_and(|caller| s.caller == caller.as_str())
            })
            .cloned()
            .ok_or_else(|| fdo::Error::Failed("InvalidSession".into()))
    }

    fn read_complete(formats: Vec<(String, u64, OwnedFd)>) -> fdo::Result<Vec<(String, Vec<u8>)>> {
        if formats.is_empty() || formats.len() > MAX_FORMATS {
            return Err(fdo::Error::Failed("InvalidFormat".into()));
        }
        let mut total = 0;
        let mut completed = Vec::with_capacity(formats.len());
        for (mime, size, fd) in formats {
            if size == 0 || size > MAX_FORMAT_BYTES || total + size > MAX_SELECTION_BYTES {
                return Err(fdo::Error::Failed("InvalidSize".into()));
            }
            // Commit accepts completed files, never a pending stream. No
            // caller can hold a commit open by keeping a pipe writer alive.
            let file = File::from(StdOwnedFd::from(fd));
            let meta = file
                .metadata()
                .map_err(|e| fdo::Error::Failed(e.to_string()))?;
            if !meta.is_file() || meta.len() != size {
                return Err(fdo::Error::Failed("IncompleteTransfer".into()));
            }
            let mut bytes = Vec::new();
            file.take(size + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| fdo::Error::Failed(e.to_string()))?;
            if bytes.len() as u64 != size {
                return Err(fdo::Error::Failed("IncompleteTransfer".into()));
            }
            total += size;
            completed.push((mime, bytes));
        }
        Ok(completed)
    }

    async fn read_fds(formats: Vec<(String, OwnedFd)>) -> fdo::Result<Vec<(String, Vec<u8>)>> {
        if formats.is_empty() || formats.len() > MAX_FORMATS {
            return Err(fdo::Error::Failed("InvalidFormat".into()));
        }
        let mut out = Vec::with_capacity(formats.len());
        let mut total = 0u64;
        for (mime, fd) in formats {
            let std_fd: StdOwnedFd = fd.into();
            let file = File::from(std_fd);
            let mut bytes = Vec::new();
            file.take(MAX_FORMAT_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| fdo::Error::Failed(e.to_string()))?;
            if bytes.len() as u64 > MAX_FORMAT_BYTES {
                return Err(fdo::Error::Failed("TooLarge".into()));
            }
            total = total.saturating_add(bytes.len() as u64);
            if total > MAX_SELECTION_BYTES {
                return Err(fdo::Error::Failed("TooLarge".into()));
            }
            out.push((mime, bytes));
        }
        Ok(out)
    }

    fn payload_fd(bytes: Vec<u8>) -> fdo::Result<OwnedFd> {
        static NEXT_FD_FILE: AtomicU64 = AtomicU64::new(1);
        let path = std::env::temp_dir().join(format!(
            "neuzot-clipboard-{}-{}",
            std::process::id(),
            NEXT_FD_FILE.fetch_add(1, Ordering::Relaxed)
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true).mode(0o600);
        let mut writer = options
            .open(&path)
            .map_err(|e| fdo::Error::Failed(e.to_string()))?;
        writer
            .write_all(&bytes)
            .map_err(|e| fdo::Error::Failed(e.to_string()))?;
        drop(writer);
        let reader = File::open(&path).map_err(|e| fdo::Error::Failed(e.to_string()))?;
        let _ = fs::remove_file(path);
        let owned: StdOwnedFd = reader.into();
        Ok(owned.into())
    }

    async fn update(
        &self,
        emitter: &SignalEmitter<'_>,
        change: impl FnOnce(&mut ClipboardVault) -> fdo::Result<u64>,
    ) -> fdo::Result<u64> {
        // The revision, origin and formats must describe the same successful
        // transaction, even when another client writes before signal delivery.
        let (revision, origin, formats) = {
            let mut vault = self.vault.lock().await;
            change(&mut vault)?;
            vault.current_metadata()
        };
        Self::current_changed(emitter, revision, origin, formats)
            .await
            .map_err(|e| fdo::Error::Failed(e.to_string()))?;
        Ok(revision)
    }

    async fn update_session(
        &self,
        emitter: &SignalEmitter<'_>,
        header: &Header<'_>,
        id: &str,
        expected: u64,
        formats: Option<Vec<(String, Vec<u8>)>>,
    ) -> fdo::Result<u64> {
        self.update(emitter, |vault| {
            let registration = self.check_session(id, header)?;
            let rev = match formats {
                Some(formats) => vault.commit_current(id, expected, formats),
                None if expected == vault.state.revision => vault.clear_current(id),
                None => Err("StaleRevision".into()),
            }
            .map_err(fdo::Error::Failed)?;
            registration.observed.store(rev, Ordering::Release);
            Ok(rev)
        })
        .await
    }
}

#[interface(name = "org.neuzot.Clipboard")]
impl ClipboardService {
    async fn get_current(&self) -> (u64, Vec<(String, u64)>) {
        let (revision, _, formats) = self.vault.lock().await.current_metadata();
        (revision, formats)
    }

    async fn read_current(&self, revision: u64, mime_type: &str) -> fdo::Result<OwnedFd> {
        let bytes = self
            .vault
            .lock()
            .await
            .current_payload(revision, mime_type)
            .map_err(fdo::Error::Failed)?;
        Self::payload_fd(bytes)
    }

    async fn set_current(
        &self,
        formats: Vec<(String, OwnedFd)>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<u64> {
        let formats = Self::read_fds(formats).await?;
        self.update(&emitter, |vault| {
            vault.set_current("", formats).map_err(fdo::Error::Failed)
        })
        .await
    }

    async fn clear_current(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<u64> {
        self.update(&emitter, |vault| {
            vault.clear_current("").map_err(fdo::Error::Failed)
        })
        .await
    }

    async fn register_session(&self, #[zbus(header)] header: Header<'_>) -> fdo::Result<String> {
        self.register(&header).await.map(|(id, _)| id)
    }

    async fn register_session_with_revision(
        &self,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<(String, u64)> {
        self.register(&header).await
    }

    async fn unregister_session(
        &self,
        session_id: &str,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        self.check_session(session_id, &header)?;
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(session_id);
        Ok(())
    }

    async fn get_snapshot(
        &self,
        session_id: &str,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<(u64, String, Vec<(String, u64)>)> {
        let registration = self.check_session(session_id, &header)?;
        let vault = self.vault.lock().await;
        registration
            .observed
            .store(vault.state.revision, Ordering::Release);
        Ok(vault.current_metadata())
    }

    async fn commit_current(
        &self,
        session_id: &str,
        expected: u64,
        formats: Vec<(String, u64, OwnedFd)>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<u64> {
        self.check_session(session_id, &header)?;
        let formats = Self::read_complete(formats)?;
        self.update_session(&emitter, &header, session_id, expected, Some(formats))
            .await
    }

    async fn import_current(
        &self,
        session_id: &str,
        formats: Vec<(String, OwnedFd)>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<u64> {
        // Existing clients without an explicit base can only write against
        // the revision they registered, observed, or committed themselves.
        let expected = self
            .check_session(session_id, &header)?
            .observed
            .load(Ordering::Acquire);
        let formats = Self::read_fds(formats).await?;
        self.update_session(&emitter, &header, session_id, expected, Some(formats))
            .await
    }

    async fn clear_from_session(
        &self,
        session_id: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<u64> {
        let expected = self
            .check_session(session_id, &header)?
            .observed
            .load(Ordering::Acquire);
        self.update_session(&emitter, &header, session_id, expected, None)
            .await
    }

    async fn list_history(&self, limit: u32) -> Vec<HistoryItem> {
        self.vault.lock().await.history(limit)
    }

    async fn read_history_format(&self, id: u64, mime_type: &str) -> fdo::Result<OwnedFd> {
        let bytes = self
            .vault
            .lock()
            .await
            .history_payload(id, mime_type)
            .map_err(fdo::Error::Failed)?;
        Self::payload_fd(bytes)
    }

    async fn restore_history(
        &self,
        id: u64,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<u64> {
        self.update(&emitter, |vault| {
            vault.restore(id).map_err(fdo::Error::Failed)
        })
        .await
    }

    async fn delete_history(&self, id: u64) -> fdo::Result<bool> {
        self.vault
            .lock()
            .await
            .delete_history(id)
            .map_err(fdo::Error::Failed)
    }

    async fn set_history_pinned(&self, id: u64, pinned: bool) -> fdo::Result<bool> {
        self.vault
            .lock()
            .await
            .set_pinned(id, pinned)
            .map_err(fdo::Error::Failed)
    }

    #[zbus(signal)]
    async fn current_changed(
        emitter: &SignalEmitter<'_>,
        revision: u64,
        origin_session_id: String,
        formats: Vec<(String, u64)>,
    ) -> zbus::Result<()>;
}

#[cfg(test)]
mod vault_tests {
    use super::*;
    #[test]
    fn commits_are_conditional_and_explicit_clear_wins_over_late_data() {
        let dir =
            std::env::temp_dir().join(format!("nz-commit-{}-{}", std::process::id(), now_unix()));
        let mut vault = ClipboardVault::open(dir.clone()).unwrap();
        let item = |s: &str| vec![("text/plain".into(), s.as_bytes().to_vec())];
        assert_eq!(vault.commit_current("A", 0, item("one")).unwrap(), 1);
        assert_eq!(vault.commit_current("B", 1, item("two")).unwrap(), 2);
        assert_eq!(
            vault.commit_current("A", 1, item("late")).unwrap_err(),
            "StaleRevision"
        );
        assert_eq!(
            vault.commit_current("A", 2, item("")).unwrap_err(),
            "InvalidFormat"
        );
        assert_eq!(
            vault.current_metadata(),
            (2, "B".into(), vec![("text/plain".into(), 3)])
        );
        assert_eq!(vault.current_payload(2, "text/plain").unwrap(), b"two");
        assert_eq!(vault.clear_current("").unwrap(), 3);
        assert_eq!(
            vault.commit_current("B", 2, item("late")).unwrap_err(),
            "StaleRevision"
        );
        let disk = ClipboardVault::open(dir.clone()).unwrap();
        assert_eq!(disk.current_metadata(), (3, String::new(), vec![]));
        assert_eq!(disk.history(10).len(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn identical_bytes_are_a_new_generation_but_share_one_history_entry() {
        let dir = std::env::temp_dir().join(format!(
            "nz-identical-{}-{}",
            std::process::id(),
            now_unix()
        ));
        let mut vault = ClipboardVault::open(dir.clone()).unwrap();
        let copy = || vec![("text/plain".to_string(), b"same".to_vec())];
        assert_eq!(vault.set_current("first", copy()).unwrap(), 1);
        assert_eq!(vault.set_current("second", copy()).unwrap(), 2);
        assert_eq!(vault.history(10).len(), 1);
        assert_eq!(vault.current_metadata().1, "second");
        assert_eq!(
            vault.commit_current("old", 1, copy()).unwrap_err(),
            "StaleRevision"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_incomplete_format_invalidates_the_whole_commit() {
        let text = || {
            (
                "text/plain".into(),
                4,
                ClipboardService::payload_fd(b"text".to_vec()).unwrap(),
            )
        };
        assert_eq!(
            ClipboardService::read_complete(vec![text()]).unwrap()[0].1,
            b"text"
        );
        for size in [0, 2, 4] {
            let invalid = (
                "image/png".into(),
                size,
                ClipboardService::payload_fd(vec![1, 2, 3]).unwrap(),
            );
            assert!(ClipboardService::read_complete(vec![text(), invalid]).is_err());
        }
        let (reader, _writer) = std::io::pipe().unwrap();
        let pipe = ("text/plain".into(), 1, StdOwnedFd::from(reader).into());
        assert!(ClipboardService::read_complete(vec![pipe]).is_err());
    }

    #[test]
    fn preserve_payloads_and_rollback_failed_save() {
        let dir =
            std::env::temp_dir().join(format!("nz-vault-{}-{}", std::process::id(), now_unix()));
        fs::create_dir(&dir).unwrap();
        let mut v = ClipboardVault::open(dir.clone()).unwrap();
        v.set_current("test", vec![("text/plain".into(), b"data".to_vec())])
            .unwrap();
        let id = v.state.history[0].id;
        assert!(v.set_pinned(id, true).unwrap());
        assert!(!v.set_pinned(id, false).unwrap());
        fs::create_dir(dir.join("state.json.tmp")).unwrap();
        let before = v.state.revision;
        assert!(v.clear_current("test").is_err());
        assert_eq!(v.state.revision, before);
        assert!(v.state.current.is_some());
        let file = v.payload_path(&v.state.history[0].formats[0]);
        fs::write(dir.join("state.json"), "{").unwrap();
        assert!(ClipboardVault::open(dir.clone()).is_err());
        fs::remove_file(dir.join("state.json")).unwrap();
        assert!(ClipboardVault::open(dir.clone()).is_err());
        assert_eq!(fs::read(file).unwrap(), b"data");
        fs::remove_dir_all(dir).unwrap();
    }
}
