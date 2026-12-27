//! NetworkManager device status and Wi-Fi radio control.

use crate::run_capture;
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkDevice {
    pub device: String,
    pub kind: String,
    pub state: String,
    pub connection: String,
}

pub fn probe() -> (Vec<NetworkDevice>, Option<bool>) {
    let devices = run_capture(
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

    let wifi_enabled = if devices.iter().any(|d| d.kind == "wifi") {
        run_capture("nmcli", &["radio", "wifi"]).map(|s| s.trim().eq_ignore_ascii_case("enabled"))
    } else {
        None
    };
    (devices, wifi_enabled)
}

pub fn set_wifi(enabled: bool) -> bool {
    let arg = if enabled { "on" } else { "off" };
    Command::new("nmcli")
        .args(["radio", "wifi", arg])
        .status()
        .is_ok_and(|s| s.success())
}

fn parse_nmcli_devices(raw: &str) -> Vec<NetworkDevice> {
    let mut devices = Vec::new();
    for line in raw.lines() {
        // Terse output escapes colons and backslashes in every field.
        let mut fields: [String; 4] = Default::default();
        let mut field = 0;
        let mut chars = line.trim().chars().peekable();
        while let Some(ch) = chars.next() {
            match ch {
                ':' if field < 3 => field += 1,
                '\\' => {
                    let escaped = chars.next_if(|&c| matches!(c, ':' | '\\'));
                    fields[field].push(escaped.unwrap_or('\\'));
                }
                _ => fields[field].push(ch),
            }
        }
        let [device, kind, state, connection] = fields;
        if field < 2 || kind == "loopback" {
            continue;
        }
        devices.push(NetworkDevice {
            device,
            kind,
            state,
            connection,
        });
    }
    devices
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn decodes_escaped_separators_and_backslashes() {
        let devices = parse_nmcli_devices(r"wl\:0:wifi:connected:Office\: AP\\5G");
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].device, "wl:0");
        assert_eq!(devices[0].kind, "wifi");
        assert_eq!(devices[0].state, "connected");
        assert_eq!(devices[0].connection, r"Office: AP\5G");
    }

    #[test]
    fn allows_missing_connection_but_skips_incomplete_status() {
        let devices = parse_nmcli_devices("\neth0:ethernet\nwl0:wifi:disconnected\n");
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].device, "wl0");
        assert!(devices[0].connection.is_empty());
    }
}
