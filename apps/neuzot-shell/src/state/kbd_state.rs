use crate::cheatsheet::KeybindSection;
use crate::services::qmk_service::KbdKeymapData;

pub struct KbdState {
    pub cheatsheet_sections: Vec<KeybindSection>,
    pub cheatsheet_scroll: usize,
    pub keymap: KbdKeymapData,
    pub layer: usize,
    pub hangul: bool,
    pub active_im: String,
    pub input: rice_input::InputBuffer,
    pub term_scroll: f32,
    pub term_max_scroll: f32,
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
            active_im,
            input: rice_input::InputBuffer::new(),
            term_scroll: 0.0,
            term_max_scroll: 0.0,
        }
    }
}
