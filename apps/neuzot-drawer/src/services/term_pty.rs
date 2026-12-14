//! Embedded PTY + VT100 terminal backend for the Neuzot drawer Term tab.
//!
//! Spawns the user's shell (`fish` by default) lazily inside a real PTY,
//! streams output on a dedicated reader thread into a `vt100::Parser`, and
//! wakes the `calloop` event loop via `channel::Sender<TermEvent>` whenever
//! screen contents change.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread;

use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use smithay_client_toolkit::reexports::calloop::channel;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TermEvent {
    Output,
    Exited,
    Clipboard(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermCellRun {
    pub text: String,
    pub fg: [u8; 3],
    pub bg: Option<[u8; 3]>,
    pub bold: bool,
    pub is_wide: bool,
    pub start_col: u16,
    pub width_cols: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermRowSnapshot {
    pub runs: Vec<TermCellRun>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermSnapshot {
    pub cols: u16,
    pub rows: u16,
    pub cursor_row: u16,
    pub cursor_col: u16,
    pub cursor_visible: bool,
    pub alt_screen: bool,
    pub app_cursor: bool,
    pub mouse_reporting: bool,
    pub mouse_drag: bool,
    pub scrollback: usize,
    pub alive: bool,
    pub sessions: Vec<(String, bool)>,
    pub active_session: usize,
    pub lines: Vec<TermRowSnapshot>,
}

impl Default for TermSnapshot {
    fn default() -> Self {
        Self {
            cols: 80,
            rows: 24,
            cursor_row: 0,
            cursor_col: 0,
            cursor_visible: true,
            alt_screen: false,
            app_cursor: false,
            mouse_reporting: false,
            mouse_drag: false,
            scrollback: 0,
            alive: false,
            sessions: Vec::new(),
            active_session: 0,
            lines: Vec::new(),
        }
    }
}

struct ActivePty {
    master: Box<dyn MasterPty + Send>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    alive: Arc<AtomicBool>,
}

struct TermSession {
    title: String,
    cwd: Option<PathBuf>,
    parser: Arc<Mutex<vt100::Parser>>,
    active: Option<ActivePty>,
}

impl TermSession {
    fn new(title: String, rows: u16, cols: u16) -> Self {
        Self {
            title,
            cwd: None,
            parser: Arc::new(Mutex::new(vt100::Parser::new(rows, cols, 2000))),
            active: None,
        }
    }

    fn is_alive(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.alive.load(Ordering::Relaxed))
    }
}

const MAX_TERM_SESSIONS: usize = 5;

pub struct TermPtyService {
    event_tx: channel::Sender<TermEvent>,
    sessions: Vec<TermSession>,
    active_idx: usize,
    next_id: usize,
    input_epoch: u64,
    cols: u16,
    rows: u16,
}

impl TermPtyService {
    pub fn new(event_tx: channel::Sender<TermEvent>) -> Self {
        Self {
            event_tx,
            sessions: vec![TermSession::new("PS 1".to_string(), 24, 80)],
            active_idx: 0,
            next_id: 2,
            input_epoch: 0,
            cols: 80,
            rows: 24,
        }
    }

    pub fn input_epoch(&self) -> Option<u64> {
        self.is_alive().then_some(self.input_epoch)
    }

    fn current(&self) -> &TermSession {
        &self.sessions[self.active_idx.min(self.sessions.len() - 1)]
    }

    fn current_mut(&mut self) -> &mut TermSession {
        let idx = self.active_idx.min(self.sessions.len() - 1);
        &mut self.sessions[idx]
    }

    pub fn is_alive(&self) -> bool {
        self.current().is_alive()
    }

    pub fn ensure_started(&mut self, cols: u16, rows: u16) {
        if self.is_alive() {
            self.resize(cols, rows);
            return;
        }
        self.spawn_shell_in(self.active_idx, cols, rows);
    }

    pub fn restart(&mut self, cols: u16, rows: u16) {
        let idx = self.active_idx;
        self.sessions[idx].active = None;
        self.spawn_shell_in(idx, cols, rows);
    }

    pub fn new_session(&mut self, cols: u16, rows: u16, cwd: Option<PathBuf>) -> bool {
        if self.sessions.len() >= MAX_TERM_SESSIONS {
            return false;
        }
        // The initial slot is lazy. Never send a shell command into a live PTY.
        let previous = self.active_idx;
        let reuse = cwd.is_some() && self.sessions.len() == 1 && self.current().active.is_none();
        if !reuse {
            let title = format!("PS {}", self.next_id);
            self.next_id += 1;
            self.sessions.push(TermSession::new(title, rows.clamp(6, 120), cols.clamp(20, 240)));
            self.active_idx = self.sessions.len() - 1;
        }
        self.current_mut().cwd = cwd;
        self.spawn_shell_in(self.active_idx, cols, rows);
        if self.current().active.is_some() {
            return true;
        }
        if reuse {
            self.current_mut().cwd = None;
        } else {
            self.sessions.pop();
            self.active_idx = previous;
        }
        false
    }

    pub fn select_session(&mut self, idx: usize, cols: u16, rows: u16) {
        if idx < self.sessions.len() {
            self.input_epoch = self.input_epoch.wrapping_add(1);
            self.active_idx = idx;
            self.ensure_started(cols, rows);
        }
    }

    pub fn close_session(&mut self, idx: usize, cols: u16, rows: u16) {
        if idx >= self.sessions.len() {
            return;
        }
        if self.sessions.len() == 1 {
            self.restart(cols, rows);
            return;
        }
        self.input_epoch = self.input_epoch.wrapping_add(1);
        self.sessions.remove(idx);
        if self.active_idx >= self.sessions.len() {
            self.active_idx = self.sessions.len() - 1;
        } else if idx < self.active_idx {
            self.active_idx -= 1;
        }
        self.ensure_started(cols, rows);
    }

    fn spawn_shell_in(&mut self, idx: usize, cols: u16, rows: u16) {
        self.input_epoch = self.input_epoch.wrapping_add(1);
        let cols = cols.clamp(20, 240);
        let rows = rows.clamp(6, 120);
        self.cols = cols;
        self.rows = rows;

        let pty_system = native_pty_system();
        let Ok(pair) = pty_system.openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        }) else {
            return;
        };

        let shell = std::env::var("SHELL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "/usr/bin/fish".to_string());
        let mut cmd = CommandBuilder::new(&shell);
        if shell.ends_with("/fish") || shell == "fish" {
            cmd.arg("--init-command");
            cmd.arg(
                "function fish_greeting; \
                 set_color brcyan; echo 'Neuzot PowerShell (Fish)'; \
                 set_color brblack; echo 'Drag/Right-Click copy·paste · Ctrl+C/V · Shift+PgUp/Dn scroll'; \
                 set_color normal; end",
            );
        }
        if let Some(dir) = &self.sessions[idx].cwd {
            // CommandBuilder would silently substitute HOME for a missing directory.
            if !dir.is_dir() {
                return;
            }
            cmd.cwd(dir);
            cmd.env("PWD", dir);
        } else if let Ok(home) = std::env::var("HOME") {
            cmd.cwd(home);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("NEUZOT_DRAWER_TERM", "1");

        let Ok(mut child) = pair.slave.spawn_command(cmd) else {
            return;
        };
        drop(pair.slave);

        let Ok(mut reader) = pair.master.try_clone_reader() else {
            return;
        };
        let Ok(writer) = pair.master.take_writer() else {
            return;
        };
        let writer = Arc::new(Mutex::new(writer));
        let writer_reader = Arc::clone(&writer);

        let parser = Arc::new(Mutex::new(vt100::Parser::new(rows, cols, 2000)));
        self.sessions[idx].parser = Arc::clone(&parser);

        let alive = Arc::new(AtomicBool::new(true));
        let alive_reader = Arc::clone(&alive);
        let tx = self.event_tx.clone();

        thread::Builder::new()
            .name("neuzot-term-pty".into())
            .spawn(move || {
                let mut buf = [0u8; 4096];
                let mut query_scanner = PtyQueryScanner::default();
                let mut osc52_scanner = Osc52Scanner::default();
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let chunk = &buf[..n];
                            for text in osc52_scanner.scan(chunk) {
                                let _ = tx.send(TermEvent::Clipboard(text));
                            }
                            let cursor_pos = if let Ok(mut p) = parser.lock() {
                                p.process(chunk);
                                p.screen().cursor_position()
                            } else {
                                (0, 0)
                            };
                            let replies = query_scanner.scan(chunk, cursor_pos);
                            if !replies.is_empty()
                                && let Ok(mut w) = writer_reader.lock()
                            {
                                let _ = w.write_all(&replies);
                                let _ = w.flush();
                            }
                            let _ = tx.send(TermEvent::Output);
                        }
                        Err(_) => break,
                    }
                }
                let _ = child.wait();
                alive_reader.store(false, Ordering::Relaxed);
                let _ = tx.send(TermEvent::Exited);
            })
            .ok();

        self.sessions[idx].active = Some(ActivePty {
            master: pair.master,
            writer,
            alive,
        });
        let _ = self.event_tx.send(TermEvent::Output);
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        let cols = cols.clamp(20, 240);
        let rows = rows.clamp(6, 120);
        if cols == self.cols && rows == self.rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        for sess in &mut self.sessions {
            if let Ok(mut p) = sess.parser.lock() {
                p.set_size(rows, cols);
            }
            if let Some(active) = sess.active.as_mut() {
                let _ = active.master.resize(PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                });
            }
        }
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if !self.is_alive() {
            let idx = self.active_idx;
            self.spawn_shell_in(idx, self.cols, self.rows);
        }
        let sess = self.current_mut();
        if let Ok(mut p) = sess.parser.lock()
            && p.screen().scrollback() > 0
        {
            p.set_scrollback(0);
        }
        if let Some(active) = sess.active.as_mut()
            && let Ok(mut w) = active.writer.lock()
        {
            let _ = w.write_all(bytes);
            let _ = w.flush();
        }
    }

    pub fn write_paste(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let bracketed = self
            .current()
            .parser
            .lock()
            .map(|p| p.screen().bracketed_paste())
            .unwrap_or(false);
        if bracketed {
            let mut buf = Vec::with_capacity(text.len() + 12);
            buf.extend_from_slice(b"\x1b[200~");
            buf.extend_from_slice(text.as_bytes());
            buf.extend_from_slice(b"\x1b[201~");
            self.write_bytes(&buf);
        } else {
            self.write_bytes(text.as_bytes());
        }
    }

    pub fn send_mouse_sgr(&mut self, button: u8, col: u16, row: u16, pressed: bool) {
        let suffix = if pressed { 'M' } else { 'm' };
        let seq = format!("\x1b[<{};{};{}{}", button, col + 1, row + 1, suffix);
        self.write_bytes(seq.as_bytes());
    }

    pub fn word_bounds(&self, (row, col): (u16, u16)) -> Option<((u16, u16), (u16, u16))> {
        let parser = self.current().parser.lock().ok()?;
        let screen = parser.screen();
        let class = |mut c| {
            if screen.cell(row, c)?.is_wide_continuation() {
                c = c.checked_sub(1)?;
            }
            let ch = screen.cell(row, c)?.contents().chars().next()?;
            if ch.is_whitespace() {
                return None;
            }
            Some(ch.is_alphanumeric() || ch == '_')
        };
        let kind = class(col)?;
        let mut left = col;
        let mut right = col;
        while left > 0 && class(left - 1) == Some(kind) {
            left -= 1;
        }
        while right + 1 < screen.size().1 && class(right + 1) == Some(kind) {
            right += 1;
        }
        Some(((row, left), (row, right)))
    }

    pub fn extract_selection(&self, a: (u16, u16), b: (u16, u16)) -> String {
        let Ok(p) = self.current().parser.lock() else {
            return String::new();
        };
        let screen = p.screen();
        let (rows, cols) = screen.size();
        if rows == 0 || cols == 0 {
            return String::new();
        }
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        let r0 = start.0.min(rows - 1);
        let r1 = end.0.min(rows - 1);
        let mut out_lines = Vec::with_capacity((r1 - r0 + 1) as usize);

        for r in r0..=r1 {
            let c_start = if r == r0 { start.1.min(cols - 1) } else { 0 };
            let c_end = if r == r1 {
                end.1.min(cols - 1)
            } else {
                cols - 1
            };
            let mut line = String::new();
            let mut c = c_start;
            while c <= c_end {
                if let Some(cell) = screen.cell(r, c) {
                    if cell.is_wide_continuation() {
                        c += 1;
                        continue;
                    }
                    if cell.has_contents() {
                        line.push_str(&cell.contents());
                    } else {
                        line.push(' ');
                    }
                    c += if cell.is_wide() { 2 } else { 1 };
                } else {
                    c += 1;
                }
            }
            out_lines.push(line.trim_end_matches(' ').to_string());
        }
        out_lines.join("\n")
    }

    pub fn scroll_lines(&mut self, delta_up: isize) {
        if let Ok(mut p) = self.current().parser.lock() {
            let cur = p.screen().scrollback() as isize;
            let next = (cur + delta_up).max(0) as usize;
            p.set_scrollback(next);
        }
    }

    /// Find all case-insensitive occurrences of `query` in the currently visible terminal rows.
    /// Returns `(row, start_col, width_cols)` tuples.
    pub fn search_visible(&self, query: &str) -> Vec<(u16, u16, u16)> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let Ok(p) = self.current().parser.lock() else {
            return Vec::new();
        };
        let screen = p.screen();
        let (rows, cols) = screen.size();
        let mut matches = Vec::new();
        let q_chars: Vec<char> = q.chars().collect();

        for r in 0..rows {
            // Map each char in the row to its starting column and cell width
            let mut row_chars: Vec<(char, u16, u16)> = Vec::with_capacity(cols as usize);
            let mut c: u16 = 0;
            while c < cols {
                if let Some(cell) = screen.cell(r, c) {
                    if cell.is_wide_continuation() {
                        c += 1;
                        continue;
                    }
                    let w: u16 = if cell.is_wide() { 2 } else { 1 };
                    let s = if cell.has_contents() {
                        cell.contents()
                    } else {
                        " ".to_string()
                    };
                    for ch in s.chars() {
                        for lc in ch.to_lowercase() {
                            row_chars.push((lc, c, w));
                        }
                    }
                    c += w;
                } else {
                    c += 1;
                }
            }
            if row_chars.len() < q_chars.len() {
                continue;
            }
            let mut i = 0;
            while i + q_chars.len() <= row_chars.len() {
                if (0..q_chars.len()).all(|j| row_chars[i + j].0 == q_chars[j]) {
                    let start_col = row_chars[i].1;
                    let last = row_chars[i + q_chars.len() - 1];
                    let width_cols = (last.1 + last.2).saturating_sub(start_col);
                    matches.push((r, start_col, width_cols.max(1)));
                    i += q_chars.len();
                } else {
                    i += 1;
                }
            }
        }
        matches
    }

    pub fn snapshot(&self, default_fg: [u8; 3], default_bg: [u8; 3]) -> TermSnapshot {
        let Ok(p) = self.current().parser.lock() else {
            return TermSnapshot::default();
        };
        let screen = p.screen();
        let (rows, cols) = screen.size();
        let (cursor_row, cursor_col) = screen.cursor_position();
        let mut lines = Vec::with_capacity(rows as usize);

        for r in 0..rows {
            let mut runs: Vec<TermCellRun> = Vec::new();
            let mut c: u16 = 0;
            while c < cols {
                let Some(cell) = screen.cell(r, c) else {
                    c += 1;
                    continue;
                };
                if cell.is_wide_continuation() {
                    c += 1;
                    continue;
                }
                let is_wide = cell.is_wide();
                let cell_w: u16 = if is_wide { 2 } else { 1 };
                let (fg, bg) = resolve_cell_colors(cell, default_fg, default_bg);
                let bold = cell.bold();
                let ch = if cell.has_contents() {
                    cell.contents()
                } else {
                    " ".to_string()
                };

                // Keep each wide char (CJK/Hangul) as its own 2-cell run so UI can anchor it
                // at exact `col * cell_w` coordinates without cumulative font-advance drift.
                if !is_wide
                    && let Some(last) = runs.last_mut()
                    && !last.is_wide
                    && last.fg == fg
                    && last.bg == bg
                    && last.bold == bold
                    && last.start_col + last.width_cols == c
                {
                    last.text.push_str(&ch);
                    last.width_cols += cell_w;
                } else {
                    runs.push(TermCellRun {
                        text: ch,
                        fg,
                        bg,
                        bold,
                        is_wide,
                        start_col: c,
                        width_cols: cell_w,
                    });
                }
                c += cell_w;
            }
            // Trim trailing plain spaces with no background to keep rendering fast
            while let Some(last) = runs.last_mut() {
                if last.bg.is_none() {
                    let trimmed = last.text.trim_end_matches(' ');
                    if trimmed.is_empty() {
                        runs.pop();
                        continue;
                    }
                    let removed = (last.text.len() - trimmed.len()) as u16;
                    if removed > 0 {
                        last.text.truncate(trimmed.len());
                        last.width_cols = last.width_cols.saturating_sub(removed);
                    }
                }
                break;
            }
            lines.push(TermRowSnapshot { runs });
        }

        let sessions = self
            .sessions
            .iter()
            .map(|s| (s.title.clone(), s.is_alive()))
            .collect();
        TermSnapshot {
            cols,
            rows,
            cursor_row,
            cursor_col,
            cursor_visible: !screen.hide_cursor() && screen.scrollback() == 0,
            alt_screen: screen.alternate_screen(),
            app_cursor: screen.application_cursor(),
            mouse_drag: matches!(
                screen.mouse_protocol_mode(),
                vt100::MouseProtocolMode::ButtonMotion | vt100::MouseProtocolMode::AnyMotion
            ),
            mouse_reporting: screen.mouse_protocol_mode() != vt100::MouseProtocolMode::None,
            scrollback: screen.scrollback(),
            alive: self.is_alive(),
            sessions,
            active_session: self.active_idx,
            lines,
        }
    }
}

