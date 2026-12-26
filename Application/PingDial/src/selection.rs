use crate::actions::{ActionKind, slots_for_settings};
use crate::context::AppCategory;
use crate::math::resolve_slot;
use crate::settings::Settings;
use neuzot_ui::UiLanguage;

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Execute(u8),
    Tap,
    Cancel,
}

/// Track the highlighted direction from cumulative motion while the dial is open.
#[derive(Debug, Default)]
pub struct Selection {
    active: Option<u8>,
    selected_once: bool,
}

impl Selection {
    pub fn select(&mut self, dx: f32, dy: f32, dead_px: u16) -> Option<u8> {
        self.active = resolve_slot(dx, dy, dead_px);
        self.selected_once |= self.active.is_some();
        self.active
    }

    pub fn finish(&self, before_hold: bool) -> Outcome {
        match self.active {
            Some(index) => Outcome::Execute(index),
            None if before_hold && !self.selected_once => Outcome::Tap,
            None => Outcome::Cancel,
        }
    }
}

/// The target and displayed commands survive the overlay being hidden.
/// Only the press that opened this menu can commit or cancel it.
#[derive(Debug)]
pub struct Session {
    id: Option<u64>,
    window_id: Option<u64>,
    commands: [ActionKind; 8],
    selected: Option<ActionKind>,
}

impl Session {
    pub fn new(id: u64, category: AppCategory, window_id: Option<u64>, dial: Settings) -> Self {
        let commands =
            slots_for_settings(category, UiLanguage::current(), &dial).map(|slot| slot.kind);
        Self {
            id: Some(id),
            window_id,
            commands,
            selected: None,
        }
    }

    pub(crate) fn matches(&self, id: u64) -> bool {
        self.id == Some(id)
    }

    pub fn select(&mut self, id: u64, index: i32) {
        if self.id == Some(id) {
            self.selected = self.commands.get(index as usize).copied();
        }
    }

    pub(crate) fn selected_action(&self, id: u64) -> Option<(ActionKind, Option<u64>)> {
        if !self.matches(id) {
            return None;
        }
        match self.selected? {
            ActionKind::None => None,
            ActionKind::Browser(_) | ActionKind::Extract(_) if self.window_id.is_none() => None,
            kind => Some((kind, self.window_id)),
        }
    }

    pub fn commit(&mut self, id: u64) -> Option<(ActionKind, Option<u64>)> {
        let action = self.selected_action(id);
        self.cancel(id);
        action
    }

    pub fn cancel(&mut self, id: u64) {
        if self.id == Some(id) {
            self.id = None;
            self.selected = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Slot;
    use neuzot_proto::browser::BrowserCommand;

    #[test]
    fn quick_flick_executes_but_return_to_center_cancels() {
        let mut selection = Selection::default();
        assert_eq!(selection.select(35., 0., 35), Some(2));
        assert_eq!(selection.finish(true), Outcome::Execute(2));
        assert_eq!(selection.select(0., 0., 35), None);
        assert_eq!(selection.finish(true), Outcome::Cancel);
    }

    #[test]
    fn unselected_center_is_a_tap_only_before_hold() {
        let mut selection = Selection::default();
        assert_eq!(selection.select(1., 0., 35), None);
        assert_eq!(selection.finish(true), Outcome::Tap);
        assert_eq!(selection.finish(false), Outcome::Cancel);
    }

    #[test]
    fn commit_uses_displayed_action() {
        let mut dial = Settings::default();
        dial.browser[2] = Slot::Browser(BrowserCommand::Next);
        let mut session = Session::new(7, AppCategory::Browser, Some(42), dial);
        session.select(7, 2);
        dial.browser[2] = Slot::Browser(BrowserCommand::Close);
        let mut next = Session::new(8, AppCategory::Browser, Some(43), dial);
        next.select(8, 2);
        assert_eq!(session.commit(8), None);
        assert_eq!(session.selected_action(8), None);
        assert_eq!(
            session.selected_action(7),
            Some((ActionKind::Browser(BrowserCommand::Next), Some(42)))
        );
        assert_eq!(
            session.commit(7),
            Some((ActionKind::Browser(BrowserCommand::Next), Some(42)))
        );
        assert_eq!(session.commit(7), None);
        assert_eq!(
            next.commit(8),
            Some((ActionKind::Browser(BrowserCommand::Close), Some(43)))
        );
    }

    #[test]
    fn blocked_or_targetless_slot_cannot_request_commit() {
        let mut dial = Settings::default();
        dial.browser[2] = Slot::Disabled;
        dial.browser[3] = Slot::Browser(BrowserCommand::Next);
        dial.browser[4] = Slot::TranslateSelection;
        let mut session = Session::new(1, AppCategory::Browser, None, dial);
        for index in [0, 2, 3, 4] {
            session.select(1, index);
            assert_eq!(session.selected_action(1), None);
        }
        assert_eq!(session.commit(1), None);
    }

    #[test]
    fn cancelled_press_cannot_be_selected_again() {
        let mut dial = Settings::default();
        dial.browser[2] = Slot::Browser(BrowserCommand::Next);
        let mut session = Session::new(3, AppCategory::Browser, Some(42), dial);
        session.select(3, 2);
        session.cancel(3);
        session.select(3, 2);
        assert_eq!(session.commit(3), None);
    }
}
