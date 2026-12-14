use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::paths;

const O_NONBLOCK: i32 = 0o4000;
const VIA_REPORT_SIZE: usize = 32;
const VIA_CMD_GET_PROTOCOL_VERSION: u8 = 0x01;
const VIA_CMD_GET_LAYER_COUNT: u8 = 0x11;
const VIA_CMD_GET_KEYMAP_BUFFER: u8 = 0x12;

#[derive(Debug, Clone)]
pub struct ViaReadResult {
    pub live: bool,
    pub protocol_version: u16,
    pub layers: Vec<Vec<u16>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ViaCacheFile {
    protocol_version: u16,
    layers: Vec<Vec<u16>>,
}

#[derive(Debug, Deserialize)]
struct QmkKeyboardJson {
    layouts: std::collections::HashMap<String, QmkLayoutDef>,
}

#[derive(Debug, Deserialize)]
struct QmkLayoutDef {
    layout: Vec<QmkLayoutKey>,
}

#[derive(Debug, Deserialize)]
struct QmkLayoutKey {
    matrix: [usize; 2],
}

fn cache_path(keyboard_id: &str) -> PathBuf {
    paths::rice_state_file(&format!("via-cache-{keyboard_id}.json"))
}

/// Loads keycode layers for a VIA-capable keyboard.
///
/// Order: live Raw HID read from EEPROM (updating the on-disk cache on success),
/// then cached EEPROM snapshot if the board is unplugged or busy.
pub fn load_via_layers(
    keyboard_id: &str,
    vendor_hex: &str,
    product_hex: &str,
    layout_json_path: &Path,
) -> Option<ViaReadResult> {
    let vendor = parse_hex_u16(vendor_hex)?;
    let product = parse_hex_u16(product_hex)?;
    let (matrix_rows, matrix_cols, coords) = load_matrix_coords(layout_json_path)?;

    if let Some((protocol_version, layers)) =
        read_live_via_eeprom(vendor, product, matrix_rows, matrix_cols, &coords)
    {
        let cache = ViaCacheFile {
            protocol_version,
            layers: layers.clone(),
        };
        paths::atomic_write_json(&cache_path(keyboard_id), &cache);
        return Some(ViaReadResult {
            live: true,
            protocol_version,
            layers,
        });
    }

    let raw = fs::read_to_string(cache_path(keyboard_id)).ok()?;
    let cache: ViaCacheFile = serde_json::from_str(&raw).ok()?;
    if cache.layers.is_empty() {
        return None;
    }
    Some(ViaReadResult {
        live: false,
        protocol_version: cache.protocol_version,
        layers: cache.layers,
    })
}

fn parse_hex_u16(raw: &str) -> Option<u16> {
    u16::from_str_radix(raw.trim().trim_start_matches("0x"), 16).ok()
}

type MatrixCoords = (usize, usize, Vec<(usize, usize)>);

fn load_matrix_coords(layout_json_path: &Path) -> Option<MatrixCoords> {
    let raw = fs::read_to_string(layout_json_path).ok()?;
    let parsed: QmkKeyboardJson = serde_json::from_str(&raw).ok()?;
    let def = parsed
        .layouts
        .get("LAYOUT")
        .or_else(|| parsed.layouts.values().next())?;
    if def.layout.is_empty() {
        return None;
    }
    let mut max_r = 0usize;
    let mut max_c = 0usize;
    let mut coords = Vec::with_capacity(def.layout.len());
    for k in &def.layout {
        let (r, c) = (k.matrix[0], k.matrix[1]);
        max_r = max_r.max(r);
        max_c = max_c.max(c);
        coords.push((r, c));
    }
    Some((max_r + 1, max_c + 1, coords))
}

fn find_via_hidraw(vendor: u16, product: u16) -> Option<PathBuf> {
    let entries = fs::read_dir("/sys/class/hidraw").ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if !name_str.starts_with("hidraw") {
            continue;
        }
        let dev_dir = entry.path().join("device");
        let Ok(uevent) = fs::read_to_string(dev_dir.join("uevent")) else {
            continue;
        };
        let Some(hid_id) = uevent.lines().find_map(|l| l.strip_prefix("HID_ID=")) else {
            continue;
        };
        let parts: Vec<&str> = hid_id.split(':').collect();
        if parts.len() < 3 {
            continue;
        }
        let v = u16::from_str_radix(parts[1].trim(), 16).ok();
        let p = u16::from_str_radix(parts[2].trim(), 16).ok();
        if v != Some(vendor) || p != Some(product) {
            continue;
        }
        let Ok(rd) = fs::read(dev_dir.join("report_descriptor")) else {
            continue;
        };
        // VIA Raw HID interface: Usage Page 0xFF60 (06 60 ff) + Usage 0x61 (09 61)
        let has_usage_page = rd.windows(3).any(|w| w == [0x06, 0x60, 0xff]);
        let has_usage = rd.windows(2).any(|w| w == [0x09, 0x61]);
        if has_usage_page && has_usage {
            return Some(PathBuf::from(format!("/dev/{name_str}")));
        }
    }
    None
}

