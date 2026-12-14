use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use tokio::sync::Mutex;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::OwnedValue;
use zbus::{Connection, interface};

use crate::sink::NotificationSink;
use crate::store::{HistoryStore, NotificationRecord};

const DEFAULT_TIMEOUT_MS: i32 = 5000;
const CLOSE_REASON_EXPIRED: u32 = 1;
const CLOSE_REASON_CLOSED: u32 = 3;

pub struct SharedState {
    active: Mutex<HashMap<u32, Arc<()>>>,
    next_id: AtomicU32,
    dnd: AtomicBool,
    history: Mutex<HistoryStore>,
    sink: Arc<dyn NotificationSink>,
}

impl SharedState {
    pub fn new(sink: Arc<dyn NotificationSink>) -> Self {
        Self {
            active: Mutex::default(),
            next_id: AtomicU32::new(1),
            dnd: AtomicBool::new(false),
            history: Mutex::new(HistoryStore::new()),
            sink,
        }
    }
}

pub struct NotificationsService {
    state: Arc<SharedState>,
}

impl NotificationsService {
    pub fn new(state: Arc<SharedState>) -> Self {
        Self { state }
    }
}

fn expire_current(active: &mut HashMap<u32, Arc<()>>, id: u32, token: &Arc<()>) -> bool {
    if active.get(&id).is_some_and(|t| Arc::ptr_eq(t, token)) {
        active.remove(&id);
        return true;
    }
    false
}

#[test]
fn only_current_timer_can_close_once() {
    let old = Arc::new(());
    let new = Arc::new(());
    let mut active = HashMap::from([(1, new.clone())]);
    assert!(!expire_current(&mut active, 1, &old));
    assert!(expire_current(&mut active, 1, &new));
    assert!(!expire_current(&mut active, 1, &new));
}

fn extract_urgency(hints: &HashMap<String, OwnedValue>) -> u8 {
    hints
        .get("urgency")
        .and_then(|v| u8::try_from(v).ok())
        .unwrap_or(1)
}

fn extract_desktop_entry(hints: &HashMap<String, OwnedValue>) -> String {
    hints
        .get("desktop-entry")
        .and_then(|value| <&str>::try_from(value).ok())
        .unwrap_or_default()
        .trim()
        .to_owned()
}

#[test]
fn desktop_entry_accepts_only_string_hints() {
    let mut hints = HashMap::new();
    assert!(extract_desktop_entry(&hints).is_empty());
    hints.insert("desktop-entry".into(), OwnedValue::from(1u8));
    assert!(extract_desktop_entry(&hints).is_empty());
    hints.insert(
        "desktop-entry".into(),
        OwnedValue::from(zbus::zvariant::Str::from("org.example.Mail")),
    );
    assert_eq!(extract_desktop_entry(&hints), "org.example.Mail");
}

#[interface(name = "org.freedesktop.Notifications")]
impl NotificationsService {
    async fn get_capabilities(&self) -> Vec<String> {
        vec!["body".to_string(), "persistence".to_string()]
    }

    async fn get_server_information(&self) -> (String, String, String, String) {
        (
            "neuzot-notify".to_string(),
            "Neuzot 0S".to_string(),
            env!("CARGO_PKG_VERSION").to_string(),
            "1.2".to_string(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &self,
        #[zbus(connection)] conn: &Connection,
        app_name: String,
        replaces_id: u32,
        _app_icon: String,
        summary: String,
        body: String,
        _actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
    ) -> u32 {
        let token = Arc::new(());
        let mut active = self.state.active.lock().await;
        let id = if active.contains_key(&replaces_id) {
            replaces_id
        } else {
            self.state.next_id.fetch_add(1, Ordering::Relaxed)
        };
        active.insert(id, token.clone());
        drop(active);
        let urgency = extract_urgency(&hints);
        let mut record = NotificationRecord::new(id, app_name, summary, body, urgency);
        record.desktop_entry = extract_desktop_entry(&hints);

        {
            let mut store = self.state.history.lock().await;
            store.push(record.clone());
        }

        if !self.state.dnd.load(Ordering::Relaxed) || urgency >= 2 {
            self.state.sink.show(&record).await;
        }

        let timeout_ms = if expire_timeout < 0 {
            DEFAULT_TIMEOUT_MS
        } else {
            expire_timeout
        };
        if timeout_ms > 0 {
            let state = self.state.clone();
            let conn = conn.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(timeout_ms as u64)).await;
                let mut active = state.active.lock().await;
                if !expire_current(&mut active, id, &token) {
                    return;
                }
                drop(active);
                if let Ok(iface) = conn
                    .object_server()
                    .interface::<_, NotificationsService>("/org/freedesktop/Notifications")
                    .await
                {
                    let _ = NotificationsService::notification_closed(
                        iface.signal_emitter(),
                        id,
                        CLOSE_REASON_EXPIRED,
                    )
                    .await;
                }
            });
        }

        id
    }

    async fn close_notification(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        id: u32,
    ) {
        if self.state.active.lock().await.remove(&id).is_none() {
            return;
        }
        let _ = Self::notification_closed(&emitter, id, CLOSE_REASON_CLOSED).await;
    }

    #[zbus(signal)]
    async fn notification_closed(
        emitter: &SignalEmitter<'_>,
        id: u32,
        reason: u32,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn action_invoked(
        emitter: &SignalEmitter<'_>,
        id: u32,
        action_key: &str,
    ) -> zbus::Result<()>;
}

/// Neuzot 0S control interface for notification center UI and CLI.
pub struct NeuzotNotifyControl {
    state: Arc<SharedState>,
}

impl NeuzotNotifyControl {
    pub fn new(state: Arc<SharedState>) -> Self {
        Self { state }
    }
}

#[interface(name = "org.neuzot.Notifications")]
impl NeuzotNotifyControl {
    async fn list_history(&self, limit: u32) -> String {
        let store = self.state.history.lock().await;
        let items = store.recent(limit as usize);
        serde_json::to_string(&items).unwrap_or_else(|_| "[]".to_string())
    }

    async fn clear_history(&self) -> zbus::fdo::Result<()> {
        let mut store = self.state.history.lock().await;
        store.clear().map_err(|e| zbus::fdo::Error::Failed(e.to_string()))
    }

    async fn set_dnd(&self, enabled: bool) {
        self.state.dnd.store(enabled, Ordering::Relaxed);
    }

    async fn get_dnd(&self) -> bool {
        self.state.dnd.load(Ordering::Relaxed)
    }
}
