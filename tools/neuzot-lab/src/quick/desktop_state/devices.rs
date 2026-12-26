use super::{appearance::pixels, capture, drawer_ipc, expect_view, wait};
use crate::output;
use anyhow::{Result, ensure};
use serde_json::json;
use std::{
    env, fs,
    io::ErrorKind,
    os::unix::{fs::PermissionsExt, net::UnixDatagram},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

pub(super) fn setup(runtime: &Path) -> Result<String> {
    let bin = runtime.join("hardware");
    fs::create_dir(&bin)?;
    for tool in ["wpctl", "brightnessctl"] {
        let path = bin.join(tool);
        fs::write(&path, include_str!("hardware.py"))?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    fs::write(bin.join("levels"), "40 0 0 50")?;
    fs::write(bin.join("writes"), "")?;
    Ok(format!("{}:{}", bin.display(), env::var("PATH")?))
}

// Check datagrams before notification coalescing can hide duplicate OSD requests.
pub(super) struct Hardware {
    dir: PathBuf,
    osd: UnixDatagram,
    writes: Vec<&'static str>,
}

impl Hardware {
    pub(super) fn listen(runtime: &Path) -> Result<Self> {
        let endpoint = runtime.join("neuzot-notify.sock");
        if endpoint.exists() {
            fs::remove_file(&endpoint)?;
        }
        let osd = UnixDatagram::bind(endpoint)?;
        Ok(Self {
            dir: runtime.join("hardware"),
            osd,
            writes: Vec::new(),
        })
    }

    fn confirm(&mut self, command: &'static str, packet: &str) -> Result<()> {
        self.osd.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut data = [0; 256];
        let n = self.osd.recv(&mut data)?;
        ensure!(
            &data[..n] == packet.as_bytes(),
            "unexpected OSD for {command}"
        );
        self.writes.push(command);
        self.check_writes()?;
        println!("PASS one write for {command}, OSD {packet}");
        Ok(())
    }

    fn check_writes(&self) -> Result<()> {
        let log = fs::read_to_string(self.dir.join("writes"))?;
        ensure!(
            log.lines().eq(self.writes.iter().copied()),
            "unexpected device writes: {log}"
        );
        Ok(())
    }

    pub(super) fn quiet(&self) -> Result<()> {
        self.osd
            .set_read_timeout(Some(Duration::from_millis(300)))?;
        let mut buf = [0; 256];
        loop {
            match self.osd.recv(&mut buf) {
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => break,
                Ok(n) if &buf[..n] == b"copy" => continue,
                _ => anyhow::bail!("duplicate or unsolicited OSD"),
            }
        }
        self.check_writes()
    }

    pub(super) fn set(&self, levels: &str) -> Result<()> {
        let tmp = self.dir.join("external");
        fs::write(&tmp, levels)?;
        fs::rename(tmp, self.dir.join("levels"))?;
        Ok(())
    }

    pub(super) fn test(&mut self, path: &Path, socket: &str) -> Result<()> {
        levels(path, 40, false, false, 50)?;
        drawer_ipc(path, "volume up")?;
        self.confirm(
            "wpctl set-volume -l 1.0 @DEFAULT_AUDIO_SINK@ 5%+",
            "volume 45",
        )?;
        levels(path, 45, false, false, 50)?;
        drawer_ipc(path, "volume mic-mute")?;
        self.confirm("wpctl set-mute @DEFAULT_AUDIO_SOURCE@ toggle", "mic-muted")?;
        levels(path, 45, false, true, 50)?;
        drawer_ipc(path, "brightness up")?;
        self.confirm("brightnessctl -c backlight set +5%", "brightness 55")?;
        levels(path, 45, false, true, 55)?;

        drawer_ipc(path, "control audio")?;
        expect_view(path, "control center", |v| v["control"] == true)?;
        output(Command::new("xdotool").args(["key", "Right"]))?;
        self.confirm("wpctl set-volume -l 1.25 7 5%+", "volume 50")?;
        levels(path, 50, false, true, 55)?;
        output(Command::new("xdotool").args(["key", "m"]))?;
        self.confirm("wpctl set-mute 7 toggle", "muted 50")?;
        levels(path, 50, true, true, 55)?;
        capture(socket, "audio")?;
        drawer_ipc(path, "control display")?;
        output(Command::new("xdotool").args(["key", "minus"]))?;
        self.confirm("brightnessctl -c backlight set 5%-", "brightness 50")?;
        levels(path, 50, true, true, 50)?;
        // The nested display name occupies the first line. Compare only
        // the brightness label on the second line, above the buttons.
        let label = || pixels(socket, "128,365 160x22", 160 * 22);
        let initial = label()?;
        self.set("0 0 0 0")?;
        levels(path, 0, false, false, 0)?;
        let zero = wait("zero brightness label", || {
            let image = label()?;
            Ok((image != initial).then_some(image))
        })?;
        capture(socket, "zero")?;
        fs::remove_file(self.dir.join("levels"))?;
        expect_view(path, "devices absent", |v| {
            v["sinks"] == json!([]) && v["sources"] == json!([]) && v["brightness"].is_null()
        })?;
        wait("missing brightness label", || {
            let image = label()?;
            Ok((image != zero && image != initial).then_some(()))
        })?;
        capture(socket, "absent")?;
        self.set("70 0 0 30")?;
        levels(path, 70, false, false, 30)?;
        drawer_ipc(path, "control close")?;
        self.quiet()?;
        println!("PASS shortcuts, control center, external change, zero and no devices");
        Ok(())
    }

    pub(super) fn offline(&mut self, path: &Path) -> Result<()> {
        drawer_ipc(path, "volume down")?;
        self.confirm("wpctl set-volume @DEFAULT_AUDIO_SINK@ 5%-", "volume 65")?;
        drawer_ipc(path, "brightness up")?;
        self.confirm("brightnessctl -c backlight set +5%", "brightness 35")?;
        self.set("12 1 1 77")
    }
}

pub(super) fn levels(
    path: &Path,
    volume: i32,
    muted: bool,
    mic: bool,
    brightness: i32,
) -> Result<()> {
    expect_view(path, "confirmed device levels", |v| {
        let sink = &v["sinks"][0];
        let source = &v["sources"][0];
        sink[0] == 7
            && sink[1]
                .as_f64()
                .is_some_and(|n| (n * 100.).round() as i32 == volume)
            && sink[2] == muted
            && sink[3] == true
            && source[0] == 8
            && source[2] == mic
            && v["brightness"] == brightness
    })
}