fn resolve_cell_colors(
    cell: &vt100::Cell,
    default_fg: [u8; 3],
    default_bg: [u8; 3],
) -> ([u8; 3], Option<[u8; 3]>) {
    let mut fg = vt_color_to_rgb(cell.fgcolor(), default_fg, true);
    let mut bg = match cell.bgcolor() {
        vt100::Color::Default => None,
        other => Some(vt_color_to_rgb(other, default_bg, false)),
    };
    if cell.inverse() {
        let orig_fg = fg;
        let orig_bg = bg.unwrap_or(default_bg);
        fg = orig_bg;
        bg = Some(orig_fg);
    }
    (fg, bg)
}

fn vt_color_to_rgb(c: vt100::Color, default: [u8; 3], _is_fg: bool) -> [u8; 3] {
    match c {
        vt100::Color::Default => default,
        vt100::Color::Rgb(r, g, b) => [r, g, b],
        vt100::Color::Idx(idx) => xterm_256_rgb(idx),
    }
}

fn xterm_256_rgb(idx: u8) -> [u8; 3] {
    // Synced 1:1 with ~/.config/kitty/kitty.conf (muted sage/olive monochrome on #000000)
    const ANSI16: [[u8; 3]; 16] = [
        [26, 28, 24],    // 0  black   (#1a1c18)
        [184, 111, 104], // 1  red     (#b86f68)
        [125, 150, 118], // 2  green   (#7d9676)
        [168, 159, 125], // 3  yellow  (#a89f7d)
        [127, 140, 122], // 4  blue    (#7f8c7a)
        [140, 137, 125], // 5  magenta (#8c897d)
        [135, 150, 133], // 6  cyan    (#879685)
        [220, 223, 228], // 7  white   (#dcdfe4)
        [85, 89, 80],    // 8  brblack (#555950)
        [207, 136, 130], // 9  brred   (#cf8882)
        [154, 179, 146], // 10 brgreen (#9ab392)
        [194, 185, 151], // 11 bryellw (#c2b997)
        [154, 168, 148], // 12 brblue  (#9aa894)
        [166, 163, 150], // 13 brmagnt (#a6a396)
        [163, 179, 160], // 14 brcyan  (#a3b3a0)
        [244, 246, 248], // 15 brwhite (#f4f6f8)
    ];
    if idx < 16 {
        return ANSI16[idx as usize];
    }
    if idx < 232 {
        let n = idx - 16;
        let r = n / 36;
        let g = (n % 36) / 6;
        let b = n % 6;
        let ch = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
        return [ch(r), ch(g), ch(b)];
    }
    let gray = 8 + (idx - 232) * 10;
    [gray, gray, gray]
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

/// Scans PTY output for standard terminal capability/status queries (`DA1`,
/// `DA2`, `DSR`) and emits ANSI responses so shells like Fish 4.x don't stall
/// waiting for the probe timeout on startup.
#[derive(Default)]
struct PtyQueryScanner {
    carry: Vec<u8>,
}

/// Extracts OSC 52 clipboard writes emitted by terminal applications. The VT
/// screen parser intentionally ignores OSC 52, so handle it beside parsing and
/// forward decoded text to the owning Wayland client.
#[derive(Default)]
struct Osc52Scanner {
    carry: Vec<u8>,
}

impl Osc52Scanner {
    fn scan(&mut self, chunk: &[u8]) -> Vec<String> {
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
    fn scan(&mut self, chunk: &[u8], cursor_pos: (u16, u16)) -> Vec<u8> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_a_directory_never_replaces_a_full_terminal_session_set() {
        let (tx, _rx) = channel::channel();
        let mut service = TermPtyService::new(tx);
        for i in 1..MAX_TERM_SESSIONS {
            service.sessions.push(TermSession::new(format!("PS {i}"), 24, 80));
        }
        service.active_idx = 2;
        assert!(!service.new_session(80, 24, Some("/tmp".into())));
        assert_eq!(service.sessions.len(), MAX_TERM_SESSIONS);
        assert_eq!(service.active_idx, 2);
        assert!(service.sessions.iter().all(|s| s.cwd.is_none()));
    }

    #[test]
    fn evdev_ctrl_c_and_arrows_encode_ansi() {
        assert_eq!(
            evdev_to_pty_bytes(46, true, false, false, false, Some('c')),
            Some(vec![0x03])
        );
        assert_eq!(
            evdev_to_pty_bytes(103, false, false, false, false, None),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            evdev_to_pty_bytes(103, false, false, false, true, None),
            Some(b"\x1bOA".to_vec())
        );
        assert_eq!(
            evdev_to_pty_bytes(105, true, false, false, false, None),
            Some(b"\x1b[1;5D".to_vec())
        );
        assert_eq!(
            evdev_to_pty_bytes(106, false, true, false, false, None),
            Some(b"\x1b[1;2C".to_vec())
        );
        assert_eq!(
            evdev_to_pty_bytes(102, true, false, false, false, None),
            Some(b"\x1b[1;5H".to_vec())
        );
        assert_eq!(
            evdev_to_pty_bytes(14, true, false, false, false, None),
            Some(b"\x17".to_vec())
        );
        assert_eq!(
            evdev_to_pty_bytes(111, true, false, false, false, None),
            Some(b"\x1b[3;5~".to_vec())
        );
    }

    #[test]
    fn pty_query_scanner_replies_to_da1_da2_dsr_including_split_chunks() {
        let mut scanner = PtyQueryScanner::default();
        assert_eq!(
            scanner.scan(b"\x1b[?u\x1b[>0q\x1b[0c", (0, 0)),
            b"\x1b[?62;22c"
        );
        assert_eq!(scanner.scan(b"abc\x1b[6n", (4, 9)), b"\x1b[5;10R");
        assert_eq!(scanner.scan(b"\x1b[>0c\x1b[5n", (0, 0)), b"\x1b[>0;10;1c\x1b[0n");
        // Split across read boundary: "\x1b[0" + "c"
        assert!(scanner.scan(b"hello\x1b[0", (0, 0)).is_empty());
        assert_eq!(scanner.scan(b"cworld", (0, 0)), b"\x1b[?62;22c");
    }

    #[test]
    fn vt100_parser_renders_colored_runs() {
        let (tx, _rx) = channel::channel();
        let svc = TermPtyService::new(tx);
        {
            let mut p = svc.current().parser.lock().unwrap();
            p.process(b"\x1b[32mhello\x1b[0m world");
        }
        let snap = svc.snapshot([240, 240, 240], [20, 20, 24]);
        assert!(!snap.lines.is_empty());
        assert_eq!(snap.lines[0].runs.len(), 2);
        assert_eq!(snap.lines[0].runs[0].text, "hello");
        assert_eq!(snap.lines[0].runs[0].fg, [125, 150, 118]);
        assert_eq!(snap.lines[0].runs[1].text, " world");
    }

    #[test]
    fn mouse_drag_requires_motion_reporting() {
        let (tx, _rx) = channel::channel();
        let svc = TermPtyService::new(tx);
        for (mode, expected) in [("?1000h", false), ("?1002h", true), ("?1003h", true), ("?1003l", false)] {
            svc.current().parser.lock().unwrap().process(format!("\x1b[{mode}").as_bytes());
            assert_eq!(svc.snapshot([255; 3], [0; 3]).mouse_drag, expected);
        }
    }

    #[test]
    fn word_selection_handles_wide_continuations_and_single_chars() {
        let (tx, _rx) = channel::channel();
        let svc = TermPtyService::new(tx);
        svc.current().parser.lock().unwrap().process("x 한글_2!".as_bytes());
        assert_eq!(svc.word_bounds((0, 0)), Some(((0, 0), (0, 0))));
        assert_eq!(svc.word_bounds((0, 1)), None);
        let (a, b) = svc.word_bounds((0, 3)).unwrap();
        assert_eq!(svc.extract_selection(a, b), "한글_2");
        assert_eq!(svc.word_bounds((0, 7)), Some((a, b)));
    }

    #[test]
    fn extract_selection_handles_multiline_and_reverse_drag() {
        let (tx, _rx) = channel::channel();
        let svc = TermPtyService::new(tx);
        {
            let mut p = svc.current().parser.lock().unwrap();
            p.process(b"alpha beta\r\ngamma delta");
        }
        assert_eq!(svc.extract_selection((0, 6), (1, 4)), "beta\ngamma");
        // Reverse drag order produces identical output
        assert_eq!(svc.extract_selection((1, 4), (0, 6)), "beta\ngamma");
    }

    #[test]
    fn search_visible_finds_case_insensitive_matches() {
        let (tx, _rx) = channel::channel();
        let svc = TermPtyService::new(tx);
        {
            let mut p = svc.current().parser.lock().unwrap();
            p.process(b"PowerShell rocks\r\npowershell 7");
        }
        let hits = svc.search_visible("powershell");
        assert_eq!(hits, vec![(0, 0, 10), (1, 0, 10)]);
    }
}
