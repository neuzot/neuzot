//! Non-blocking system control backend for the Neuzot 0S Control Center.
//!
//! Probes and mutates PipeWire (`wpctl`), NetworkManager (`nmcli`),
//! BlueZ (`/sys/class/bluetooth` + `timeout bluetoothctl`), and Wayland
//! displays (`wlr-randr`) on a dedicated worker thread so the `calloop`
//! event loop never stalls.

use super::agent_metrics;
use super::volume::wpctl;
use std::path::Path;
use crate::state::git_files::{Answer, Job, Request};
use std::process::{Command, Stdio};
use std::sync::{Arc, Weak, mpsc};
use std::thread;

use smithay_client_toolkit::reexports::calloop::channel;

#[derive(Debug, Clone, PartialEq)]
pub struct AudioNode {
    pub id: u32,
    pub name: String,
    pub volume: f32, // 0.0 ..= 1.5
    level_known: bool,
    pub muted: bool,
    pub is_default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkDevice {
    pub device: String,
    pub kind: String,
    pub state: String,
    pub connection: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BluetoothDevice {
    pub mac: String,
    pub name: String,
    pub connected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BluetoothSnapshot {
    pub adapter_present: bool,
    pub powered: bool,
    pub devices: Vec<BluetoothDevice>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayMode {
    pub width: u32,
    pub height: u32,
    pub refresh_mhz: u32, // e.g. 120_000 for 120.000 Hz
    pub current: bool,
    pub preferred: bool,
}

impl DisplayMode {
    pub fn label(&self) -> String {
        let hz = (self.refresh_mhz as f32) / 1000.0;
        if (hz.fract()).abs() < 0.05 {
            format!("{}×{} @ {:.0} Hz", self.width, self.height, hz)
        } else {
            format!("{}×{} @ {:.2} Hz", self.width, self.height, hz)
        }
    }

    pub fn wlr_arg(&self) -> String {
        let hz = (self.refresh_mhz as f32) / 1000.0;
        format!("{}x{}@{:.3}", self.width, self.height, hz)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayOutput {
    pub name: String,
    pub model: String,
    pub enabled: bool,
    pub modes: Vec<DisplayMode>,
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaSnapshot {
    pub status: String,
    pub player: String,
    pub title: String,
    pub artist: String,
}

#[derive(Debug, Clone, Default)]
pub struct ControlSnapshot {
    pub sinks: Vec<AudioNode>,
    pub sources: Vec<AudioNode>,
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
    SetDefaultAudio(u32),
    AdjustAudioVolume { id: u32, delta_pct: i32 },
    ToggleAudioMute(u32),
    ToggleWifiRadio(bool),
    ToggleBtPower(bool),
    ToggleBtDevice { mac: String, connect: bool },
    SetDisplayMode { output: String, mode_arg: String },
    ToggleDnd(bool),
    ClearNotifications,
    MediaCommand(String),
}

#[derive(Debug, Clone)]
pub enum ControlEvent {
    Metrics(Box<agent_metrics::Report>),
    Git(Weak<()>, Box<Answer>),
    GitCopied(u64, bool),
    Activity(u64, Arc<agent_metrics::activity::Feed>),
    Sidebar(Vec<NotificationItem>, Option<MediaSnapshot>, Box<super::sidebar_status::Status>),
    Snapshot(Box<ControlSnapshot>),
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
    use super::sidebar_status::git;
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
        let (req_tx, req_rx) = mpsc::channel::<ControlRequest>();
        // A first dashboard scan must never queue ahead of audio or notifications.
        let (metrics_tx, metrics_rx) = mpsc::sync_channel(1);
        let ready = event_tx.clone();
        thread::Builder::new()
            .name("neuzot-agent-metrics".into())
            .spawn(move || {
                agent_metrics::load_portraits();
                let mut monitor = agent_metrics::Monitor::default();
                // Only the open activity view owns a strong reference to its excerpts.
                let mut last = Weak::new();
                while let Ok(query) = metrics_rx.recv() {
                    let home = crate::paths::home_dir();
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
                        DashboardQuery::Metrics(query) => ControlEvent::Metrics(Box::new(monitor.sample(&home, query))),
                        DashboardQuery::Activity(epoch) => {
                            let feed = Arc::new(agent_metrics::activity::Feed::read(&home, last.upgrade().as_deref()));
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

fn run_capture(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new("timeout")
        .args(["-k", "0.2s", "2s", program])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        None
    }
}

// A volume step should not rescan Bluetooth, displays, media or networks.
// Only replace the last audio snapshot when the service answers.
fn update_audio(
    tx: &channel::Sender<ControlEvent>,
    id: u32,
    command: &[&str],
    lang: crate::config::UiLanguage,
) {
    let changed = wpctl(command).is_some();
    let status = wpctl(&["status"]);
    if !changed || status.is_none() {
        let message = if !changed {
            lang.pick("오디오 설정 변경 실패", "Audio change failed")
        } else {
            lang.pick("오디오 상태 확인 불가", "Audio state unknown")
        };
        let _ = tx.send(ControlEvent::Feedback { message: message.into(), refresh: false });
    }
    if let Some(raw) = status {
        let (sinks, sources) = parse_wpctl_status(&raw);
        if changed {
            use crate::osd::{OsdKind, VolumeInfo, report};
            for (kind, nodes) in [(OsdKind::Sink, &sinks), (OsdKind::Source, &sources)] {
                if let Some(node) = nodes.iter().find(|node| node.id == id) {
                    report(VolumeInfo {
                        kind, level: node.volume, muted: node.muted, unavailable: !node.level_known,
                    });
                    break;
                }
            }
        }
        let _ = tx.send(ControlEvent::Audio(sinks, sources));
    }
}

fn worker_loop(req_rx: mpsc::Receiver<ControlRequest>, event_tx: channel::Sender<ControlEvent>) {
    let mut monitor = super::sidebar_status::Monitor::default();
    while let Ok(req) = req_rx.recv() {
        let lang = crate::config::UiLanguage::current();
        match req {
            ControlRequest::RefreshSidebar => {
                let (notifications, _) = read_notifications(false);
                let _ = event_tx.send(ControlEvent::Sidebar(
                    notifications, probe_media(), Box::new(monitor.sample(&crate::paths::home_dir())),
                ));
            }
            ControlRequest::RefreshAll => {
                let snap = collect_snapshot();
                let _ = event_tx.send(ControlEvent::Snapshot(Box::new(snap)));
            }
            ControlRequest::SetDefaultAudio(id) => {
                let ok = wpctl(&["set-default", &id.to_string()]).is_some();
                let _ = event_tx.send(ControlEvent::Feedback {
                    message: if ok {
                        format!("{} (#{id})", lang.pick("기본 오디오 장치 변경", "Default audio device changed"))
                    } else {
                        lang.pick("오디오 장치 변경 실패", "Failed to switch audio device").to_string()
                    },
                    refresh: true,
                });
            }
            ControlRequest::AdjustAudioVolume { id, delta_pct } => {
                let step = if delta_pct >= 0 {
                    format!("{}%+", delta_pct)
                } else {
                    format!("{}%-", -delta_pct)
                };
                update_audio(&event_tx, id, &["set-volume", "-l", "1.25", &id.to_string(), &step], lang);
            }
            ControlRequest::ToggleAudioMute(id) => {
                update_audio(&event_tx, id, &["set-mute", &id.to_string(), "toggle"], lang);
            }
            ControlRequest::ToggleWifiRadio(enable) => {
                let arg = if enable { "on" } else { "off" };
                let ok = Command::new("nmcli")
                    .args(["radio", "wifi", arg])
                    .status()
                    .is_ok_and(|s| s.success());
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
                let arg = if enable { "on" } else { "off" };
                let ok = Command::new("timeout")
                    .args(["1.5s", "bluetoothctl", "power", arg])
                    .status()
                    .is_ok_and(|s| s.success());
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
                let verb = if connect { "connect" } else { "disconnect" };
                let ok = Command::new("timeout")
                    .args(["4s", "bluetoothctl", verb, &mac])
                    .status()
                    .is_ok_and(|s| s.success());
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
                let ok = Command::new("wlr-randr")
                    .args(["--output", &output, "--mode", &mode_arg])
                    .status()
                    .is_ok_and(|s| s.success());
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
                let ok = Command::new("playerctl")
                    .arg(&action)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success());
                let _ = event_tx.send(ControlEvent::Feedback {
                    message: if ok {
                        match action.as_str() {
                            "previous" => lang.pick("이전 곡", "Previous track"),
                            "next" => lang.pick("다음 곡", "Next track"),
                            _ => lang.pick("재생 / 일시 정지", "Play / pause"),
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

fn probe_media() -> Option<MediaSnapshot> {
    let raw = run_capture(
        "playerctl",
        &[
            "metadata",
            "--format",
            "{{status}}\t{{playerName}}\t{{title}}\t{{artist}}",
        ],
    )?;
    let line = raw.lines().next()?.trim();
    if line.is_empty() {
        return None;
    }
    let parts: Vec<&str> = line.split('\t').collect();
    if parts.len() < 3 {
        return None;
    }
    Some(MediaSnapshot {
        status: parts[0].trim().to_string(),
        player: parts[1].trim().to_string(),
        title: parts[2].trim().to_string(),
        artist: parts.get(3).map(|s| s.trim()).unwrap_or("").to_string(),
    })
}

fn collect_snapshot() -> ControlSnapshot {
    let (sinks, sources) = wpctl(&["status"])
        .map(|raw| parse_wpctl_status(&raw))
        .unwrap_or_default();

    let net_devices = run_capture(
        "nmcli",
        &[
            "-t",
            "-f",
            "DEVICE,TYPE,STATE,CONNECTION",
            "device",
            "status",
        ],
    )
    .map(|raw| parse_nmcli_devices(&raw))
    .unwrap_or_default();

    let has_wifi = net_devices.iter().any(|d| d.kind == "wifi");
    let wifi_enabled = if has_wifi {
        run_capture("nmcli", &["radio", "wifi"]).map(|s| s.trim().eq_ignore_ascii_case("enabled"))
    } else {
        None
    };

    let bluetooth = probe_bluetooth();

    let displays = run_capture("wlr-randr", &[])
        .map(|raw| parse_wlr_randr(&raw))
        .unwrap_or_default();

    let (notifications, dnd_enabled) = probe_notifications();
    let media = probe_media();

    ControlSnapshot {
        sinks,
        sources,
        net_devices,
        wifi_enabled,
        bluetooth,
        displays,
        notifications,
        dnd_enabled,
        media,
    }
}

fn probe_bluetooth() -> BluetoothSnapshot {
    let bt_dir = Path::new("/sys/class/bluetooth");
    let has_adapter = std::fs::read_dir(bt_dir)
        .ok()
        .is_some_and(|mut it| it.next().is_some());
    if !has_adapter {
        return BluetoothSnapshot::default();
    }

    let powered = run_capture("timeout", &["1.5s", "bluetoothctl", "show"])
        .is_some_and(|raw| raw.lines().any(|l| l.trim() == "Powered: yes"));

    let connected_raw = run_capture("timeout", &["1.5s", "bluetoothctl", "devices", "Connected"])
        .unwrap_or_default();
    let paired_raw =
        run_capture("timeout", &["1.5s", "bluetoothctl", "devices", "Paired"]).unwrap_or_default();

    let connected_macs: Vec<String> = connected_raw
        .lines()
        .filter_map(|l| l.strip_prefix("Device "))
        .filter_map(|rest| rest.split_whitespace().next().map(str::to_string))
        .collect();

    let mut devices = Vec::new();
    for line in paired_raw.lines() {
        let Some(rest) = line.strip_prefix("Device ") else {
            continue;
        };
        let mut parts = rest.splitn(2, ' ');
        let Some(mac) = parts.next() else {
            continue;
        };
        let name = parts.next().unwrap_or(mac).trim().to_string();
        let connected = connected_macs.iter().any(|m| m.eq_ignore_ascii_case(mac));
        devices.push(BluetoothDevice {
            mac: mac.to_string(),
            name,
            connected,
        });
    }
    devices.sort_by_key(|d| !d.connected);

    BluetoothSnapshot {
        adapter_present: true,
        powered,
        devices,
    }
}

pub fn parse_wpctl_status(raw: &str) -> (Vec<AudioNode>, Vec<AudioNode>) {
    let mut sinks = Vec::new();
    let mut sources = Vec::new();
    let mut in_audio = false;
    let mut section = 0u8; // 1 = sinks, 2 = sources

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed == "Audio" {
            in_audio = true;
            section = 0;
            continue;
        }
        if in_audio && (trimmed == "Video" || trimmed == "Settings") {
            break;
        }
        if !in_audio {
            continue;
        }
        if trimmed.contains("Sinks:") {
            section = 1;
            continue;
        }
        if trimmed.contains("Sources:") {
            section = 2;
            continue;
        }
        if trimmed.contains("Filters:")
            || trimmed.contains("Streams:")
            || trimmed.contains("Devices:")
        {
            section = 0;
            continue;
        }
        if section == 0 {
            continue;
        }

        // Strip tree drawing characters (`│`, `├`, `└`, `─`)
        let clean = trimmed.trim_start_matches(['│', '├', '└', '─', ' ']).trim();
        if clean.is_empty() {
            continue;
        }
        let (is_default, rest) = if let Some(r) = clean.strip_prefix('*') {
            (true, r.trim_start())
        } else {
            (false, clean)
        };

        let Some((id_str, after_dot)) = rest.split_once('.') else {
            continue;
        };
        let Ok(id) = id_str.trim().parse::<u32>() else {
            continue;
        };

        let mut name_part = after_dot.trim();
        let mut volume = None;
        let mut muted = false;

        if let Some(vol_idx) = name_part.rfind("[vol:") {
            let meta = &name_part[vol_idx..];
            name_part = name_part[..vol_idx].trim();
            muted = meta.contains("MUTED");
            if let Some(after_vol) = meta.strip_prefix("[vol:") {
                let num_str = after_vol
                    .trim_start()
                    .split(|c: char| c.is_whitespace() || c == ']')
                    .next()
                    .unwrap_or_default();
                if let Ok(v) = num_str.parse::<f32>()
                    && v.is_finite() && v >= 0.0
                {
                    volume = Some(v.min(1.5));
                }
            }
        }

        let node = AudioNode {
            id,
            name: name_part.split_whitespace().collect::<Vec<_>>().join(" "),
            // Preserve the existing panel fallback, but never announce it as a measurement.
            volume: volume.unwrap_or(1.0),
            level_known: volume.is_some(),
            muted,
            is_default,
        };
        if section == 1 {
            sinks.push(node);
        } else if section == 2 {
            sources.push(node);
        }
    }

    (sinks, sources)
}

pub fn parse_nmcli_devices(raw: &str) -> Vec<NetworkDevice> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parts: Vec<&str> = trimmed.splitn(4, ':').collect();
        if parts.len() < 3 {
            continue;
        }
        if parts[1] == "loopback" {
            continue;
        }
        out.push(NetworkDevice {
            device: parts[0].to_string(),
            kind: parts[1].to_string(),
            state: parts[2].to_string(),
            connection: parts.get(3).copied().unwrap_or("").to_string(),
        });
    }
    out
}

pub fn parse_wlr_randr(raw: &str) -> Vec<DisplayOutput> {
    let mut outputs = Vec::new();
    let mut current: Option<DisplayOutput> = None;
    let mut in_modes = false;

    for line in raw.lines() {
        if !line.starts_with(' ') && !line.trim().is_empty() {
            if let Some(out) = current.take() {
                outputs.push(out);
            }
            let mut parts = line.splitn(2, ' ');
            let name = parts.next().unwrap_or("").trim().to_string();
            let model = parts
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches('"')
                .to_string();
            current = Some(DisplayOutput {
                name,
                model,
                enabled: true,
                modes: Vec::new(),
            });
            in_modes = false;
            continue;
        }

        let Some(ref mut out) = current else {
            continue;
        };
        let t = line.trim();
        if let Some(m) = t.strip_prefix("Model:") {
            let clean = m.trim();
            if !clean.is_empty() {
                out.model = clean.to_string();
            }
        } else if let Some(en) = t.strip_prefix("Enabled:") {
            out.enabled = en.trim().eq_ignore_ascii_case("yes");
        } else if t == "Modes:" {
            in_modes = true;
        } else if in_modes {
            if !line.starts_with("    ") {
                in_modes = false;
                continue;
            }
            // Format: "5120x2160 px, 120.000000 Hz (current)"
            if let Some((res_part, rest)) = t.split_once(" px,")
                && let Some((w_s, h_s)) = res_part.trim().split_once('x')
                && let (Ok(width), Ok(height)) = (w_s.parse::<u32>(), h_s.parse::<u32>())
            {
                let hz_str = rest.split_whitespace().next().unwrap_or("60.0");
                let hz: f32 = hz_str.parse().unwrap_or(60.0);
                let refresh_mhz = (hz * 1000.0).round() as u32;
                let is_cur = rest.contains("(current");
                let is_pref = rest.contains("preferred");
                out.modes.push(DisplayMode {
                    width,
                    height,
                    refresh_mhz,
                    current: is_cur,
                    preferred: is_pref,
                });
            }
        }
    }

    if let Some(out) = current.take() {
        outputs.push(out);
    }
    outputs
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn missing_or_invalid_audio_samples_are_not_confirmed_levels() {
        let (sinks, sources) = parse_wpctl_status(
            "Audio\nSinks:\n1. No data\n2. Bad [vol: NaN]\nSources:\n3. Mic [vol: 0.50 MUTED]",
        );
        assert_eq!(sinks.len(), 2);
        assert!(sinks.iter().all(|node| !node.level_known));
        assert!(sources[0].level_known && sources[0].muted);
    }

    #[test]
    fn parses_real_wpctl_status_output() {
        let sample = r#"
Audio
 ├─ Sinks:
 │      53. TU102 High Definition Audio Controller (HDMI) [vol: 0.40]
 │  *   54. 내장 오디오  아날로그 스테레오  [vol: 0.45 MUTED]
 │
 ├─ Sources:
 │  *   55. 내장 오디오  아날로그 스테레오  [vol: 1.00]
 │
 └─ Streams:
Video
"#;
        let (sinks, sources) = parse_wpctl_status(sample);
        assert_eq!(sinks.len(), 2);
        assert_eq!(sinks[0].id, 53);
        assert!(!sinks[0].is_default);
        assert!((sinks[0].volume - 0.40).abs() < 0.001);
        assert_eq!(sinks[1].id, 54);
        assert!(sinks[1].is_default);
        assert!(sinks[1].muted);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].id, 55);
    }

    #[test]
    fn parses_nmcli_devices_excluding_loopback() {
        let sample =
            "enp4s0:ethernet:connected:유선 연결 1\nlo:loopback:connected (externally):lo\n";
        let devs = parse_nmcli_devices(sample);
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].device, "enp4s0");
        assert_eq!(devs[0].connection, "유선 연결 1");
    }

    #[test]
    fn parses_wlr_randr_modes() {
        let sample = r#"DP-2 "YDU TFG40U12PW (DP-2)"
  Model: TFG40U12PW
  Enabled: yes
  Modes:
    3840x2160 px, 60.000000 Hz (preferred)
    5120x2160 px, 120.000000 Hz (current)
  Position: 0,0
"#;
        let outs = parse_wlr_randr(sample);
        assert_eq!(outs.len(), 1);
        assert_eq!(outs[0].name, "DP-2");
        assert_eq!(outs[0].model, "TFG40U12PW");
        assert_eq!(outs[0].modes.len(), 2);
        assert!(outs[0].modes[1].current);
        assert_eq!(outs[0].modes[1].label(), "5120×2160 @ 120 Hz");
    }
}