fn hid_xfer(file: &mut fs::File, payload: &[u8]) -> Option<[u8; VIA_REPORT_SIZE]> {
    let mut pkt = [0u8; VIA_REPORT_SIZE + 1];
    let n = payload.len().min(VIA_REPORT_SIZE);
    pkt[1..1 + n].copy_from_slice(&payload[..n]);
    file.write_all(&pkt).ok()?;

    let mut resp = [0u8; VIA_REPORT_SIZE];
    let deadline = Instant::now() + Duration::from_millis(400);
    loop {
        match file.read(&mut resp) {
            Ok(read_n) if read_n > 0 => return Some(resp),
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::WouldBlock => {}
            Err(_) => return None,
        }
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(2));
    }
}

static HID_LOCK: Mutex<()> = Mutex::new(());

fn read_live_via_eeprom(
    vendor: u16,
    product: u16,
    matrix_rows: usize,
    matrix_cols: usize,
    coords: &[(usize, usize)],
) -> Option<(u16, Vec<Vec<u16>>)> {
    let _guard = HID_LOCK.lock().ok()?;
    let dev_path = find_via_hidraw(vendor, product)?;
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(O_NONBLOCK)
        .open(dev_path)
        .ok()?;

    let ver_resp = hid_xfer(&mut file, &[VIA_CMD_GET_PROTOCOL_VERSION])?;
    let protocol_version = u16::from_be_bytes([ver_resp[1], ver_resp[2]]);

    let layer_resp = hid_xfer(&mut file, &[VIA_CMD_GET_LAYER_COUNT])?;
    let layer_count = layer_resp[1] as usize;
    if layer_count == 0 || layer_count > 16 {
        return None;
    }

    let total_bytes = layer_count * matrix_rows * matrix_cols * 2;
    let mut buf = Vec::with_capacity(total_bytes);
    let mut offset = 0usize;
    while offset < total_bytes {
        let chunk = (total_bytes - offset).min(28);
        let off_be = (offset as u16).to_be_bytes();
        let resp = hid_xfer(
            &mut file,
            &[VIA_CMD_GET_KEYMAP_BUFFER, off_be[0], off_be[1], chunk as u8],
        )?;
        buf.extend_from_slice(&resp[4..4 + chunk]);
        offset += chunk;
    }

    let mut layers = Vec::with_capacity(layer_count);
    for l in 0..layer_count {
        let mut keys = Vec::with_capacity(coords.len());
        for &(r, c) in coords {
            let idx = ((l * matrix_rows + r) * matrix_cols + c) * 2;
            let kc = if idx + 1 < buf.len() {
                u16::from_be_bytes([buf[idx], buf[idx + 1]])
            } else {
                0
            };
            keys.push(kc);
        }
        layers.push(keys);
    }

    Some((protocol_version, layers))
}

