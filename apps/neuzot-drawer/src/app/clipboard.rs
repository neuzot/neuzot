//! A delayed clipboard read must still belong to its original editor.
use super::ClipboardRequestKind;
use crate::state::{DomainState, TabId, drawer::SurfaceMode, locus_state::ActionPanelMode};

#[derive(PartialEq, Eq)]
pub(crate) enum Destination {
    Auth(u64),
    Translation(u64, String),
    Terminal(u64),
    Editor(Editor, String, usize, Option<usize>),
}

#[derive(PartialEq, Eq)]
pub(crate) enum Editor {
    Locus,
    Git(u64),
    Space(bool),
    Drawer(TabId, u64),
    Memo(Option<std::ffi::OsString>, u64),
}

impl Destination {
    pub(crate) fn memo(state: &DomainState) -> Option<Self> {
        let input = state.active_input()?;
        Some(Self::Editor(
            Editor::Memo(state.memo.active_id().map(ToOwned::to_owned), state.memo.session),
            input.text.clone(), input.cursor, input.sel_anchor,
        ))
    }

    pub(crate) fn capture(
        state: &DomainState,
        kind: ClipboardRequestKind,
        terminal: Option<u64>,
    ) -> Option<Self> {
        use ClipboardRequestKind::*;
        let drawer = &state.drawer;
        match kind {
            InjectAiAuth => {
                return state
                    .ai
                    .is_waiting_auth_code()
                    .then_some(Self::Auth(state.ai.gen_id));
            }
            AutoloadPrimaryTranslate | PasteAndTranslate => {
                let tr = &state.translate;
                if drawer.active_tab != TabId::Translate
                    || state.locus.is_open
                    || (kind == AutoloadPrimaryTranslate
                        && (!tr.input.text.is_empty() || tr.running))
                {
                    return None;
                }
                return Some(Self::Translation(tr.gen_id, tr.input.text.clone()));
            }
            PasteIntoActiveInput => {}
        }
        let owner = if state.locus.is_open {
            match &state.locus.action_panel {
                ActionPanelMode::Closed => Editor::Locus,
                ActionPanelMode::CreateSpace { focus_intent, .. } => Editor::Space(*focus_intent),
                _ => return None,
            }
        } else {
            if drawer.surface_mode != SurfaceMode::Drawer
                || !drawer.drawer_focused
                || drawer.menu_open
                || drawer.info_modal_open
            {
                return None;
            }
            match drawer.active_tab {
                TabId::Term if state.kbd.term_search_open => return None,
                TabId::Term => return terminal.map(Self::Terminal),
                TabId::Memo => return Self::memo(state),
                TabId::Ai if state.ai.dashboard_return.is_some() => Editor::Git(state.control.git.as_ref()?.revision),
                TabId::Ai => Editor::Drawer(TabId::Ai, state.ai.gen_id),
                TabId::Files => Editor::Drawer(TabId::Files, state.files.input_epoch),
                TabId::Translate => Editor::Drawer(TabId::Translate, state.translate.gen_id),
                tab => Editor::Drawer(tab, 0),
            }
        };
        let input = state.active_input()?;
        Some(Self::Editor(
            owner,
            input.text.clone(),
            input.cursor,
            input.sel_anchor,
        ))
    }
}
