//! Capture just the visible grid. The parser and its history stay with the PTY.
use neuzot_terminal_protocol::{Frame, Row, TermCellRun};

pub(super) fn capture(screen: &vt100::Screen) -> Frame {
    let default_fg = [238, 240, 242];
    let default_bg = [0, 0, 0];
    let (rows, cols) = screen.size();
    let (cursor_row, cursor_col) = screen.cursor_position();
    let mut lines = Vec::with_capacity(rows as usize);

    for r in 0..rows {
        let mut runs: Vec<TermCellRun> = Vec::new();
        let mut text_span = None;
        let mut can_extend = false;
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

            if !ch.trim().is_empty() {
                text_span.get_or_insert((c, c)).1 = c + cell_w - 1;
            }
            // Keep combining sequences intact in one run, so only runs
            // with one scalar per cell need character indexing.
            let simple = !is_wide && ch.chars().nth(1).is_none();
            // Keep each wide char (CJK/Hangul) as its own 2-cell run so UI can anchor it
            // at exact `col * cell_w` coordinates without cumulative font-advance drift.
            if simple && can_extend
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
            can_extend = simple;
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
        lines.push(Row { runs, text_span, wrapped: screen.row_wrapped(r) });
    }
    Frame {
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
        scrollback: screen.scrollback() as u32,
        lines,
        ..Frame::default()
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