/// Decodes a 16-bit QMK/VIA keycode (QMK v0.22+ / VIA v12) into a concise display label.
pub fn decode_via_keycode(kc: u16) -> String {
    // Basic & media/mouse (0x0000..=0x00FF)
    if kc <= 0x00FF {
        return decode_basic_keycode(kc as u8);
    }

    // QK_MODS (0x0100..=0x1FFF): modified basic keycode
    if (0x0100..=0x1FFF).contains(&kc) {
        let mods = ((kc >> 8) & 0x1F) as u8;
        let base = decode_basic_keycode((kc & 0xFF) as u8);
        let prefix = format_mod_bits(mods);
        return if prefix.is_empty() {
            base
        } else {
            format!("{prefix}+{base}")
        };
    }

    // QK_MOD_TAP (0x2000..=0x3FFF)
    if (0x2000..=0x3FFF).contains(&kc) {
        let mods = ((kc >> 8) & 0x1F) as u8;
        let base = decode_basic_keycode((kc & 0xFF) as u8);
        let m = format_mod_bits(mods);
        return format!("{base}/{m}");
    }

    // QK_LAYER_TAP (0x4000..=0x4FFF)
    if (0x4000..=0x4FFF).contains(&kc) {
        let layer = (kc >> 8) & 0x0F;
        let base = decode_basic_keycode((kc & 0xFF) as u8);
        return format!("{base}/L{layer}");
    }

    // QK_TO / MO / DF / TG / OSL / TT (0x5200..=0x52FF)
    match kc {
        0x5200..=0x521F => return format!("TO({})", kc & 0x1F),
        0x5220..=0x523F => return format!("MO({})", kc & 0x1F),
        0x5240..=0x525F => return format!("DF({})", kc & 0x1F),
        0x5260..=0x527F => return format!("TG({})", kc & 0x1F),
        0x5280..=0x529F => return format!("OSL({})", kc & 0x1F),
        0x52C0..=0x52DF => return format!("TT({})", kc & 0x1F),
        _ => {}
    }

    // RGB Underglow / Matrix (0x7800..=0x783F)
    match kc {
        0x7820 | 0x7800 => return "RGB".to_string(),
        0x7821 | 0x7801 => return "Mod".to_string(),
        0x7822 | 0x7802 => return "Mod-".to_string(),
        0x7823 | 0x7803 => return "H+".to_string(),
        0x7824 | 0x7804 => return "H-".to_string(),
        0x7825 | 0x7805 => return "S+".to_string(),
        0x7826 | 0x7806 => return "S-".to_string(),
        0x7827 | 0x7807 => return "V+".to_string(),
        0x7828 | 0x7808 => return "V-".to_string(),
        0x7829 | 0x7809 => return "Spd+".to_string(),
        0x782A | 0x780A => return "Spd-".to_string(),
        _ => {}
    }

    // Quantum system / magic / tri-layer
    match kc {
        0x7C00 => return "Boot".to_string(),
        0x7C03 => return "EEClr".to_string(),
        0x7C77 => return "TL↓".to_string(),
        0x7C78 => return "TL↑".to_string(),
        0x700B => return "GuiLk".to_string(),
        0x7013 => return "NKRO".to_string(),
        _ => {}
    }

    // Macro (0x7700..=0x77FF)
    if (0x7700..=0x77FF).contains(&kc) {
        return format!("M{}", kc & 0xFF);
    }

    // Board custom keycodes (QK_KB_0 = 0x7E00..=0x7E1F)
    if (0x7E00..=0x7E1F).contains(&kc) {
        let idx = kc - 0x7E00;
        return match idx {
            0 => "BT1".to_string(),
            1 => "BT2".to_string(),
            2 => "BT3".to_string(),
            3 => "2G4".to_string(),
            4 => "USB".to_string(),
            5 => "USB".to_string(),
            7 => "Bat".to_string(),
            9 => "Fn".to_string(),
            _ => format!("KB{idx}"),
        };
    }

    format!("0x{kc:04X}")
}

