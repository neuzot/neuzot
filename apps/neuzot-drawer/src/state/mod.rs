pub mod ai_state;
pub mod apps_state;
pub mod calendar;
pub mod control_state;
pub mod drawer;
pub mod file_preview;
pub mod files;
pub mod git_files;
pub mod kbd_state;
pub mod pointer;
pub mod keyhub;
pub mod locus_state;
pub mod memo;
pub mod notifications;
pub mod request;
pub mod scrollbar;
pub mod theme_state;
pub use neuzot_shell_common::translate_state;

use crate::comp_ipc::CompState;
use ai_state::AiState;
use apps_state::AppsState;
use control_state::ControlState;
use drawer::DrawerWindowState;
use kbd_state::KbdState;
use locus_state::LocusState;
use theme_state::ThemeState;
use translate_state::TranslateState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabId {
    Ai = 0,
    Translate = 1,
    Files = 2,
    Term = 3,
    System = 4,
    Memo = 5,
}

impl TabId {
    pub const ALL: [TabId; 6] = [
        TabId::Ai,
        TabId::Translate,
        TabId::Files,
        TabId::Term,
        TabId::System,
        TabId::Memo,
    ];

    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or(Self::System)
    }

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn label(self, lang: crate::config::UiLanguage) -> &'static str {
        match self {
            Self::Ai => "AI",
            Self::Translate => lang.pick("번역", "Translate"),
            Self::Files => lang.pick("앱·파일", "Apps/Files"),
            Self::Term => lang.pick("터미널", "Terminal"),
            Self::System => lang.pick("시스템", "System"),
            Self::Memo => lang.pick("메모", "Memo"),
        }
    }

    pub fn next(self) -> Self {
        Self::from_index((self.index() + 1) % Self::ALL.len())
    }

    pub fn prev(self) -> Self {
        Self::from_index((self.index() + Self::ALL.len() - 1) % Self::ALL.len())
    }
}

/// Pure application domain state with zero Wayland/wgpu handles.
pub struct DomainState {
    pub drawer: DrawerWindowState,
    pub theme: ThemeState,
    pub comp: CompState,
    pub ai: AiState,
    pub translate: TranslateState,
    pub apps: AppsState,
    pub files: files::FilesState,
    pub memo: memo::MemoState,
    pub hub: keyhub::Hub,
    pub kbd: KbdState,
    pub locus: LocusState,
    pub control: ControlState,
}

impl DomainState {
    pub fn git_preview(&self) -> Option<&git_files::Preview> {
        if self.drawer.active_tab != TabId::Ai
            || self.ai.dashboard_return.is_none()
            || self.drawer.surface_mode != drawer::SurfaceMode::Drawer
            || self.drawer.compact
        {
            return None;
        }
        self.control.git.as_ref()?.preview.as_ref()
    }

    pub fn pointer_busy(&self) -> bool {
        self.comp.drag.is_some()
            || self.files.preview.is_dragging()
            || self.drawer.scroll_drag.is_some()
            || self.drawer.mouse_selecting
            || self.drawer.output_selecting
            || self.git_preview().is_some_and(|p| p.text.borrow().is_dragging())
            || self.kbd.term_selecting
            || self.kbd.term_app_drag.is_some()
            || self.kbd.term_mouse_pending.is_some()
    }

    pub fn apps_active(&self) -> bool {
        self.drawer.active_tab == TabId::Files && self.apps.view_mode != apps_state::AppsViewMode::Files
    }

    pub fn files_active(&self) -> bool {
        self.drawer.active_tab == TabId::Files && self.apps.view_mode == apps_state::AppsViewMode::Files
    }

