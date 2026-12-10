use crate::cheatsheet::KeybindSection;
use crate::services::qmk_service::KbdKeymapData;
use crate::services::term_pty::TermSnapshot;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemSubTab {
    Appearance,
    Keyboard,
    Graphic,
}

impl SystemSubTab {
    pub const ALL: [SystemSubTab; 3] = [
        SystemSubTab::Appearance,
        SystemSubTab::Keyboard,
        SystemSubTab::Graphic,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Keyboard => "Keyboard",
            Self::Graphic => "Graphic",
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct TermViewport {
    pub inner_x: f32,
    pub inner_y: f32,
    pub inner_w: f32,
    pub inner_h: f32,
    pub cell_w: f32,
    pub line_h: f32,
    pub cols: u16,
    pub rows: u16,
}

impl TermViewport {
    pub fn contains_px(&self, x_px: f32, y_px: f32) -> bool {
        self.inner_w > 0.0
            && self.inner_h > 0.0
            && x_px >= self.inner_x
            && x_px <= self.inner_x + self.inner_w
            && y_px >= self.inner_y
            && y_px <= self.inner_y + self.inner_h
    }

    pub fn cell_from_px(&self, x_px: f32, y_px: f32) -> Option<(u16, u16)> {
        if self.cell_w <= 0.0 || self.line_h <= 0.0 || self.cols == 0 || self.rows == 0 {
            return None;
        }
        let col = ((x_px - self.inner_x) / self.cell_w).floor() as i32;
        let row = ((y_px - self.inner_y) / self.line_h).floor() as i32;
        let col = col.clamp(0, self.cols.saturating_sub(1) as i32) as u16;
        let row = row.clamp(0, self.rows.saturating_sub(1) as i32) as u16;
        Some((row, col))
    }
}

pub struct KbdState {
    pub cheatsheet_sections: Vec<KeybindSection>,
    pub cheatsheet_scroll: usize,
    pub keymap: KbdKeymapData,
    pub layer: usize,
    pub hangul: bool,
    pub kbd_menu_open: bool,
    pub active_im: String,
    pub input: rice_input::InputBuffer,
    pub term_scroll: f32,
    pub term_max_scroll: f32,
    pub system_tab: SystemSubTab,
    pub appearance_collapsed_mask: u16,
    pub color_edit_field: Option<crate::config::UiColorField>,
    pub color_edit_buf: String,
    pub term_snapshot: TermSnapshot,
    pub desired_term_grid: (u16, u16),
    pub term_viewport: TermViewport,
    pub term_sel: Option<((u16, u16), (u16, u16))>,
    pub term_selecting: bool,
    pub term_search_open: bool,
    pub term_search_query: String,
    pub term_search_matches: Vec<(u16, u16, u16)>,
    pub term_search_idx: usize,
}

impl KbdState {
    pub fn new(keymap: KbdKeymapData, active_im: String) -> Self {
        let hangul = active_im == "hangul";
        Self {
            cheatsheet_sections: Vec::new(),
            cheatsheet_scroll: 0,
            keymap,
            layer: 0,
            hangul,
            kbd_menu_open: false,
            active_im,
            input: rice_input::InputBuffer::new(),
            term_scroll: 0.0,
            term_max_scroll: 0.0,
            system_tab: SystemSubTab::Appearance,
            appearance_collapsed_mask: 0,
            color_edit_field: None,
            color_edit_buf: String::new(),
            term_snapshot: TermSnapshot::default(),
            desired_term_grid: (80, 24),
            term_viewport: TermViewport::default(),
            term_sel: None,
            term_selecting: false,
            term_search_open: false,
            term_search_query: String::new(),
            term_search_matches: Vec::new(),
            term_search_idx: 0,
        }
    }

    pub fn normalized_term_sel(&self) -> Option<((u16, u16), (u16, u16))> {
        let (a, b) = self.term_sel?;
        if a == b {
            return None;
        }
        if a <= b { Some((a, b)) } else { Some((b, a)) }
    }

    pub fn clear_term_selection(&mut self) {
        self.term_sel = None;
        self.term_selecting = false;
    }
}
