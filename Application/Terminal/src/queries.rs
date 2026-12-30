
/// Scans PTY output for standard terminal capability/status queries (`DA1`,
/// `DA2`, `DSR`) and emits ANSI responses so shells like Fish 4.x don't stall
/// waiting for the probe timeout on startup.
#[derive(Default)]
pub(super) struct PtyQueryScanner {
    carry: Vec<u8>,
}

/// Extracts OSC 52 clipboard writes emitted by terminal applications. The VT
/// screen parser intentionally ignores OSC 52, so handle it beside parsing and
/// forward decoded text to the owning Wayland client.
#[derive(Default)]
pub(super) struct Osc52Scanner {
    carry: Vec<u8>,
}

impl Osc52Scanner {
    pub(super) fn scan(&mut self, chunk: &[u8]) -> Vec<String> {
        const PREFIX: &[u8] = b"\x1b]52;";
        const MAX_SEQUENCE: usize = 4 * 1024 * 1024;
        let mut data = std::mem::take(&mut self.carry);
        data.extend_from_slice(chunk);
        let mut found = Vec::new();
        let mut cursor = 0;

        while cursor < data.len() {
            let Some(relative) = data[cursor..]
                .windows(PREFIX.len())
                .position(|window| window == PREFIX)
            else {
                let tail_len = (1..PREFIX.len())
                    .rev()
                    .find(|&len| data.ends_with(&PREFIX[..len]))
                    .unwrap_or(0);
                if tail_len > 0 {
                    self.carry.extend_from_slice(&data[data.len() - tail_len..]);
                }
                break;
            };
            let start = cursor + relative;
            let payload_start = start + PREFIX.len();
            let mut end = None;
            let mut terminator_len = 0;
            let mut i = payload_start;
            while i < data.len() {
                if data[i] == 0x07 {
                    end = Some(i);
                    terminator_len = 1;
                    break;
                }
                if data[i] == 0x1b && data.get(i + 1) == Some(&b'\\') {
                    end = Some(i);
                    terminator_len = 2;
                    break;
                }
                i += 1;
            }
            let Some(end) = end else {
                if data.len() - start <= MAX_SEQUENCE {
                    self.carry.extend_from_slice(&data[start..]);
                }
                break;
            };

            let body = &data[payload_start..end];
            if let Some(separator) = body.iter().position(|&byte| byte == b';') {
                let encoded = &body[separator + 1..];
                // Empty payloads clear the clipboard and '?' requests a read.
                // Ignore both so a terminal selection cannot erase existing text.
                if !encoded.is_empty()
                    && encoded != b"?"
                    && let Some(decoded) = decode_osc52_base64(encoded)
                    && let Ok(text) = String::from_utf8(decoded)
                {
                    found.push(text);
                }
            }
            cursor = end + terminator_len;
        }
        found
    }
}

fn decode_osc52_base64(input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u8;
    let mut padding = false;
    for &byte in input {
        if byte == b'=' {
            padding = true;
            continue;
        }
        if padding {
            return None;
        }
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    if bits == 6 || acc != 0 {
        return None;
    }
    Some(out)
}

impl PtyQueryScanner {
    pub(super) fn scan(&mut self, chunk: &[u8], cursor_pos: (u16, u16)) -> Vec<u8> {
        const MAX_CARRY: usize = 6;
        let mut combined = Vec::with_capacity(self.carry.len() + chunk.len());
        combined.extend_from_slice(&self.carry);
        combined.extend_from_slice(chunk);
        self.carry.clear();

        let mut replies = Vec::new();
        let mut i = 0;
        let len = combined.len();

        while i < len {
            if combined[i] != 0x1b {
                i += 1;
                continue;
            }
            let rem = &combined[i..];
            if rem.len() < 2 {
                self.carry.extend_from_slice(rem);
                break;
            }
            if rem[1] != b'[' {
                i += 2;
                continue;
            }
            if rem.len() < 3 {
                self.carry.extend_from_slice(rem);
                break;
            }

            if rem.starts_with(b"\x1b[c") {
                replies.extend_from_slice(b"\x1b[?62;22c");
                i += 3;
            } else if rem.starts_with(b"\x1b[0c") {
                replies.extend_from_slice(b"\x1b[?62;22c");
                i += 4;
            } else if rem.starts_with(b"\x1b[>c") {
                replies.extend_from_slice(b"\x1b[>0;10;1c");
                i += 4;
            } else if rem.starts_with(b"\x1b[>0c") {
                replies.extend_from_slice(b"\x1b[>0;10;1c");
                i += 5;
            } else if rem.starts_with(b"\x1b[5n") {
                replies.extend_from_slice(b"\x1b[0n");
                i += 4;
            } else if rem.starts_with(b"\x1b[6n") {
                let reply = format!("\x1b[{};{}R", cursor_pos.0 + 1, cursor_pos.1 + 1);
                replies.extend_from_slice(reply.as_bytes());
                i += 4;
            } else if rem.len() <= MAX_CARRY
                && (b"\x1b[0c".starts_with(rem)
                    || b"\x1b[>0c".starts_with(rem)
                    || b"\x1b[>c".starts_with(rem)
                    || b"\x1b[5n".starts_with(rem)
                    || b"\x1b[6n".starts_with(rem))
            {
                self.carry.extend_from_slice(rem);
                break;
            } else {
                i += 2;
            }
        }

        replies
    }
}
