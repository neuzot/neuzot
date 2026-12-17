//! The drawer controls devices and sends display-only updates to neuzot-notify.
use std::io;
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};

const MAX_PACKET: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsdKind {
    Sink,
    Source,
    Brightness,
}

#[derive(Debug, Clone, Copy)]
pub struct VolumeInfo {
    pub kind: OsdKind,
    pub level: f32,
    pub muted: bool,
    pub unavailable: bool,
}

fn level_packet(info: VolumeInfo) -> String {
    let percent = (info.level * 100.0).round() as u8;
    match (info.kind, info.unavailable, info.muted) {
        (OsdKind::Source, true, _) => "mic-unknown".into(),
        (OsdKind::Sink, true, _) => "volume-unknown".into(),
        (OsdKind::Brightness, true, _) => "brightness-unknown".into(),
        (OsdKind::Brightness, _, _) => format!("brightness {percent}"),
        (OsdKind::Source, _, true) => "mic-muted".into(),
        (OsdKind::Source, _, false) => "mic-live".into(),
        (OsdKind::Sink, _, true) => format!("muted {percent}"),
        (OsdKind::Sink, _, false) => format!("volume {percent}"),
    }
}

pub fn report(info: VolumeInfo) {
    // A missing or full socket must never block or replay a device mutation.
    let _ = send(&level_packet(info));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LevelAction {
    VolumeUp,
    VolumeDown,
    Mute,
    MicMute,
    VolumeShow,
    BrightnessUp,
    BrightnessDown,
    BrightnessShow,
}

fn send_to(dir: &Path, packet: &str) -> io::Result<()> {
    let socket = UnixDatagram::unbound()?;
    socket.set_nonblocking(true)?;
    socket.send_to(packet.as_bytes(), dir.join("neuzot-notify.sock"))?;
    Ok(())
}

fn send(packet: &str) -> io::Result<()> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "missing or invalid XDG_RUNTIME_DIR",
            )
        })?;
    send_to(&dir, packet)
}

fn toast_packet(text: &str) -> String {
    let text = text.replace(
        |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'),
        " ",
    );
    let text = text.trim();
    if text.is_empty() || text == "✓" {
        return "copy".into();
    }
    let end = text.floor_char_boundary(MAX_PACKET - "toast ".len());
    format!("toast {}", &text[..end])
}

pub fn toast(text: &str) -> io::Result<()> {
    send(&toast_packet(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_confirmed_levels_and_unknown_states_separately() {
        use OsdKind::*;
        for (kind, muted, unavailable, expected) in [
            (Sink, false, false, "volume 42"),
            (Sink, true, false, "muted 42"),
            (Source, true, false, "mic-muted"),
            (Source, false, false, "mic-live"),
            (Brightness, false, false, "brightness 42"),
            (Sink, false, true, "volume-unknown"),
            (Source, false, true, "mic-unknown"),
            (Brightness, false, true, "brightness-unknown"),
        ] {
            assert_eq!(
                level_packet(VolumeInfo {
                    kind,
                    level: 0.42,
                    muted,
                    unavailable
                }),
                expected
            );
        }
    }

    #[test]
    fn toast_preserves_text_and_bounds_utf8() {
        assert_eq!(toast_packet("✓"), "copy");
        assert_eq!(toast_packet("✓ 복사됨"), "toast ✓ 복사됨");
        assert_eq!(
            toast_packet("  복사\t완료\u{2028}ABC\n"),
            "toast 복사 완료 ABC"
        );
        let packet = toast_packet(&"가".repeat(MAX_PACKET));
        assert!(packet.len() <= MAX_PACKET && packet.ends_with('가'));
    }

    #[test]
    fn sends_one_datagram_and_tolerates_missing_receiver() {
        use std::os::unix::fs::DirBuilderExt;
        let dir = std::env::temp_dir().join(format!("drawer-osd-{}", std::process::id()));
        std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        assert!(send_to(&dir, "volume 1").is_err());
        let path = dir.join("neuzot-notify.sock");
        let receiver = UnixDatagram::bind(&path).unwrap();
        receiver.set_nonblocking(true).unwrap();
        send_to(&dir, "muted 42").unwrap();
        let mut buf = [0; MAX_PACKET];
        let n = receiver.recv(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"muted 42");
        assert_eq!(
            receiver.recv(&mut buf).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