    /// Return true when the wheel belongs to an overlay or editor.
    /// Pointer and panel coordinates are logical, editor geometry is physical.
    pub fn route_editor_wheel(&mut self, x: f32, y: f32, delta: i32, preedit: usize) -> bool {
        if self.drawer.info_modal_open
            || self.drawer.menu_open
            || (self.drawer.active_tab == TabId::Ai
                && (self.ai.selector.is_some() || self.ai.effort_menu_open || self.ai.is_cmd_palette_visible()))
            || (self.drawer.active_tab == TabId::System && self.kbd.kbd_menu_open)
        {
            return true;
        }
        if self.translation_panel().is_some() {
            return !self
                .translate
                .panel_rect
                .is_some_and(|[l, t, w, h]| x >= l && x < l + w && y >= t && y < t + h);
        }
        let Some((l, t, w, h, fs)) = self.drawer.active_input_box else {
            return false;
        };
        let s = self.drawer.scale.max(1) as f32;
        if (x * s < l || x * s >= l + w || y * s < t || y * s >= t + h)
            && !self.over_editor_scrollbar(x, y)
        {
            return false;
        }
        let movement = delta as f32 * fs * 2.5;
        match self.drawer.active_tab {
            TabId::Memo if self.memo.view == memo::MemoView::Editor => {
                let memo = &mut self.memo;
                memo.manual_scroll_at = Some((memo.editor.cursor, memo.editor.text.len(), preedit));
                memo.input_scroll = (memo.input_scroll + movement).clamp(0.0, memo.input_scroll_max);
            }
            TabId::Translate => {
                let tr = &mut self.translate;
                tr.manual_scroll = true;
                tr.input_scroll = (tr.input_scroll + movement).clamp(0.0, tr.input_scroll_max);
            }
            TabId::Ai if !self.ai.history_open && self.ai.dashboard_return.is_none() => {
                let ai = &mut self.ai;
                ai.manual_scroll_at = Some((ai.input.cursor, ai.input.text.len(), preedit));
                ai.input_scroll = (ai.input_scroll + movement).clamp(0.0, ai.input_scroll_max);
            }
            _ => return false,
        }
        self.drawer.dirty = true;
        true
    }

    pub fn input_scroll(&self) -> f32 {
        match self.drawer.active_tab {
            TabId::Ai => self.ai.input_scroll,
            TabId::Translate => self.translate.input_scroll,
            TabId::Memo => self.memo.input_scroll,
            TabId::Files => self.files.input_scroll,
            _ => 0.0,
        }
    }

    pub fn control_active(&self) -> bool {
        self.drawer.surface_mode == drawer::SurfaceMode::Drawer
            && !self.drawer.compact
            && self.drawer.active_tab == TabId::System
            && self.kbd.system_tab == kbd_state::SystemSubTab::Control
    }

    pub fn keyboard_search_active(&self) -> bool {
        self.drawer.active_tab == TabId::System
            && self.kbd.system_tab == kbd_state::SystemSubTab::Keyboard
            && !self.kbd.kbd_menu_open
            && !self.locus.is_open
    }

    /// Preserve the last composing syllable in its original draft, never in a PTY.
    pub fn preserve_drawer_preedit(&mut self, text: &str) -> bool {
        if text.is_empty() || self.drawer.surface_mode != drawer::SurfaceMode::Drawer || self.locus.is_open {
            return false;
        }
        let Some(input) = self.active_input_mut() else {
            return false;
        };
        input.insert_text(text);
        if self.apps_active() {
            self.apps.reset_selection();
        } else if self.keyboard_search_active() {
            self.kbd.term_scroll = 0.0;
        }
        self.drawer.disarm_submit();
        self.drawer.reset_cursor_blink();
        self.drawer.dirty = true;
        true
    }

    /// The active tool gets to dismiss its own temporary UI before the sidebar.
    pub fn tab_escape_action(&self) -> Option<crate::ui::ClickAction> {
        use crate::ui::ClickAction::*;
        match self.drawer.active_tab {
            TabId::Ai | TabId::Translate if self.ai.panel.is_some() => {
                Some(Request(request::Action::Cancel))
            }
            TabId::Ai if self.ai.dashboard_return.is_some() => Some(CloseDashboard),
            TabId::Ai if self.ai.history_open => Some(AiToggleHistory),
            TabId::Ai if self.ai.is_cmd_palette_visible() => Some(AiToggleCmdPalette),
            TabId::Memo if self.memo.menu.is_some() => Some(Memo(memo::Action::Menu)),
            TabId::Memo if self.memo.view == memo::MemoView::Editor => Some(MemoList),
            TabId::Translate => self.translation_panel(),
            TabId::Files if self.files_active() => self.files.escape().map(Files),
            TabId::Term if self.kbd.term_search_open => Some(TermToggleSearch),
            TabId::System if self.kbd.kbd_menu_open => Some(ToggleKbdMenu),
            _ => None,
        }
    }

