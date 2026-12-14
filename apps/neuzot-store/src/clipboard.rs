use std::collections::HashSet;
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
use zbus::{fdo, interface, object_server::SignalEmitter, zvariant::OwnedFd};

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

    fn apply_set_current(
        &mut self,
        origin: &str,
        formats: Vec<(String, Vec<u8>)>,
    ) -> Result<u64, String> {
        validate_formats(&formats)?;
        if let Some(current) = &self.state.current
            && self.entry_matches(current, &formats)
        {
            self.state.origin_session_id = origin.to_string();
            self.save()?;
            return Ok(self.state.revision);
        }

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
            self.state.revision = self.state.revision.saturating_add(1);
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
        self.state.revision = self.state.revision.saturating_add(1);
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
        self.state.revision = self.state.revision.saturating_add(1);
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
        self.state.current = Some(entry);
        self.state.origin_session_id.clear();
        self.state.revision = self.state.revision.saturating_add(1);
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
    if formats.is_empty() || formats.len() > MAX_FORMATS {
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

pub struct ClipboardService {
    vault: Arc<AsyncMutex<ClipboardVault>>,
    sessions: Arc<Mutex<HashSet<String>>>,
    next_session: AtomicU64,
}

impl ClipboardService {
    pub fn new(vault: Arc<AsyncMutex<ClipboardVault>>) -> Self {
        Self {
            vault,
            sessions: Arc::new(Mutex::new(HashSet::new())),
            next_session: AtomicU64::new(1),
        }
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

    async fn emit_changed(
        emitter: &SignalEmitter<'_>,
        vault: &AsyncMutex<ClipboardVault>,
    ) -> fdo::Result<()> {
        let (revision, origin, formats) = vault.lock().await.current_metadata();
        Self::current_changed(emitter, revision, origin, formats)
            .await
            .map_err(|e| fdo::Error::Failed(e.to_string()))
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
        let revision = self
            .vault
            .lock()
            .await
            .set_current("", formats)
            .map_err(fdo::Error::Failed)?;
        Self::emit_changed(&emitter, &self.vault).await?;
        Ok(revision)
    }

    async fn clear_current(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<u64> {
        let revision = self
            .vault
            .lock()
            .await
            .clear_current("")
            .map_err(fdo::Error::Failed)?;
        Self::emit_changed(&emitter, &self.vault).await?;
        Ok(revision)
    }

    async fn register_session(&self) -> String {
        let id = format!(
            "{}-{}",
            std::process::id(),
            self.next_session.fetch_add(1, Ordering::Relaxed)
        );
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.clone());
        id
    }

    async fn unregister_session(&self, session_id: &str) {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(session_id);
    }

    async fn import_current(
        &self,
        session_id: &str,
        formats: Vec<(String, OwnedFd)>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<u64> {
        if !self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(session_id)
        {
            return Err(fdo::Error::Failed("InvalidSession".into()));
        }
        let formats = Self::read_fds(formats).await?;
        let revision = self
            .vault
            .lock()
            .await
            .set_current(session_id, formats)
            .map_err(fdo::Error::Failed)?;
        Self::emit_changed(&emitter, &self.vault).await?;
        Ok(revision)
    }

    async fn clear_from_session(
        &self,
        session_id: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<u64> {
        if !self
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(session_id)
        {
            return Err(fdo::Error::Failed("InvalidSession".into()));
        }
        let revision = self
            .vault
            .lock()
            .await
            .clear_current(session_id)
            .map_err(fdo::Error::Failed)?;
        Self::emit_changed(&emitter, &self.vault).await?;
        Ok(revision)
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
        let revision = self
            .vault
            .lock()
            .await
            .restore(id)
            .map_err(fdo::Error::Failed)?;
        Self::emit_changed(&emitter, &self.vault).await?;
        Ok(revision)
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
