//! BlueZ adapter and paired-device control.

use crate::run_capture;
use std::process::Command;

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

pub fn probe() -> BluetoothSnapshot {
    let has_adapter = std::fs::read_dir("/sys/class/bluetooth")
        .ok()
        .is_some_and(|mut it| it.next().is_some());
    if !has_adapter {
        return BluetoothSnapshot::default();
    }

    let show = run_capture("timeout", &["1.5s", "bluetoothctl", "show"]).unwrap_or_default();
    let connected = run_capture("timeout", &["1.5s", "bluetoothctl", "devices", "Connected"])
        .unwrap_or_default();
    let paired =
        run_capture("timeout", &["1.5s", "bluetoothctl", "devices", "Paired"]).unwrap_or_default();
    parse_adapter(&show, &connected, &paired)
}

pub fn set_power(enabled: bool) -> bool {
    let arg = if enabled { "on" } else { "off" };
    Command::new("timeout")
        .args(["1.5s", "bluetoothctl", "power", arg])
        .status()
        .is_ok_and(|s| s.success())
}

pub fn set_connected(mac: &str, connect: bool) -> bool {
    let verb = if connect { "connect" } else { "disconnect" };
    Command::new("timeout")
        .args(["4s", "bluetoothctl", verb, mac])
        .status()
        .is_ok_and(|s| s.success())
}

fn parse_adapter(show: &str, connected: &str, paired: &str) -> BluetoothSnapshot {
    let powered = show.lines().any(|line| line.trim() == "Powered: yes");
    let connected_macs: Vec<_> = connected
        .lines()
        .filter_map(|line| line.strip_prefix("Device ")?.split_whitespace().next())
        .collect();

    let mut devices = Vec::new();
    for line in paired.lines() {
        let Some(rest) = line.strip_prefix("Device ") else {
            continue;
        };
        let (mac, name) = rest.split_once(' ').unwrap_or((rest, rest));
        devices.push(BluetoothDevice {
            mac: mac.to_string(),
            name: name.trim().to_string(),
            connected: connected_macs.iter().any(|m| m.eq_ignore_ascii_case(mac)),
        });
    }
    devices.sort_by_key(|d| !d.connected);

    BluetoothSnapshot {
        adapter_present: true,
        powered,
        devices,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_paired_devices_with_connected_devices_first() {
        let snapshot = parse_adapter(
            "Controller AA:00:00:00:00:01\n\tPowered: yes\n",
            "Device ab:00:00:00:00:02 Other name\nDevice AB:00:00:00:00:03 Unpaired",
            "Device AB:00:00:00:00:01\nDevice AB:00:00:00:00:02 My Headset\n",
        );
        assert!(snapshot.adapter_present && snapshot.powered);
        assert_eq!(snapshot.devices.len(), 2);
        let headset = &snapshot.devices[0];
        assert_eq!(headset.mac, "AB:00:00:00:00:02");
        assert_eq!(headset.name, "My Headset");
        assert!(headset.connected);
        assert_eq!(snapshot.devices[1].name, "AB:00:00:00:00:01");
        assert!(!snapshot.devices[1].connected);
    }

    #[test]
    fn adapter_presence_is_independent_of_power_and_device_list() {
        let snapshot = parse_adapter("Powered: no", "", "No default controller available");
        assert!(snapshot.adapter_present);
        assert!(!snapshot.powered);
        assert!(snapshot.devices.is_empty());
        assert!(!BluetoothSnapshot::default().adapter_present);
    }
}