fn format_mod_bits(mods: u8) -> String {
    let mut parts = Vec::new();
    if mods & 0x01 != 0 {
        parts.push("Ctl");
    }
    if mods & 0x02 != 0 {
        parts.push("Sft");
    }
    if mods & 0x04 != 0 {
        parts.push("Alt");
    }
    if mods & 0x08 != 0 {
        parts.push("Gui");
    }
    parts.join("+")
}

fn decode_basic_keycode(kc: u8) -> String {
    match kc {
        0x00 => "·".to_string(),
        0x01 => "▽".to_string(),
        0x04..=0x1D => ((b'A' + (kc - 0x04)) as char).to_string(),
        0x1E..=0x26 => ((b'1' + (kc - 0x1E)) as char).to_string(),
        0x27 => "0".to_string(),
        0x28 => "Ent".to_string(),
        0x29 => "Esc".to_string(),
        0x2A => "Bsp".to_string(),
        0x2B => "Tab".to_string(),
        0x2C => "Spc".to_string(),
        0x2D => "-".to_string(),
        0x2E => "=".to_string(),
        0x2F => "[".to_string(),
        0x30 => "]".to_string(),
        0x31 => "\\".to_string(),
        0x33 => ";".to_string(),
        0x34 => "'".to_string(),
        0x35 => "`".to_string(),
        0x36 => ",".to_string(),
        0x37 => ".".to_string(),
        0x38 => "/".to_string(),
        0x39 => "Caps".to_string(),
        0x3A..=0x45 => format!("F{}", kc - 0x3A + 1),
        0x46 => "PrtSc".to_string(),
        0x47 => "ScrLk".to_string(),
        0x48 => "Pause".to_string(),
        0x49 => "Ins".to_string(),
        0x4A => "Hom".to_string(),
        0x4B => "PgU".to_string(),
        0x4C => "Del".to_string(),
        0x4D => "End".to_string(),
        0x4E => "PgD".to_string(),
        0x4F => "→".to_string(),
        0x50 => "←".to_string(),
        0x51 => "↓".to_string(),
        0x52 => "↑".to_string(),
        0x68..=0x73 => format!("F{}", kc - 0x68 + 13),
        0x90 => "한영".to_string(),
        0xA8 => "Mute".to_string(),
        0xA9 => "Vol+".to_string(),
        0xAA => "Vol-".to_string(),
        0xAB => "Next".to_string(),
        0xAC => "Prev".to_string(),
        0xAE => "Play".to_string(),
        0xB6 => "Back".to_string(),
        0xB7 => "Fwd".to_string(),
        0xCD => "M↑".to_string(),
        0xCE => "M↓".to_string(),
        0xCF => "M←".to_string(),
        0xD0 => "M→".to_string(),
        0xD1 => "LMB".to_string(),
        0xD2 => "RMB".to_string(),
        0xD3 => "MMB".to_string(),
        0xD4 => "MB4".to_string(),
        0xD5 => "MB5".to_string(),
        0xD9 => "Wh↑".to_string(),
        0xDA => "Wh↓".to_string(),
        0xE0 => "Ctl".to_string(),
        0xE1 => "Sft".to_string(),
        0xE2 => "Alt".to_string(),
        0xE3 => "LGui".to_string(),
        0xE4 => "RCtl".to_string(),
        0xE5 => "RSft".to_string(),
        0xE6 => "RAlt".to_string(),
        0xE7 => "RGui".to_string(),
        _ => format!("0x{kc:02X}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_via_keycode_handles_basic_quantum_and_layer_ops() {
        assert_eq!(decode_via_keycode(0x0004), "A");
        assert_eq!(decode_via_keycode(0x0029), "Esc");
        assert_eq!(decode_via_keycode(0x0068), "F13");
        assert_eq!(decode_via_keycode(0x0090), "한영");
        assert_eq!(decode_via_keycode(0x5202), "TO(2)");
        assert_eq!(decode_via_keycode(0x5221), "MO(1)");
        assert_eq!(decode_via_keycode(0x7820), "RGB");
        assert_eq!(decode_via_keycode(0x7C78), "TL↑");
    }
}
