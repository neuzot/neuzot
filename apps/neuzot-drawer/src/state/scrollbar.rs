//! The renderer and pointer handler share logical track and thumb geometry.
use super::{DomainState, TabId, drawer::SurfaceMode, kbd_state::SystemSubTab};
use crate::ui::ClickAction;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollTarget {
    System(SystemSubTab),
    Apps(usize),
    Files,
    FilePreview,
    FileColumn(u64),
    AiHistory,
    AiFeed,
    AiInput { preedit_len: usize },
    MemoList,
    MemoEditor { preedit_len: usize },
    TranslateSource,
    TranslateResult,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollBar {
    pub target: ScrollTarget,
    pub max: usize,
    visible: usize,
    offset: usize,
}

impl ScrollBar {
    pub fn new(target: ScrollTarget, max: usize, visible: usize, offset: usize) -> Self {
        Self {
            target,
            max,
            visible: visible.max(1),
            offset: offset.min(max),
        }
    }

    /// Top relative to the track, then height. Keep both ends reachable
    /// even on tracks too short for the normal minimum thumb size.
    pub fn thumb(self, height: f32) -> (f32, f32) {
        let fraction = self.visible as f32 / (self.max as f32 + self.visible as f32);
        // A two-line editor still needs room to drag through intermediate lines.
        let minimum = (height * 0.35).clamp(6.0, 18.0);
        let length = (height * fraction.max(0.08))
            .max(minimum)
            .min(height * 0.95);
        let top = (height - length) * self.offset as f32 / self.max.max(1) as f32;
        (top, length)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ScrollDrag {
    pub target: ScrollTarget,
    grip: f32,
}

impl ScrollDrag {
    fn press(bar: ScrollBar, height: f32, y: f32) -> (Self, bool) {
        let (top, length) = bar.thumb(height);
        let inside = (top..=top + length).contains(&y);
        let grip = if inside { (y - top) / length } else { 0.5 };
        (
            Self {
                target: bar.target,
                grip,
            },
            inside,
        )
    }

    fn offset(self, bar: ScrollBar, height: f32, y: f32) -> usize {
        let (_, length) = bar.thumb(height);
        let progress = ((y - self.grip * length) / (height - length)).clamp(0.0, 1.0);
        ((bar.max as f32 * progress).round() as usize).min(bar.max)
    }
}

impl DomainState {
    fn scroll_target_active(&self, target: ScrollTarget) -> bool {
        if self.drawer.surface_mode != SurfaceMode::Drawer
            || self.drawer.compact
            || self.drawer.menu_open
            || self.drawer.info_modal_open
            || self.control.visible
            || self.hub.visible
        {
            return false;
        }
        match self.drawer.active_tab {
            TabId::System => {
                !self.kbd.kbd_menu_open && target == ScrollTarget::System(self.kbd.system_tab)
            }
            TabId::Files if self.apps_active() => matches!(target, ScrollTarget::Apps(_)),
            TabId::Files => {
                self.files.editing.is_none()
                    && (target == ScrollTarget::Files
                        || (matches!(
                            target,
                            ScrollTarget::FilePreview | ScrollTarget::FileColumn(_)
                        ) && self.files.preview.enabled))
            }
            TabId::Ai => {
                self.ai.dashboard_return.is_none()
                    && self.ai.selector.is_none()
                    && !self.ai.effort_menu_open
                    && !self.ai.is_cmd_palette_visible()
                    && if self.ai.history_open {
                        target == ScrollTarget::AiHistory
                    } else {
                        matches!(target, ScrollTarget::AiFeed | ScrollTarget::AiInput { .. })
                    }
            }
            TabId::Translate => {
                self.translation_panel().is_none()
                    && matches!(
                        target,
                        ScrollTarget::TranslateSource | ScrollTarget::TranslateResult
                    )
            }
            TabId::Memo => match self.memo.view {
                super::memo::MemoView::List => target == ScrollTarget::MemoList,
                super::memo::MemoView::Editor => matches!(target, ScrollTarget::MemoEditor { .. }),
            },
            TabId::Term => false,
        }
    }

    pub(super) fn over_editor_scrollbar(&self, x: f32, y: f32) -> bool {
        self.drawer.hitboxes.iter().rev().find(|hit| hit.contains(x, y)).is_some_and(|hit| {
            matches!(hit.action, ClickAction::ScrollBar(bar)
                if matches!(bar.target, ScrollTarget::AiInput { .. } | ScrollTarget::MemoEditor { .. } | ScrollTarget::TranslateSource)
                    && self.scroll_target_active(bar.target))
        })
    }

    pub fn press_scrollbar(&mut self, x: f32, y: f32) -> bool {
        self.drawer.scroll_drag = None;
        let Some(hit) = self
            .drawer
            .hitboxes
            .iter()
            .rev()
            .find(|hit| hit.contains(x, y))
        else {
            return false;
        };
        let ClickAction::ScrollBar(bar) = hit.action else {
            return false;
        };
        if !self.scroll_target_active(bar.target) {
            return false;
        }
        let (drag, on_thumb) = ScrollDrag::press(bar, hit.h, y - hit.y);
        self.drawer.hovered_action = Some(hit.action);
        self.drawer.scroll_drag = Some(drag);
        if !on_thumb {
            self.drag_scrollbar(y);
        }
        self.drawer.dirty = true;
        true
    }

    pub fn drag_scrollbar(&mut self, y: f32) -> bool {
        let Some(drag) = self.drawer.scroll_drag else {
            return false;
        };
        // Resolve the current frame again. The list may resize, disappear
        // or be covered by a modal while the button is down.
        let current = self
            .drawer
            .hitboxes
            .iter()
            .rev()
            .find_map(|hit| match hit.action {
                ClickAction::ScrollBar(bar) if bar.target == drag.target => {
                    Some((bar, hit.y, hit.h))
                }
                _ => None,
            });
        let Some((bar, top, height)) = current.filter(|_| self.scroll_target_active(drag.target))
        else {
            self.drawer.scroll_drag = None;
            return true;
        };
        let offset = drag.offset(bar, height, y - top);
        match bar.target {
            ScrollTarget::System(_) => {
                self.kbd.term_scroll = offset as f32 / bar.max as f32 * self.kbd.term_max_scroll;
            }
            ScrollTarget::Apps(step) => {
                self.apps.follow_selected = false;
                self.apps.scroll = offset.saturating_mul(step);
            }
            ScrollTarget::Files => self.files.page.scroll_to(offset),
            ScrollTarget::FileColumn(id) => {
                if let Some(col) = self.files.preview.columns.get_mut(id) {
                    col.scroll = offset.min(col.max_scroll());
                }
            }
            ScrollTarget::FilePreview => {
                self.files.preview.scroll = offset.min(self.files.preview.max_scroll);
            }
            ScrollTarget::AiHistory => self.ai.seek_history(offset, bar.visible),
            ScrollTarget::AiFeed => {
                self.ai.scroll = bar.max - offset;
                // Direct manipulation must not trail the thumb like a wheel animation.
                self.drawer.anim_ai_scroll_px = self
                    .drawer
                    .ai_scroll_pixels(self.ai.scroll, self.theme.ui_config.output_font_size);
            }
            ScrollTarget::AiInput { preedit_len } => {
                self.ai.manual_scroll_at =
                    Some((self.ai.input.cursor, self.ai.input.text.len(), preedit_len));
                self.ai.input_scroll = offset as f32 / bar.max as f32 * self.ai.input_scroll_max;
            }
            ScrollTarget::MemoList => self.memo.scroll_list_to(offset),
            ScrollTarget::MemoEditor { preedit_len } => {
                self.memo.manual_scroll_at = Some((self.memo.editor.cursor, self.memo.editor.text.len(), preedit_len));
                self.memo.input_scroll = offset as f32 / bar.max as f32 * self.memo.input_scroll_max;
            }
            ScrollTarget::TranslateSource => {
                self.translate.manual_scroll = true;
                self.translate.input_scroll =
                    offset as f32 / bar.max as f32 * self.translate.input_scroll_max;
            }
            ScrollTarget::TranslateResult => self.translate.scroll = offset,
        }
        self.drawer.dirty = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_draft_can_reach_every_line_with_whole_pixel_motion() {
        let bar = ScrollBar::new(ScrollTarget::AiInput { preedit_len: 0 }, 15, 2, 0);
        let (top, length) = bar.thumb(26.0);
        let (drag, inside) = ScrollDrag::press(bar, 26.0, top + length * 0.5);
        assert!(inside);
        let positions = (0..=26)
            .map(|y| drag.offset(bar, 26.0, y as f32))
            .collect::<std::collections::BTreeSet<_>>();
        assert!(positions.into_iter().eq(0..=15));
    }

    #[test]
    fn track_click_centers_and_gripping_an_edge_does_not_jump() {
        for h in [16., 64., 360., 1800.] {
            let bar = ScrollBar::new(ScrollTarget::System(SystemSubTab::Keyboard), 100, 25, 30);
            let (top, length) = bar.thumb(h);
            for edge in [0.05, 0.5, 0.98] {
                let y = top + edge * length;
                let (drag, inside) = ScrollDrag::press(bar, h, y);
                assert!(inside);
                assert_eq!(drag.offset(bar, h, y), 30);
                assert_eq!(drag.offset(bar, h, -1.), 0);
                assert_eq!(drag.offset(bar, h, h + 1.), 100);
            }
            let (drag, inside) = ScrollDrag::press(bar, h, h);
            assert!(!inside);
            assert_eq!(drag.offset(bar, h, h * 0.5), 50);
        }
    }
}
