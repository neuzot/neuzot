//! Non-blocking D-Bus client for `org.neuzot.Store`.
//!
//! Runs blocking `zbus` calls on a dedicated worker thread so the Wayland
//! `calloop` event loop never stalls even if `neuzot-store` is busy or offline.

use std::sync::mpsc;
use std::thread;

use serde::Deserialize;
use smithay_client_toolkit::reexports::calloop::channel;

const STORE_BUS: &str = "org.neuzot.Store";
const STORE_PATH: &str = "/org/neuzot/Store";
const STORE_IFACE: &str = "org.neuzot.Store";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LocusSpace {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub intent: String,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LocusObject {
    pub id: i64,
    pub title: String,
    pub backing_path: String,
    #[serde(default)]
    pub mime_type: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub spaces: Vec<String>,
    #[serde(default)]
    pub last_used_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LocusFlow {
    #[serde(default)]
    pub id: i64,
    pub space_name: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub commands: Vec<String>,
    #[serde(default)]
    pub position: i64,
}

#[derive(Debug, Clone)]
pub enum StoreRequest {
    RefreshAll {
        scope_space: Option<String>,
    },
    Query {
        query: String,
        scope_space: Option<String>,
        limit: u32,
    },
    SetActiveSpace(String),
    CreateSpace {
        name: String,
        intent: String,
    },
    MirrorObject {
        object_id: i64,
        space: String,
    },
    TouchObject(i64),
    GarbageCollect,
}

#[derive(Debug, Clone)]
pub enum StoreEvent {
    Snapshot {
        online: bool,
        active_space: String,
        spaces: Vec<LocusSpace>,
        flows: Vec<LocusFlow>,
        objects: Vec<LocusObject>,
    },
    QueryResults {
        query: String,
        scope_space: Option<String>,
        objects: Vec<LocusObject>,
    },
    ActionFeedback {
        message: String,
        active_space: Option<String>,
        refresh: bool,
    },
}

pub struct StoreClientHandle {
    req_tx: mpsc::Sender<StoreRequest>,
}

impl StoreClientHandle {
    pub fn spawn(event_tx: channel::Sender<StoreEvent>) -> Self {
        let (req_tx, req_rx) = mpsc::channel::<StoreRequest>();
        thread::Builder::new()
            .name("neuzot-store-dbus".to_string())
            .spawn(move || worker_loop(req_rx, event_tx))
            .expect("failed to spawn neuzot-store D-Bus worker");
        Self { req_tx }
    }

    pub fn send(&self, req: StoreRequest) {
        let _ = self.req_tx.send(req);
    }
}

fn worker_loop(req_rx: mpsc::Receiver<StoreRequest>, event_tx: channel::Sender<StoreEvent>) {
    let mut conn: Option<zbus::blocking::Connection> = None;

    while let Ok(req) = req_rx.recv() {
        if conn.is_none() {
            conn = zbus::blocking::Connection::session().ok();
        }
        let Some(ref c) = conn else {
            if matches!(req, StoreRequest::RefreshAll { .. }) {
                let _ = event_tx.send(StoreEvent::Snapshot {
                    online: false,
                    active_space: "Inbox".to_string(),
                    spaces: Vec::new(),
                    flows: Vec::new(),
                    objects: Vec::new(),
                });
            }
            continue;
        };

        let proxy = match zbus::blocking::Proxy::new(c, STORE_BUS, STORE_PATH, STORE_IFACE) {
            Ok(p) => p,
            Err(_) => {
                conn = None;
                continue;
            }
        };

        let lang = crate::config::UiLanguage::current();
        match req {
            StoreRequest::RefreshAll { scope_space } => {
                let active_res = proxy.call::<_, _, String>("GetActiveSpace", &());
                let Ok(active_space) = active_res else {
                    let _ = event_tx.send(StoreEvent::Snapshot {
                        online: false,
                        active_space: "Inbox".to_string(),
                        spaces: Vec::new(),
                        flows: Vec::new(),
                        objects: Vec::new(),
                    });
                    continue;
                };

                let spaces: Vec<LocusSpace> = proxy
                    .call::<_, _, String>("ListSpaces", &())
                    .ok()
                    .and_then(|raw| serde_json::from_str(&raw).ok())
                    .unwrap_or_default();

                let flows: Vec<LocusFlow> = proxy
                    .call::<_, _, String>("ListFlows", &("",))
                    .ok()
                    .and_then(|raw| serde_json::from_str(&raw).ok())
                    .unwrap_or_default();

                let filter = scope_space.as_deref().unwrap_or(active_space.as_str());
                let objects: Vec<LocusObject> = proxy
                    .call::<_, _, String>("ListObjects", &(filter, 40u32))
                    .ok()
                    .and_then(|raw| serde_json::from_str(&raw).ok())
                    .unwrap_or_default();

                let _ = event_tx.send(StoreEvent::Snapshot {
                    online: true,
                    active_space,
                    spaces,
                    flows,
                    objects,
                });
            }
            StoreRequest::Query {
                query,
                scope_space,
                limit,
            } => {
                let trimmed = query.trim();
                let mut objects: Vec<LocusObject> = if trimmed.is_empty() {
                    let filter = scope_space.as_deref().unwrap_or("");
                    proxy
                        .call::<_, _, String>("ListObjects", &(filter, limit))
                        .ok()
                        .and_then(|raw| serde_json::from_str(&raw).ok())
                        .unwrap_or_default()
                } else {
                    proxy
                        .call::<_, _, String>("Search", &(trimmed, limit))
                        .ok()
                        .and_then(|raw| serde_json::from_str(&raw).ok())
                        .unwrap_or_default()
                };

                if let Some(ref sp) = scope_space
                    && !trimmed.is_empty()
                {
                    objects.retain(|o| o.spaces.iter().any(|s| s.eq_ignore_ascii_case(sp)));
                }

                let _ = event_tx.send(StoreEvent::QueryResults { query, scope_space, objects });
            }
            StoreRequest::SetActiveSpace(space) => {
                match proxy.call::<_, _, String>("SetActiveSpace", &(space.as_str(),)) {
                    Ok(new_active) => {
                        let _ = event_tx.send(StoreEvent::ActionFeedback {
                            message: format!("{} · {new_active}", lang.pick("공간 전환됨", "Space changed")),
                            active_space: Some(new_active),
                            refresh: true,
                        });
                    }
                    Err(e) => {
                        let _ = event_tx.send(StoreEvent::ActionFeedback {
                            message: format!("{} · {e}", lang.pick("공간 전환 실패", "Space switch failed")),
                            active_space: None,
                            refresh: false,
                        });
                    }
                }
            }
            StoreRequest::CreateSpace { name, intent } => {
                match proxy.call::<_, _, String>("CreateSpace", &(name.as_str(), intent.as_str())) {
                    Ok(_) => {
                        let _ = proxy.call::<_, _, String>("SetActiveSpace", &(name.as_str(),));
                        let _ = event_tx.send(StoreEvent::ActionFeedback {
                            message: format!("{} · {name}", lang.pick("공간 생성됨", "Space created")),
                            active_space: Some(name),
                            refresh: true,
                        });
                    }
                    Err(e) => {
                        let _ = event_tx.send(StoreEvent::ActionFeedback {
                            message: format!("{} · {e}", lang.pick("공간 생성 실패", "Create Space failed")),
                            active_space: None,
                            refresh: false,
                        });
                    }
                }
            }
            StoreRequest::MirrorObject { object_id, space } => {
                match proxy.call::<_, _, ()>("MirrorObject", &(object_id, space.as_str())) {
                    Ok(()) => {
                        let _ = event_tx.send(StoreEvent::ActionFeedback {
                            message: format!("{} · {space}", lang.pick("함께 표시할 공간", "Mirrored to")),
                            active_space: None,
                            refresh: true,
                        });
                    }
                    Err(e) => {
                        let _ = event_tx.send(StoreEvent::ActionFeedback {
                            message: format!("{} · {e}", lang.pick("공간에 표시 실패", "Mirror failed")),
                            active_space: None,
                            refresh: false,
                        });
                    }
                }
            }
            StoreRequest::TouchObject(object_id) => {
                let _ = proxy.call::<_, _, ()>("TouchObject", &(object_id,));
            }
            StoreRequest::GarbageCollect => match proxy.call::<_, _, u32>("GarbageCollect", &()) {
                Ok(removed) => {
                    let _ = event_tx.send(StoreEvent::ActionFeedback {
                        message: format!("{} · {removed}", lang.pick("삭제한 오래된 항목", "Stale objects removed")),
                        active_space: None,
                        refresh: true,
                    });
                }
                Err(e) => {
                    let _ = event_tx.send(StoreEvent::ActionFeedback {
                        message: format!("{} · {e}", lang.pick("저장소 정리 실패", "Store cleanup failed")),
                        active_space: None,
                        refresh: false,
                    });
                }
            },
        }
    }
}
