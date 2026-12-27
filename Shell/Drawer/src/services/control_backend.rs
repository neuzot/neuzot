//! Coordinate background requests, refresh the Drawer and report localized feedback.
use super::{agent_metrics, ai_backend::AgentPaths};
use crate::state::git_files::{Answer, Job, Request};
use neuzot_device_controls::{
    audio,
    bluetooth::{self, BluetoothSnapshot},
    display::{self, DisplayOutput},
    levels::{LevelInfo, LevelKind},
    media::{self, MediaAction, MediaSnapshot},
    network::{self, NetworkDevice},
};
use neuzot_proto::desktop::{AudioNode, Devices};
use std::sync::{Arc, Weak, mpsc};
use std::thread;

use smithay_client_toolkit::reexports::calloop::channel;

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct NotificationItem {
    #[serde(default)]
    pub timestamp_unix: u64,
    #[serde(default)]
    pub id: u32,
    #[serde(default)]
    pub app_name: String,
    #[serde(default)]
    pub desktop_entry: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub body: String,
}

impl NotificationItem {
    pub(crate) fn matches_app(&self, app_id: &str, app: Option<&crate::apps::AppEntry>) -> bool {
        let entry = self.desktop_entry.trim();
        let sender = if entry.is_empty() { self.app_name.trim() } else { entry };
        let sender = sender.strip_suffix(".desktop").unwrap_or(sender);
        let id = app_id.trim();
        let id = id.strip_suffix(".desktop").unwrap_or(id);
        if sender.is_empty() || id.is_empty() { return false; }
        if sender.eq_ignore_ascii_case(id) { return true; }
        app.is_some_and(|app| {
            sender.eq_ignore_ascii_case(&app.id)
                || (entry.is_empty() && [&app.name, &app.local_name, &app.startup_wm_class, &app.exec_bin]
                    .iter().any(|name| sender.eq_ignore_ascii_case(name)))
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct ControlSnapshot {
    pub net_devices: Vec<NetworkDevice>,
    pub wifi_enabled: Option<bool>,
    pub bluetooth: BluetoothSnapshot,
    pub displays: Vec<DisplayOutput>,
    pub notifications: Vec<NotificationItem>,
    pub dnd_enabled: bool,
    pub media: Option<MediaSnapshot>,
}

#[derive(Debug, Clone)]
pub enum ControlRequest {
    RefreshSidebar,
    RefreshAll,
    ProbeDevices,
    SetDefaultAudio(u32),
    AdjustAudioVolume { id: u32, delta_pct: i32 },
    ToggleAudioMute(u32),
    ToggleWifiRadio(bool),
    ToggleBtPower(bool),
    ToggleBtDevice { mac: String, connect: bool },
    SetDisplayMode { output: String, mode_arg: String },
    ToggleDnd(bool),
    ClearNotifications,
    MediaCommand(MediaAction),
}

#[derive(Debug, Clone)]
pub enum ControlEvent {
    Quota(Box<super::quota::Snapshot>),
    Metrics(Box<agent_metrics::Report>),
    Git(Weak<()>, Box<Answer>),
    GitCopied(u64, bool),
    Activity(u64, Arc<agent_metrics::activity::Feed>),
    Sidebar(Vec<NotificationItem>, Option<MediaSnapshot>, Box<super::sidebar_status::Status>),
    Snapshot(Box<ControlSnapshot>),
    InitialDevices(Devices),
    Audio(Vec<AudioNode>, Vec<AudioNode>),
    Feedback { message: String, refresh: bool },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DashboardQuery {
    Metrics(agent_metrics::Query),
    Activity(u64),
}

enum DashboardWork {
    Query(DashboardQuery),
    Git(Box<Job>),
}

fn git_answer(job: Job) -> Option<ControlEvent> {
    use neuzot_file_system::git;
    let alive = || job.token.strong_count() > 0;
    if !alive() { return None; }
    let result = match job.request {
        Request::Compare(incoming) => Answer::Changes(
            job.index, incoming, git::changes(&job.repo, incoming, &alive),
        ),
        Request::Preview(scope, path, old) => Answer::Preview(
            git::preview(&job.repo, scope, &path, old.as_deref()),
        ),
    };
    alive().then(|| ControlEvent::Git(job.token, Box::new(result)))
}

pub struct ControlClientHandle {
    pub(crate) events: channel::Sender<ControlEvent>,
    req_tx: mpsc::Sender<ControlRequest>,
    metrics_tx: mpsc::SyncSender<DashboardWork>,
}

impl ControlClientHandle {
    pub fn spawn(event_tx: channel::Sender<ControlEvent>) -> Self {
        let quotas = event_tx.clone();
        super::quota::start(crate::paths::home_dir(), move |snapshot| {
            quotas.send(ControlEvent::Quota(Box::new(snapshot))).is_ok()
        });
        let (req_tx, req_rx) = mpsc::channel::<ControlRequest>();
        // A first dashboard scan must never queue ahead of audio or notifications.
        let (metrics_tx, metrics_rx) = mpsc::sync_channel(1);
        let ready = event_tx.clone();
        thread::Builder::new()
            .name("neuzot-agent-metrics".into())
            .spawn(move || {
                agent_metrics::load_portraits();
                let mut monitor = agent_metrics::Monitor::default();
                let mut last_agy = None;
                // Only the open activity view owns a strong reference to its excerpts.
                let mut last = Weak::new();
                let agents = AgentPaths::current();
                while let Ok(query) = metrics_rx.recv() {
                    let query = match query {
                        DashboardWork::Query(query) => query,
                        DashboardWork::Git(job) => {
                            if let Some(event) = git_answer(*job) && ready.send(event).is_err() {
                                break;
                            }
                            continue;
                        }
                    };
                    let event = match query {
                        DashboardQuery::Metrics(query) => {
                            let report = monitor.sample(agents, query);
                            if let Some(stamp) = report.agents[agent_metrics::NEON].latest
                                && last_agy.replace(stamp).is_some_and(|prev| stamp > prev)
                            {
                                super::quota::usage_changed();
                            }
                            ControlEvent::Metrics(Box::new(report))
                        }
                        DashboardQuery::Activity(epoch) => {
                            let feed = Arc::new(agent_metrics::activity::Feed::read(agents, last.upgrade().as_deref()));
                            last = Arc::downgrade(&feed);
                            ControlEvent::Activity(epoch, feed)
                        }
                    };
                    if ready.send(event).is_err() {
                        break;
                    }
                }
            })
            .expect("failed to spawn dashboard worker");
        let events = event_tx.clone();
        thread::Builder::new()
            .name("neuzot-control-worker".to_string())
            .spawn(move || worker_loop(req_rx, event_tx))
            .expect("failed to spawn neuzot-control worker");
        Self { req_tx, metrics_tx, events }
    }

    pub fn refresh_metrics(&self, query: DashboardQuery) -> bool {
        self.metrics_tx.try_send(DashboardWork::Query(query)).is_ok()
    }

    pub fn request_git(&self, job: Job) -> bool {
        self.metrics_tx.try_send(DashboardWork::Git(Box::new(job))).is_ok()
    }

    pub fn send(&self, req: ControlRequest) {
        let _ = self.req_tx.send(req);
    }
}

fn audio_feedback(id: u32, sinks: &[AudioNode], sources: &[AudioNode]) -> Option<LevelInfo> {
    for (kind, nodes) in [(LevelKind::Sink, sinks), (LevelKind::Source, sources)] {
        if let Some(node) = nodes.iter().find(|node| node.id == id) {
            return Some(LevelInfo {
                kind,
                level: node.volume.unwrap_or_default(),
                muted: node.muted,
                unavailable: node.volume.is_none(),
            });
        }
    }
    None
}

fn read_audio(tx: &channel::Sender<ControlEvent>, osd_target: Option<u32>) -> bool {
    let Some((sinks, sources)) = audio::read() else {
        return false;
    };
    let feedback = osd_target.and_then(|id| audio_feedback(id, &sinks, &sources));
    if let Some(info) = feedback {
        crate::osd::report(info);
    }
    let _ = tx.send(ControlEvent::Audio(sinks, sources));
    osd_target.is_none() || feedback.is_some()
}

fn update_audio(
    tx: &channel::Sender<ControlEvent>,
    id: u32,
    changed: bool,
    lang: crate::config::UiLanguage,
) {
    let confirmed = read_audio(tx, changed.then_some(id));
    if !changed || !confirmed {
        let message = if !changed {
            lang.pick("오디오 설정 변경 실패", "Audio change failed")
        } else {
            lang.pick("오디오 상태 확인 불가", "Audio state unknown")
        };
        let _ = tx.send(ControlEvent::Feedback { message: message.into(), refresh: false });
    }
    neuzot_shell_common::desktop::refresh_devices();
}

fn worker_loop(req_rx: mpsc::Receiver<ControlRequest>, event_tx: channel::Sender<ControlEvent>) {
    let mut monitor = super::sidebar_status::Monitor::default();
    let agents = AgentPaths::current();
    while let Ok(req) = req_rx.recv() {
        let lang = crate::config::UiLanguage::current();
        match req {
            ControlRequest::RefreshSidebar => {
                let (notifications, _) = read_notifications(false);
                let _ = event_tx.send(ControlEvent::Sidebar(
                    notifications, media::probe(), Box::new(monitor.sample(&crate::paths::home_dir(), agents)),
                ));
            }
            ControlRequest::RefreshAll => {
                let snap = collect_snapshot();
                let _ = event_tx.send(ControlEvent::Snapshot(Box::new(snap)));
            }
            ControlRequest::ProbeDevices => {
                let devices = neuzot_device_controls::observe();
                let _ = event_tx.send(ControlEvent::InitialDevices(devices));
            }
            ControlRequest::SetDefaultAudio(id) => {
                let ok = audio::set_default(id);
                read_audio(&event_tx, None);
                neuzot_shell_common::desktop::refresh_devices();
                let _ = event_tx.send(ControlEvent::Feedback {
                    message: if ok {
                        format!("{} (#{id})", lang.pick("기본 오디오 장치 변경", "Default audio device changed"))
                    } else {
                        lang.pick("오디오 장치 변경 실패", "Failed to switch audio device").to_string()
                    },
                    refresh: false,
                });
            }
            ControlRequest::AdjustAudioVolume { id, delta_pct } => {
                update_audio(&event_tx, id, audio::adjust_volume(id, delta_pct), lang);
            }
            ControlRequest::ToggleAudioMute(id) => {
                update_audio(&event_tx, id, audio::toggle_mute(id), lang);
            }
            ControlRequest::ToggleWifiRadio(enable) => {
                let ok = network::set_wifi(enable);
                let _ = event_tx.send(ControlEvent::Feedback {
                    message: if ok {
                        if enable { lang.pick("Wi-Fi 켜짐", "Wi-Fi on") } else { lang.pick("Wi-Fi 꺼짐", "Wi-Fi off") }.into()
                    } else {
                        lang.pick("Wi-Fi 전환 실패", "Wi-Fi toggle failed").to_string()
                    },
                    refresh: true,
                });
            }
            ControlRequest::ToggleBtPower(enable) => {
                let ok = bluetooth::set_power(enable);
                let _ = event_tx.send(ControlEvent::Feedback {
                    message: if ok {
                        if enable { lang.pick("블루투스 켜짐", "Bluetooth on") } else { lang.pick("블루투스 꺼짐", "Bluetooth off") }.into()
                    } else {
                        lang.pick("블루투스 전환 실패", "Bluetooth toggle failed").to_string()
                    },
                    refresh: true,
                });
            }
            ControlRequest::ToggleBtDevice { mac, connect } => {
                let ok = bluetooth::set_connected(&mac, connect);
                let _ = event_tx.send(ControlEvent::Feedback {
                    message: if ok {
                        format!("{} · {mac}", if connect { lang.pick("블루투스 연결됨", "Bluetooth connected") } else { lang.pick("블루투스 연결 해제됨", "Bluetooth disconnected") })
                    } else {
                        if connect { lang.pick("블루투스 연결 실패", "Bluetooth connection failed") } else { lang.pick("블루투스 연결 해제 실패", "Bluetooth disconnect failed") }.into()
                    },
                    refresh: true,
                });
            }
            ControlRequest::SetDisplayMode { output, mode_arg } => {
                let ok = display::set_mode(&output, &mode_arg);
                let _ = event_tx.send(ControlEvent::Feedback {
                    message: if ok {
                        format!("{} · {output} · {mode_arg}", lang.pick("모드 적용됨", "Mode applied"))
                    } else {
                        format!("{} · {mode_arg}", lang.pick("모드 적용 실패", "Could not set mode"))
                    },
                    refresh: true,
                });
            }
            ControlRequest::ToggleDnd(enabled) => {
                let ok = set_notify_dnd(enabled);
                let _ = event_tx.send(ControlEvent::Feedback {
                    message: if ok {
                        if enabled {
                            lang.pick("방해 금지 켜짐", "Do Not Disturb enabled").to_string()
                        } else {
                            lang.pick("방해 금지 꺼짐", "Do Not Disturb disabled").to_string()
                        }
                    } else {
                        lang.pick("알림 서비스 오프라인", "neuzot-notify offline").to_string()
                    },
                    refresh: true,
                });
            }
            ControlRequest::ClearNotifications => {
                let ok = clear_notify_history();
                let _ = event_tx.send(ControlEvent::Feedback {
                    message: if ok {
                        lang.pick("알림 기록 삭제됨", "Cleared notification history").to_string()
                    } else {
                        lang.pick("알림 서비스 오프라인", "neuzot-notify offline").to_string()
                    },
                    refresh: true,
                });
            }
            ControlRequest::MediaCommand(action) => {
                let ok = media::command(action);
                let _ = event_tx.send(ControlEvent::Feedback {
                    message: if ok {
                        match action {
                            MediaAction::Previous => lang.pick("이전 곡", "Previous track"),
                            MediaAction::Next => lang.pick("다음 곡", "Next track"),
                            MediaAction::PlayPause => lang.pick("재생 / 일시 정지", "Play / pause"),
                        }.into()
                    } else {
                        lang.pick("재생 중인 미디어 없음", "No active media player").to_string()
                    },
                    refresh: true,
                });
            }
        }
    }
}

fn probe_notifications() -> (Vec<NotificationItem>, bool) {
    read_notifications(true)
}

fn read_notifications(activate: bool) -> (Vec<NotificationItem>, bool) {
    let Ok(conn) = zbus::blocking::Connection::session() else {
        return (Vec::new(), false);
    };
    if !activate {
        let Ok(bus) = zbus::blocking::fdo::DBusProxy::new(&conn) else {
            return (Vec::new(), false);
        };
        let name = zbus::names::BusName::from_static_str("org.freedesktop.Notifications").unwrap();
        if !bus.name_has_owner(name).unwrap_or(false) {
            return (Vec::new(), false);
        }
    }
    let Ok(proxy) = zbus::blocking::Proxy::new(
        &conn,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.neuzot.Notifications",
    ) else {
        return (Vec::new(), false);
    };
    let items: Vec<NotificationItem> = proxy
        .call::<_, _, String>("ListHistory", &(20u32,))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    let dnd: bool = proxy.call("GetDnd", &()).unwrap_or(false);
    (items, dnd)
}

fn set_notify_dnd(enabled: bool) -> bool {
    let Ok(conn) = zbus::blocking::Connection::session() else {
        return false;
    };
    let Ok(proxy) = zbus::blocking::Proxy::new(
        &conn,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.neuzot.Notifications",
    ) else {
        return false;
    };
    proxy.call::<_, _, ()>("SetDnd", &(enabled,)).is_ok()
}

fn clear_notify_history() -> bool {
    let Ok(conn) = zbus::blocking::Connection::session() else {
        return false;
    };
    let Ok(proxy) = zbus::blocking::Proxy::new(
        &conn,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.neuzot.Notifications",
    ) else {
        return false;
    };
    proxy.call::<_, _, ()>("ClearHistory", &()).is_ok()
}

fn collect_snapshot() -> ControlSnapshot {
    let (net_devices, wifi_enabled) = network::probe();
    let bluetooth = bluetooth::probe();
    let displays = display::probe(crate::comp_ipc::query_monitors_json().as_ref());
    let (notifications, dnd_enabled) = probe_notifications();
    let media = media::probe();

    ControlSnapshot {
        net_devices,
        wifi_enabled,
        bluetooth,
        displays,
        notifications,
        dnd_enabled,
        media,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_osd_uses_the_selected_node_and_distinguishes_missing_levels() {
        let (sinks, sources) = audio::parse_wpctl_status(
            "Audio\nSinks:\n* 1. Main [vol: 0.70]\n2. HDMI [vol: 0.00]\nSources:\n3. Mic",
        );
        let output = audio_feedback(2, &sinks, &sources).unwrap();
        assert_eq!(output.kind, LevelKind::Sink);
        assert_eq!(output.level, 0.);
        assert!(!output.unavailable);
        let mic = audio_feedback(3, &sinks, &sources).unwrap();
        assert_eq!(mic.kind, LevelKind::Source);
        assert!(mic.unavailable);
        assert!(audio_feedback(4, &sinks, &sources).is_none());
    }

    #[test]
    fn notification_list_accepts_old_and_new_history() {
        let raw = r#"[{"app_name":"Mail","desktop_entry":"org.example.Mail"},{"app_name":"Legacy"}]"#;
        let items: Vec<NotificationItem> = serde_json::from_str(raw).unwrap();
        assert_eq!(items[0].desktop_entry, "org.example.Mail");
        assert!(items[1].desktop_entry.is_empty());
    }

    #[test]
    fn notification_badges_use_desktop_identity_before_display_name() {
        use crate::apps::AppEntry;
        use crate::state::apps_state::window_app;

        let apps = [
            AppEntry {
                id: "org.example.Mail".into(),
                startup_wm_class: "MailClient".into(),
                name: "Mail".into(),
                local_name: "메일".into(),
                exec_bin: "shared".into(),
                ..Default::default()
            },
            AppEntry {
                id: "org.example.Notes".into(),
                exec_bin: "shared".into(),
                ..Default::default()
            },
        ];
        assert!(window_app(&apps, "shared").is_none());
        assert!(window_app(&apps, "").is_none());
        let mail = window_app(&apps, "mailclient").unwrap();
        assert_eq!(mail.id, "org.example.Mail");
        let mut note: NotificationItem = serde_json::from_str(
            r#"{"app_name":"메일","desktop_entry":"org.example.Notes.desktop"}"#,
        ).unwrap();
        assert!(!note.matches_app("MailClient", Some(mail)));
        assert!(note.matches_app("org.example.Notes", None));
        note.desktop_entry.clear();
        assert!(note.matches_app("MailClient", Some(mail)));
        assert!(!note.matches_app("Mail", None));
        note.app_name.clear();
        assert!(!note.matches_app("", None));
        assert!(!note.matches_app("MailClient", Some(mail)));
    }
}