    pub fn translation_panel(&self) -> Option<crate::ui::ClickAction> {
        use crate::ui::ClickAction::*;
        if self.drawer.active_tab != TabId::Translate {
            None
        } else if self.translate.glossary_open {
            Some(TranslateToggleGlossary)
        } else if self.translate.settings_open {
            Some(TranslateToggleSettings)
        } else if self.translate.history_open && !self.translate.history.is_empty() {
            Some(TranslateToggleHistory)
        } else {
            None
        }
    }

    pub fn editing_memo(&self) -> bool {
        !self.locus.is_open && self.drawer.active_tab == TabId::Memo && self.memo.editing()
    }

    pub fn active_input(&self) -> Option<&rice_input::InputBuffer> {
        if self.locus.is_open {
            return match &self.locus.action_panel {
                locus_state::ActionPanelMode::CreateSpace {
                    name,
                    intent,
                    focus_intent,
                } => Some(if *focus_intent { intent } else { name }),
                _ => Some(&self.locus.input),
            };
        }
        match self.drawer.active_tab {
            TabId::Ai | TabId::Translate if self.ai.panel.is_some() => None,
            TabId::Ai if self.ai.dashboard_return.is_some() => self
                .control
                .git
                .as_ref()
                .filter(|view| view.searching)
                .map(|view| &view.input),
            TabId::Ai if self.ai.history_open => None,
            TabId::Ai => Some(&self.ai.input),
            TabId::Translate if self.translation_panel().is_some() => None,
            TabId::Translate => Some(&self.translate.input),
            TabId::Memo if self.memo.view == memo::MemoView::List => Some(&self.memo.search),
            TabId::Memo if self.memo.editing() => Some(&self.memo.editor),
            TabId::Memo => None,
            TabId::Files if self.apps_active() => self.files.show_search.then_some(&self.apps.input),
            TabId::Files => self.files.input(),
            TabId::System if self.keyboard_search_active() => Some(&self.kbd.input),
            TabId::Term | TabId::System => None,
        }
    }

    pub fn active_input_mut(&mut self) -> Option<&mut rice_input::InputBuffer> {
        if self.locus.is_open {
            return match &mut self.locus.action_panel {
                locus_state::ActionPanelMode::CreateSpace {
                    name,
                    intent,
                    focus_intent,
                } => Some(if *focus_intent { intent } else { name }),
                _ => Some(&mut self.locus.input),
            };
        }
        match self.drawer.active_tab {
            TabId::Ai | TabId::Translate if self.ai.panel.is_some() => None,
            TabId::Ai if self.ai.dashboard_return.is_some() => self
                .control
                .git
                .as_mut()
                .filter(|view| view.searching)
                .map(|view| &mut view.input),
            TabId::Ai if self.ai.history_open => None,
            TabId::Ai => Some(&mut self.ai.input),
            TabId::Translate if self.translation_panel().is_some() => None,
            TabId::Translate => Some(&mut self.translate.input),
            TabId::Memo if self.memo.view == memo::MemoView::List => Some(&mut self.memo.search),
            TabId::Memo if self.memo.editing() => Some(&mut self.memo.editor),
            TabId::Memo => None,
            TabId::Files if self.apps_active() => self.files.show_search.then_some(&mut self.apps.input),
            TabId::Files => self.files.input_mut(),
            TabId::System if self.keyboard_search_active() => Some(&mut self.kbd.input),
            TabId::Term | TabId::System => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_id_roundtrip_and_cycling() {
        for (i, tab) in TabId::ALL.iter().enumerate() {
            assert_eq!(TabId::from_index(i), *tab);
            assert_eq!(tab.index(), i);
        }
        assert_eq!(TabId::Ai.next(), TabId::Translate);
        assert_eq!(TabId::Translate.next(), TabId::Files);
        assert_eq!(TabId::Files.next(), TabId::Term);
        assert_eq!(TabId::Term.prev(), TabId::Files);
        assert_eq!(TabId::Term.next(), TabId::System);
        assert_eq!(TabId::System.next(), TabId::Memo);
        assert_eq!(TabId::Memo.next(), TabId::Ai);
        assert_eq!(TabId::Ai.prev(), TabId::Memo);
        assert_eq!(TabId::from_index(99), TabId::System);
    }
}
