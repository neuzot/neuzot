//! Linux terminal input encoding shared by native hosts.

pub fn mouse_sgr(button: u8, col: u16, row: u16, pressed: bool) -> Vec<u8> {
    let suffix = if pressed { 'M' } else { 'm' };
    format!("\x1b[<{};{};{}{}", button, u32::from(col) + 1, u32::from(row) + 1, suffix).into_bytes()
}

/// Convert a Linux evdev keycode + modifier state into VT100/ANSI byte sequences.
pub fn evdev_to_pty_bytes(
    key: u32,
    ctrl: bool,
    shift: bool,
    alt: bool,
    app_cursor: bool,
    ascii: Option<char>,
) -> Option<Vec<u8>> {
    // Special navigation & editing keys
    let special: Option<&[u8]> = match key {
        1 => Some(b"\x1b"),                                        // Esc
        14 => Some(if ctrl {
            b"\x17"
        } else if alt {
            b"\x1b\x7f"
        } else {
            b"\x7f"
        }),                                                        // Backspace / Ctrl+BS / Alt+BS
        15 => Some(if shift { b"\x1b[Z" } else { b"\t" }),         // Tab / Shift+Tab
        28 | 96 => Some(if shift { b"\x1b[13;2u" } else { b"\r" }),// Enter / Shift+Enter
        102 => Some(b"\x1b[H"),                                    // Home
        103 => Some(if app_cursor { b"\x1bOA" } else { b"\x1b[A" }), // Up
        104 => Some(b"\x1b[5~"),                                   // PageUp
        105 => Some(if app_cursor { b"\x1bOD" } else { b"\x1b[D" }), // Left
        106 => Some(if app_cursor { b"\x1bOC" } else { b"\x1b[C" }), // Right
        107 => Some(b"\x1b[F"),                                    // End
        108 => Some(if app_cursor { b"\x1bOB" } else { b"\x1b[B" }), // Down
        109 => Some(b"\x1b[6~"),                                   // PageDown
        110 => Some(b"\x1b[2~"),                                   // Insert
        111 => Some(if ctrl { b"\x1b[3;5~" } else { b"\x1b[3~" }), // Delete / Ctrl+Del
        59 => Some(b"\x1bOP"),                                     // F1
        60 => Some(b"\x1bOQ"),                                     // F2
        61 => Some(b"\x1bOR"),                                     // F3
        62 => Some(b"\x1bOS"),                                     // F4
        63 => Some(b"\x1b[15~"),                                   // F5
        64 => Some(b"\x1b[17~"),                                   // F6
        65 => Some(b"\x1b[18~"),                                   // F7
        66 => Some(b"\x1b[19~"),                                   // F8
        67 => Some(b"\x1b[20~"),                                   // F9
        68 => Some(b"\x1b[21~"),                                   // F10
        87 => Some(b"\x1b[23~"),                                   // F11
        88 => Some(b"\x1b[24~"),                                   // F12
        _ => None,
    };

    if let Some(seq) = special {
        let mod_code: u8 = 1 + (shift as u8) + ((alt as u8) * 2) + ((ctrl as u8) * 4);
        if mod_code > 1 && matches!(key, 102 | 103 | 105 | 106 | 107 | 108) {
            let suffix = match key {
                102 => b'H',
                103 => b'A',
                105 => b'D',
                106 => b'C',
                107 => b'F',
                _ => b'B',
            };
            return Some(format!("\x1b[1;{mod_code}{}", suffix as char).into_bytes());
        }
        return Some(seq.to_vec());
    }

    let ch = ascii?;
    if ctrl {
        // Ctrl+Shift+- (Ctrl+_) -> 0x1F (Undo)
        if ch == '_' || ch == '-' {
            return Some(vec![0x1f]);
        }
        if ch == ' ' {
            return Some(vec![0x00]);
        }
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_lowercase() {
            let code = (lower as u8) - b'a' + 1;
            return Some(if alt { vec![0x1b, code] } else { vec![code] });
        }
        match ch {
            '[' | '{' => return Some(vec![0x1b]),
            '\\' | '|' => return Some(vec![0x1c]),
            ']' | '}' => return Some(vec![0x1d]),
            '^' | '6' => return Some(vec![0x1e]),
            _ => {}
        }
    }

    let mut out = Vec::with_capacity(5);
    if alt {
        out.push(0x1b);
    }
    let mut tmp = [0u8; 4];
    out.extend_from_slice(ch.encode_utf8(&mut tmp).as_bytes());
    Some(out)
}
