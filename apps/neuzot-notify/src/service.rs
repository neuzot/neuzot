use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::{Mutex, watch};
use tokio::task::AbortHandle;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::OwnedValue;
use zbus::{Connection, interface};

use crate::sink::{Content, Frame, Notification, format_toast_line};
use crate::store::{HistoryStore, NotificationRecord};

const DEFAULT_TIMEOUT_MS: i32 = 5000;
const CLOSE_REASON_EXPIRED: u32 = 1;
const CLOSE_REASON_CLOSED: u32 = 3;

#[derive(Default)]
struct Active {
    token: Arc<()>,
    timer: Option<AbortHandle>,
    critical: bool,
}

pub struct SharedState {
    active: Mutex<HashMap<u32, Active>>,
    next_id: AtomicU32,
    dnd: AtomicBool,
    blocked_kde_apps: String,
    history: Mutex<HistoryStore>,
    sink: watch::Sender<Notification>,
}

impl SharedState {
    pub fn new(sink: watch::Sender<Notification>) -> Self {
        Self {
            active: Mutex::default(),
            next_id: AtomicU32::new(1),
            dnd: AtomicBool::new(false),
            blocked_kde_apps: std::env::var("NEUZOT_KDECONNECT_BLOCKED_APPS").unwrap_or_default(),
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

fn hide(sink: &watch::Sender<Notification>, id: u32) {
    sink.send_if_modified(|current| {
        if current.as_ref().is_some_and(|(shown, _)| *shown == id) {
            *current = None;
            return true;
        }
        false
    });
}

fn publish(
    sink: &watch::Sender<Notification>,
    record: &NotificationRecord,
    dnd: bool,
    until: Instant,
) {
    if dnd && record.urgency < 2 {
        // A suppressed replacement also invalidates the previous banner with this ID.
        hide(sink, record.id);
        return;
    }
    let text = format_toast_line(record, neuzot_ui::UiLanguage::current());
    // An existing notify-send caller and the selection watcher can both send ✓.
    let content = if text == "✓" {
        Content::Copy
    } else {
        Content::Notification(text)
    };
    sink.send_replace(Some((record.id, Frame { content, until })));
}

fn cancel(active: Option<Active>) {
    if let Some(timer) = active.and_then(|entry| entry.timer) {
        timer.abort();
    }
}

fn expire_current(active: &mut HashMap<u32, Active>, id: u32, token: &Arc<()>) -> bool {
    if active
        .get(&id)
        .is_some_and(|t| Arc::ptr_eq(&t.token, token))
    {
        active.remove(&id);
        return true;
    }
    false
}

#[test]
fn dnd_suppresses_normal_banners_and_invalidates_replaced_critical_ones() {
    let (tx, rx) = watch::channel(None);
    let until = Instant::now() + Duration::from_secs(5);
    let mut record = NotificationRecord::new(1, "Mail".into(), "New".into(), "".into(), 1);
    publish(&tx, &record, true, until);
    assert!(rx.borrow().is_none());
    record.urgency = 2;
    publish(&tx, &record, true, until);
    assert_eq!(
        *rx.borrow(),
        Some((
            1,
            Frame {
                content: Content::Notification("[!] New".into()),
                until
            }
        ))
    );
    record.urgency = 1;
    publish(&tx, &record, true, until);
    assert!(rx.borrow().is_none());
    record.summary = "✓".into();
    publish(&tx, &record, false, until);
    assert_eq!(
        *rx.borrow(),
        Some((
            1,
            Frame {
                content: Content::Copy,
                until
            }
        ))
    );
}

#[test]
fn closing_an_older_notification_preserves_the_latest_frame() {
    let frame = Frame {
        content: Content::Notification("latest".into()),
        until: Instant::now(),
    };
    let (tx, rx) = watch::channel(Some((2, frame.clone())));
    hide(&tx, 1);
    assert_eq!(*rx.borrow(), Some((2, frame)));
    hide(&tx, 2);
    assert!(rx.borrow().is_none());
}

#[tokio::test]
async fn replacing_an_entry_aborts_its_sleeping_timer() {
    let timer = tokio::spawn(std::future::pending::<()>());
    cancel(Some(Active {
        timer: Some(timer.abort_handle()),
        ..Active::default()
    }));
    assert!(timer.await.unwrap_err().is_cancelled());
}

#[test]
fn only_current_timer_can_close_once() {
    let old = Arc::new(());
    let entry = Active::default();
    let new = entry.token.clone();
    let mut active = HashMap::from([(1, entry)]);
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

fn blocked_kde_app(
    blocked: &str,
    desktop_entry: &str,
    summary: &str,
    hints: &HashMap<String, OwnedValue>,
) -> bool {
    if desktop_entry != "org.kde.kdeconnect.daemon" {
        return false;
    }
    // KDE Connect uses the phone app as the summary on servers without
    // x-kde-display-appname support. Never search message text.
    let name = hints
        .get("x-kde-display-appname")
        .and_then(|value| <&str>::try_from(value).ok())
        .unwrap_or(summary)
        .trim();
    !name.is_empty()
        && blocked
            .split(',')
            .any(|app| app.trim().eq_ignore_ascii_case(name))
}

#[test]
fn kde_filter_matches_only_the_mirrored_app() {
    let mut hints = HashMap::new();
    let blocked = "카카오톡, KakaoTalk";
    let kde = "org.kde.kdeconnect.daemon";
    assert!(blocked_kde_app(blocked, kde, "카카오톡", &hints));
    assert!(blocked_kde_app(blocked, kde, "KakaoTalk", &hints));
    assert!(!blocked_kde_app("", kde, "카카오톡", &hints));
    assert!(!blocked_kde_app(blocked, kde, "카카오페이", &hints));
    assert!(!blocked_kde_app(blocked, "local", "카카오톡", &hints));
    hints.insert(
        "x-kde-display-appname".into(),
        OwnedValue::from(zbus::zvariant::Str::from("Mail")),
    );
    assert!(!blocked_kde_app(blocked, kde, "카카오톡", &hints));
    hints.insert(
        "x-kde-display-appname".into(),
        OwnedValue::from(zbus::zvariant::Str::from("카카오톡")),
    );
    assert!(blocked_kde_app(blocked, kde, "sender", &hints));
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
        let mut history = self.state.history.lock().await;
        let mut active = self.state.active.lock().await;
        let id = if active.contains_key(&replaces_id) {
            replaces_id
        } else {
            self.state.next_id.fetch_add(1, Ordering::Relaxed)
        };
        cancel(active.remove(&id));
        let desktop_entry = extract_desktop_entry(&hints);
        if blocked_kde_app(
            &self.state.blocked_kde_apps,
            &desktop_entry,
            &summary,
            &hints,
        ) {
            hide(&self.state.sink, id);
            return id;
        }
        let urgency = extract_urgency(&hints);
        let mut entry = Active {
            critical: urgency >= 2,
            ..Active::default()
        };
        let mut record = NotificationRecord::new(id, app_name, summary, body, urgency);
        record.desktop_entry = desktop_entry;

        let timeout_ms = if expire_timeout < 0 {
            DEFAULT_TIMEOUT_MS
        } else {
            expire_timeout
        };
        let now = Instant::now();
        let until = now + Duration::from_millis(timeout_ms as u64);
        // A persistent record stays active after its transient banner disappears.
        let banner_until = if timeout_ms == 0 {
            now + Duration::from_millis(DEFAULT_TIMEOUT_MS as u64)
        } else {
            until
        };
        publish(
            &self.state.sink,
            &record,
            self.state.dnd.load(Ordering::Relaxed),
            banner_until,
        );
        if timeout_ms > 0 {
            let token = entry.token.clone();
            let state = self.state.clone();
            let conn = conn.clone();
            let timer = tokio::spawn(async move {
                tokio::time::sleep_until(until.into()).await;
                let mut active = state.active.lock().await;
                if !expire_current(&mut active, id, &token) {
                    return;
                }
                hide(&state.sink, id);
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
            entry.timer = Some(timer.abort_handle());
        }
        active.insert(id, entry);
        drop(active);
        history.push(record);
        id
    }

    async fn close_notification(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        id: u32,
    ) {
        let mut active = self.state.active.lock().await;
        let Some(entry) = active.remove(&id) else {
            return;
        };
        cancel(Some(entry));
        hide(&self.state.sink, id);
        drop(active);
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
        store
            .clear()
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))
    }

    async fn set_dnd(&self, enabled: bool) {
        // Serialize with Notify so a banner hidden behind an OSD cannot resurface after DND.
        let active = self.state.active.lock().await;
        self.state.dnd.store(enabled, Ordering::Relaxed);
        let shown = self.state.sink.borrow().as_ref().map(|(id, _)| *id);
        if enabled
            && let Some(id) = shown
            && active.get(&id).is_some_and(|entry| !entry.critical)
        {
            hide(&self.state.sink, id);
        }
    }

    async fn get_dnd(&self) -> bool {
        self.state.dnd.load(Ordering::Relaxed)
    }
}
