use crate::cheatsheet::KeybindSection;
use crate::services::qmk_service::KbdKeymapData;
use crate::services::term_pty::TermSnapshot;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemSubTab {
    Appearance,
    Keyboard,
    Graphic,
    KeyHub,
    Control,
    Files,
    Pointer,
}

impl SystemSubTab {
    pub const ALL: [SystemSubTab; 7] = [
        SystemSubTab::Appearance,
        SystemSubTab::Keyboard,
        SystemSubTab::Graphic,
        SystemSubTab::KeyHub,
        SystemSubTab::Control,
        SystemSubTab::Files,
        SystemSubTab::Pointer,
    ];

    pub fn label(self, lang: crate::config::UiLanguage) -> &'static str {
        match self {
            Self::Appearance => lang.pick("모양", "Theme"),
            Self::Keyboard => lang.pick("키보드", "Keyboard"),
            Self::Graphic => lang.pick("그래픽", "Graphics"),
            Self::Control => lang.pick("제어 센터", "Control Center"),
            Self::KeyHub => lang.pick("키허브", "KeyHub"),
            Self::Files => lang.pick("파일 설정", "File settings"),
            Self::Pointer => lang.pick("포인터", "Pointer"),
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
    pub shortcuts: crate::cheatsheet::ShortcutCache,
    pub cheatsheet_sections: Vec<KeybindSection>,
    pub keymap: KbdKeymapData,
    pub layer: usize,
    pub inspector: crate::services::keyboard_mapping::Inspector,
    pub kbd_menu_open: bool,
    pub input: rice_input::InputBuffer,
    pub term_scroll: f32,
    pub term_max_scroll: f32,
    pub system_tab: SystemSubTab,
    pub pointer_caps: neuzot_proto::PointerCapabilities,
    pub pointer_refreshing: bool,
    pub appearance_collapsed_mask: u16,
    pub color_edit_field: Option<crate::config::UiColorField>,
    pub color_edit_buf: String,
    pub wallpaper_path_input: String,
    pub wallpaper_focused: bool,
    pub wallpapers: Vec<String>,
    pub wallpaper_current: String,
    pub term_snapshot_pending: bool,
    pub term_snapshot: TermSnapshot,
    pub desired_term_grid: (u16, u16),
    pub term_viewport: TermViewport,
    pub term_revision: u64,
    pub term_sel: Option<((u16, u16), (u16, u16))>,
    pub term_selecting: bool,
    term_last_press: Option<((u16, u16), u32)>,
    term_word: bool,
    pub term_app_drag: Option<(u16, u16)>,
    pub term_mouse_pending: Option<((u16, u16), (f32, f32))>,
    pub term_search_open: bool,
    pub term_search_query: String,
    pub term_search_matches: Vec<(u16, u16, u16)>,
    pub term_search_idx: usize,
}

impl KbdState {
    pub fn new(keymap: KbdKeymapData) -> Self {
        Self {
            shortcuts: Default::default(),
            cheatsheet_sections: Vec::new(),
            keymap,
            layer: 0,
            inspector: Default::default(),
            kbd_menu_open: false,
            input: rice_input::InputBuffer::new(),
            term_scroll: 0.0,
            term_max_scroll: 0.0,
            system_tab: SystemSubTab::Appearance,
            pointer_caps: neuzot_proto::PointerCapabilities::default(),
            pointer_refreshing: false,
            appearance_collapsed_mask: 0,
            color_edit_field: None,
            color_edit_buf: String::new(),
            wallpaper_path_input: String::new(),
            wallpaper_focused: false,
            wallpapers: Vec::new(),
            wallpaper_current: String::new(),
            term_snapshot_pending: false,
            term_snapshot: TermSnapshot::default(),
            desired_term_grid: (80, 24),
            term_viewport: TermViewport::default(),
            term_revision: 0,
            term_sel: None,
            term_selecting: false,
            term_last_press: None,
            term_word: false,
            term_app_drag: None,
            term_mouse_pending: None,
            term_search_open: false,
            term_search_query: String::new(),
            term_search_matches: Vec::new(),
            term_search_idx: 0,
        }
    }

    pub fn inspect_key(&mut self, lang: crate::config::UiLanguage) {
        self.inspector.rebuild(&self.keymap, self.layer, self.shortcuts.bindings(), lang);
    }

    pub fn replace_keyboard(&mut self, map: KbdKeymapData) {
        self.keymap = map;
        self.layer = 0;
        self.inspector = Default::default();
        self.inspector.reload(&self.keymap, true);
    }

    pub fn begin_term_press(&mut self, cell: (u16, u16), time: u32) -> bool {
        let double = self.term_last_press.is_some_and(|(prev, then)| {
            prev == cell && time.wrapping_sub(then) <= 350
        });
        self.clear_term_selection();
        if !double {
            self.term_last_press = Some((cell, time));
        }
        double
    }

    pub fn select_term_word(&mut self, bounds: ((u16, u16), (u16, u16))) {
        self.clear_term_selection();
        self.term_word = true;
        self.term_sel = Some(bounds);
    }

    pub fn drag_term_selection(&mut self, anchor: (u16, u16), cell: (u16, u16)) {
        self.clear_term_selection();
        if !self.term_snapshot.selectable(anchor) {
            return;
        }
        self.term_sel = Some((anchor, cell));
        self.term_selecting = true;
    }

    pub fn normalized_term_sel(&self) -> Option<((u16, u16), (u16, u16))> {
        let (a, b) = self.term_sel?;
        if a == b && !self.term_word {
            return None;
        }
        self.term_snapshot.selection(a, b)
    }

    pub fn clear_term_selection(&mut self) {
        self.term_revision = self.term_revision.wrapping_add(1);
        self.term_last_press = None;
        self.term_word = false;
        self.term_sel = None;
        self.term_selecting = false;
        self.term_app_drag = None;
        self.term_mouse_pending = None;
    }
}
