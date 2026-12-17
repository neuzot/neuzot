use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::{fs, io};

use tokio::net::UnixDatagram;
use tokio::sync::watch;

use crate::store::NotificationRecord;

const MAX_PACKET: usize = 512;
const TOAST_TIME: Duration = Duration::from_millis(2500);
const OSD_TIME: Duration = Duration::from_millis(1200);
const COPY_GRACE: Duration = Duration::from_millis(350);

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Notification(String),
    Toast(String),
    Volume(u8, bool),
    Brightness(u8),
    AudioUnknown(bool),
    BrightnessUnknown,
    Microphone(bool),
    Copy,
    Korean,
    English,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub content: Content,
    pub until: Instant,
}

fn parse(packet: &[u8]) -> Option<Content> {
    if packet.len() > MAX_PACKET {
        return None;
    }
    let text = std::str::from_utf8(packet).ok()?;
    if text.chars().any(char::is_control) || text.contains(['\u{2028}', '\u{2029}']) {
        return None;
    }
    match text {
        "mic-unknown" => Some(Content::AudioUnknown(true)),
        "volume-unknown" => Some(Content::AudioUnknown(false)),
        "brightness-unknown" => Some(Content::BrightnessUnknown),
        "mic-muted" => Some(Content::Microphone(true)),
        "mic-live" => Some(Content::Microphone(false)),
        "copy" | "toast ✓" => Some(Content::Copy),
        "korean" => Some(Content::Korean),
        "english" => Some(Content::English),
        _ => {
            let (command, value) = text.split_once(' ')?;
            if command == "toast" && !value.trim().is_empty() {
                return Some(Content::Toast(value.to_owned()));
            }
            if !value.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let level = value.parse::<u8>().ok()?;
            match command {
                "volume" | "muted" if level <= 150 => {
                    Some(Content::Volume(level, command == "muted"))
                }
                "brightness" if level <= 100 => Some(Content::Brightness(level)),
                _ => None,
            }
        }
    }
}

fn socket_path() -> io::Result<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|dir| dir.join("neuzot-notify.sock"))
        .ok_or_else(|| io::Error::other("missing or invalid XDG_RUNTIME_DIR"))
}

pub fn send_osd(args: &[String]) -> Result<(), String> {
    let packet = args.join(" ");
    if parse(packet.as_bytes()).is_none() {
        return Err("usage: neuzot-notify osd {volume N|muted N|brightness N|mic-muted|mic-live|volume-unknown|mic-unknown|brightness-unknown|toast TEXT|copy|korean|english}".into());
    }
    let send = || -> io::Result<()> {
        let socket = std::os::unix::net::UnixDatagram::unbound()?;
        socket.set_nonblocking(true)?;
        socket.send_to(packet.as_bytes(), socket_path()?)?;
        Ok(())
    };
    send().map_err(|e| format!("OSD send failed: {e}"))
}

struct OsdSocket {
    socket: UnixDatagram,
    path: PathBuf,
    identity: (u64, u64),
}

fn socket_identity(path: &Path) -> io::Result<(u64, u64)> {
    let meta = path.symlink_metadata()?;
    if !meta.file_type().is_socket() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            path.display().to_string(),
        ));
    }
    Ok((meta.dev(), meta.ino()))
}

fn update_osd(current: &mut Option<Frame>, packet: &[u8], now: Instant) {
    let Some(content) = parse(packet) else { return };
    // wl-paste and the drawer can both confirm the same copy. Keep the
    // specific message (for example, the paste shortcut) and its deadline.
    if content == Content::Copy
        && let Some(frame) = current.as_ref()
    {
        let lifetime = match frame.content {
            Content::Copy => OSD_TIME,
            Content::Toast(_) => TOAST_TIME,
            _ => Duration::ZERO,
        };
        if !lifetime.is_zero() && frame.until > now + (lifetime - COPY_GRACE) {
            return;
        }
    }
    let lifetime = if matches!(content, Content::Toast(_)) {
        TOAST_TIME
    } else {
        OSD_TIME
    };
    *current = Some(Frame {
        content,
        until: now + lifetime,
    });
}

impl OsdSocket {
    fn bind() -> io::Result<Self> {
        Self::bind_at(socket_path()?)
    }

    fn bind_at(path: PathBuf) -> io::Result<Self> {
        // Only bind after acquiring the singleton bus name. Never unlink a regular file.
        if let Ok(id) = socket_identity(&path) {
            let probe = std::os::unix::net::UnixDatagram::unbound()?;
            if probe
                .connect(&path)
                .is_err_and(|e| e.kind() == io::ErrorKind::ConnectionRefused)
                && socket_identity(&path)? == id
            {
                fs::remove_file(&path)?;
            }
        }
        let socket = UnixDatagram::bind(&path)?;
        let identity = socket_identity(&path)?;
        let bound = Self {
            socket,
            path,
            identity,
        };
        fs::set_permissions(&bound.path, fs::Permissions::from_mode(0o600))?;
        Ok(bound)
    }

