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
    next_id: AtomicU32,
    dnd: AtomicBool,
    history: Mutex<HistoryStore>,
    sink: Arc<dyn NotificationSink>,
}

impl SharedState {
    pub fn new(sink: Arc<dyn NotificationSink>) -> Self {
        Self {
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

fn extract_urgency(hints: &HashMap<String, OwnedValue>) -> u8 {
    hints
        .get("urgency")
        .and_then(|v| u8::try_from(v).ok())
        .unwrap_or(1)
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
        let id = if replaces_id != 0 {
            replaces_id
        } else {
            self.state.next_id.fetch_add(1, Ordering::Relaxed)
        };
        let urgency = extract_urgency(&hints);
        let record = NotificationRecord::new(id, app_name, summary, body, urgency);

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
            let conn = conn.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(timeout_ms as u64)).await;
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

    async fn clear_history(&self) {
        let mut store = self.state.history.lock().await;
        store.clear();
    }

    async fn set_dnd(&self, enabled: bool) {
        self.state.dnd.store(enabled, Ordering::Relaxed);
    }

    async fn get_dnd(&self) -> bool {
        self.state.dnd.load(Ordering::Relaxed)
    }
}
