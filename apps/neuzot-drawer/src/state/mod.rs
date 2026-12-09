pub mod ai_state;
pub mod apps_state;
pub mod control_state;
pub mod drawer;
pub mod kbd_state;
pub mod locus_state;
pub mod theme_state;
pub mod translate_state;

use crate::mango_ipc::MangoState;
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
    Apps = 2,
    Term = 3,
    System = 4,
}

impl TabId {
    pub const ALL: [TabId; 5] = [
        TabId::Ai,
        TabId::Translate,
        TabId::Apps,
        TabId::Term,
        TabId::System,
    ];

    pub fn from_index(idx: usize) -> Self {
        match idx {
            0 => Self::Ai,
            1 => Self::Translate,
            2 => Self::Apps,
            3 => Self::Term,
            _ => Self::System,
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ai => "AI",
            Self::Translate => "Translate",
            Self::Apps => "Apps",
            Self::Term => "Term",
            Self::System => "System",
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
    pub mango: MangoState,
    pub ai: AiState,
    pub translate: TranslateState,
    pub apps: AppsState,
    pub kbd: KbdState,
    pub locus: LocusState,
    pub control: ControlState,
}

impl DomainState {
    pub fn active_input(&self) -> Option<&rice_input::InputBuffer> {
        if self.drawer.surface_mode == drawer::SurfaceMode::Locus {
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
            TabId::Ai => Some(&self.ai.input),
            TabId::Translate => Some(&self.translate.input),
            TabId::Apps => Some(&self.apps.input),
            TabId::Term => None,
            TabId::System => Some(&self.kbd.input),
        }
    }

    pub fn active_input_mut(&mut self) -> Option<&mut rice_input::InputBuffer> {
        if self.drawer.surface_mode == drawer::SurfaceMode::Locus {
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
            TabId::Ai => Some(&mut self.ai.input),
            TabId::Translate => Some(&mut self.translate.input),
            TabId::Apps => Some(&mut self.apps.input),
            TabId::Term => None,
            TabId::System => Some(&mut self.kbd.input),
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
        assert_eq!(TabId::Term.next(), TabId::System);
        assert_eq!(TabId::System.next(), TabId::Ai);
        assert_eq!(TabId::Ai.prev(), TabId::System);
        assert_eq!(TabId::from_index(99), TabId::System);
    }
}