    async fn receive(&self, current: &mut Option<Frame>) -> io::Result<()> {
        // One extra byte ensures a truncated datagram can never become a valid command.
        let mut buf = [0; MAX_PACKET + 1];
        let len = self.socket.recv(&mut buf).await?;
        let now = Instant::now();
        update_osd(current, &buf[..len], now);
        // Bound each drain so a continuous stream cannot starve expiry or shutdown.
        for _ in 1..32 {
            match self.socket.try_recv(&mut buf) {
                Ok(len) => update_osd(current, &buf[..len], now),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

impl Drop for OsdSocket {
    fn drop(&mut self) {
        if socket_identity(&self.path).ok() == Some(self.identity) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub type Notification = Option<(u32, Frame)>;

fn visible<'a>(
    osd: &'a Option<Frame>,
    notification: &'a Notification,
    now: Instant,
) -> Option<&'a Frame> {
    osd.as_ref().filter(|f| f.until > now).or_else(|| {
        notification
            .as_ref()
            .map(|(_, f)| f)
            .filter(|f| f.until > now)
    })
}

pub async fn present(
    mut notifications: watch::Receiver<Notification>,
    frames: watch::Sender<Option<Frame>>,
) {
    let mut socket = OsdSocket::bind()
        .map_err(|e| eprintln!("[neuzot-notify] OSD unavailable: {e}"))
        .ok();
    let mut osd = None;
    let mut retry = tokio::time::interval(Duration::from_secs(1));
    retry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        let current = visible(&osd, &notifications.borrow_and_update(), Instant::now()).cloned();
        let deadline = current.as_ref().map(|f| f.until);
        frames.send_if_modified(|frame| {
            if *frame == current {
                return false;
            }
            *frame = current;
            true
        });
        tokio::select! {
            _ = retry.tick(), if socket.is_none() => socket = OsdSocket::bind().ok(),
            result = notifications.changed() => if result.is_err() { return; },
            result = async { socket.as_ref().unwrap().receive(&mut osd).await }, if socket.is_some() => {
                if let Err(e) = result {
                    eprintln!("[neuzot-notify] OSD receive failed: {e}");
                    socket = None;
                }
            }
            _ = async { tokio::time::sleep_until(deadline.unwrap().into()).await }, if deadline.is_some() => {}
        }
    }
}

pub fn format_toast_line(rec: &NotificationRecord, lang: neuzot_ui::UiLanguage) -> String {
    let prefix = if rec.urgency >= 2 { "[!] " } else { "" };
    let app = sanitize_single_line(&rec.app_name);
    let summary = sanitize_single_line(&rec.summary);
    let body = sanitize_single_line(&rec.body);

    let text = match (app.is_empty(), summary.is_empty(), body.is_empty()) {
        (_, false, false) => format!("{prefix}{summary} — {body}"),
        (_, false, true) => format!("{prefix}{summary}"),
        (false, true, false) => format!("{prefix}{app}: {body}"),
        (true, true, false) => format!("{prefix}{body}"),
        (false, true, true) => format!("{prefix}{app}"),
        (true, true, true) => format!("{prefix}{}", lang.pick("알림", "Notification")),
    };
    truncate_chars(&text, 120)
}

fn sanitize_single_line(s: &str) -> String {
    s.replace(['\r', '\n', '\t'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osd_wire_format_is_bounded_and_single_line() {
        assert_eq!(parse(b"volume 150"), Some(Content::Volume(150, false)));
        assert_eq!(parse(b"muted 0"), Some(Content::Volume(0, true)));
        assert_eq!(parse(b"brightness 100"), Some(Content::Brightness(100)));
        assert_eq!(parse(b"copy"), Some(Content::Copy));
        assert_eq!(parse("toast ✓".as_bytes()), Some(Content::Copy));
        assert_eq!(parse(b"mic-muted"), Some(Content::Microphone(true)));
        assert_eq!(parse(b"mic-live"), Some(Content::Microphone(false)));
        assert_eq!(parse(b"mic-unknown"), Some(Content::AudioUnknown(true)));
        assert_eq!(parse(b"volume-unknown"), Some(Content::AudioUnknown(false)));
        assert_eq!(
            parse(b"brightness-unknown"),
            Some(Content::BrightnessUnknown)
        );
        assert_eq!(parse(b"korean"), Some(Content::Korean));
        assert_eq!(parse(b"english"), Some(Content::English));
        assert_eq!(
            parse("toast 저장 완료".as_bytes()),
            Some(Content::Toast("저장 완료".into()))
        );
        for bad in [
            "volume 151",
            "muted 256",
            "brightness 101",
            "volume +2",
            "volume 1.0",
            "copy\n",
            "toast a\rb",
            "toast  ",
            "toast a\0b",
            "english 1",
            "unknown",
        ] {
            assert_eq!(parse(bad.as_bytes()), None, "{bad:?}");
        }
        assert_eq!(parse(b"toast \xff"), None);
        let mut packet = format!("toast {}", "a".repeat(MAX_PACKET - 6));
        assert!(parse(packet.as_bytes()).is_some());
        packet.push('b');
        assert_eq!(parse(packet.as_bytes()), None);
    }

    fn socket_dir(name: &str) -> io::Result<PathBuf> {
        use std::os::unix::fs::DirBuilderExt;
        let dir = std::env::temp_dir().join(format!("notify-{name}-{}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
        Ok(dir)
    }

    #[tokio::test]
    async fn burst_keeps_latest_valid_datagram() -> io::Result<()> {
        let dir = socket_dir("burst")?;
        let path = dir.join("neuzot-notify.sock");
        let receiver = OsdSocket::bind_at(path.clone())?;
        let tx = UnixDatagram::unbound()?;
        tx.connect(path)?;
        tx.send(b"volume 40").await?;
        tx.send(b"volume 41").await?;
        tx.send(format!("toast {}", "x".repeat(MAX_PACKET)).as_bytes())
            .await?;
        let mut frame = None;
        receiver.receive(&mut frame).await?;
        assert_eq!(frame.unwrap().content, Content::Volume(41, false));
        drop(receiver);
        fs::remove_dir(dir)
    }

    #[tokio::test]
    async fn only_stale_sockets_are_replaced_and_new_owners_survive_cleanup() -> io::Result<()> {
        let dir = socket_dir("owner")?;
        let path = dir.join("neuzot-notify.sock");
        fs::write(&path, b"keep")?;
        assert!(OsdSocket::bind_at(path.clone()).is_err());
        assert_eq!(fs::read(&path)?, b"keep");
        fs::remove_file(&path)?;
        drop(UnixDatagram::bind(&path)?);
        let first = OsdSocket::bind_at(path.clone())?;
        assert_eq!(fs::metadata(&path)?.mode() & 0o777, 0o600);
        assert!(OsdSocket::bind_at(path.clone()).is_err());
        fs::remove_file(&path)?;
        let next = OsdSocket::bind_at(path.clone())?;
        drop(first);
        assert_eq!(socket_identity(&path)?, next.identity);
        drop(next);
        assert!(!path.exists());
        fs::remove_dir(dir)
    }

    #[test]
    fn clipboard_watcher_does_not_overwrite_or_extend_a_copy_acknowledgement() {
        let now = Instant::now();
        let mut osd = None;
        update_osd(&mut osd, b"copy", now);
        let first = osd.clone();
        update_osd(
            &mut osd,
            "toast ✓".as_bytes(),
            now + Duration::from_millis(5),
        );
        assert_eq!(osd, first);
        update_osd(&mut osd, b"toast Command copied", now);
        let specific = osd.clone();
        update_osd(&mut osd, b"copy", now + Duration::from_millis(10));
        assert_eq!(osd, specific);
        assert_eq!(
            osd.as_ref().unwrap().content,
            Content::Toast("Command copied".into())
        );
        update_osd(&mut osd, b"copy", now + COPY_GRACE);
        assert_eq!(osd.unwrap().content, Content::Copy);
    }

    #[test]
    fn osd_only_restores_unexpired_notifications() {
        let now = Instant::now();
        let osd = Some(Frame {
            content: Content::Copy,
            until: now + Duration::from_secs(1),
        });
        let banner = Frame {
            content: Content::Notification("mail".into()),
            until: now + Duration::from_secs(2),
        };
        let notification = Some((1, banner.clone()));
        assert_eq!(visible(&osd, &notification, now), osd.as_ref());
        assert_eq!(visible(&osd, &None, now), osd.as_ref());
        assert_eq!(
            visible(&osd, &notification, now + Duration::from_secs(1)),
            Some(&banner)
        );
        assert_eq!(visible(&osd, &notification, banner.until), None);
    }

    #[test]
    fn only_empty_notification_uses_shell_language() {
        use neuzot_ui::UiLanguage::{En, Ko};
        let mut item = NotificationRecord::new(1, "".into(), "".into(), "".into(), 1);
        assert_eq!(format_toast_line(&item, Ko), "알림");
        assert_eq!(format_toast_line(&item, En), "Notification");
        item.summary = "저장됨".into();
        assert_eq!(format_toast_line(&item, En), "저장됨");
    }

    #[test]
    fn formats_and_sanitizes_toast_text() {
        let rec = NotificationRecord::new(
            1,
            "Firefox".into(),
            "Download\nComplete".into(),
            "neuzot.iso\tready".into(),
            1,
        );
        assert_eq!(
            format_toast_line(&rec, neuzot_ui::UiLanguage::Ko),
            "Download Complete — neuzot.iso ready"
        );

        let crit = NotificationRecord::new(2, "System".into(), "Low Battery".into(), "".into(), 2);
        assert_eq!(
            format_toast_line(&crit, neuzot_ui::UiLanguage::Ko),
            "[!] Low Battery"
        );
    }
}
