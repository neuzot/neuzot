use std::time::{Duration, Instant};

use crate::state::TabId;
use crate::ui::{ClickAction, HitBox};

pub const DRAWER_WIDTH: u32 = 440;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceMode {
    None,
    Drawer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DrawerSide {
    Left,
    #[default]
    Right,
}

impl DrawerSide {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "left" => Self::Left,
            _ => Self::Right,
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

#[derive(Clone)]
pub struct OutputTextBox {
    pub card_idx: usize,
    pub text: String,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub bottom: f32,
    pub font_size: f32,
    pub clip_top: f32,
    pub clip_bottom: f32,
}

/// Multi-block text selection range across rendered `OutputTextBox` items.
/// `anchor_box` / `focus_box` use monotonically ordered `OutputTextBox::card_idx` IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputSelection {
    pub anchor_box: usize,
    pub anchor_byte: usize,
    pub focus_box: usize,
    pub focus_byte: usize,
}

impl OutputSelection {
    pub fn is_empty(&self) -> bool {
        self.anchor_box == self.focus_box && self.anchor_byte == self.focus_byte
    }

    pub fn normalized(&self) -> ((usize, usize), (usize, usize)) {
        if (self.anchor_box, self.anchor_byte) <= (self.focus_box, self.focus_byte) {
            (
                (self.anchor_box, self.anchor_byte),
                (self.focus_box, self.focus_byte),
            )
        } else {
            (
                (self.focus_box, self.focus_byte),
                (self.anchor_box, self.anchor_byte),
            )
        }
    }

    pub fn range_for_box(&self, box_id: usize, text_len: usize) -> Option<(usize, usize)> {
        if self.is_empty() || text_len == 0 {
            return None;
        }
        let ((s_box, s_byte), (e_box, e_byte)) = self.normalized();
        if box_id < s_box || box_id > e_box {
            return None;
        }
        let start = if box_id == s_box {
            s_byte.min(text_len)
        } else {
            0
        };
        let end = if box_id == e_box {
            e_byte.min(text_len)
        } else {
            text_len
        };
        (start < end).then_some((start, end))
    }
}

pub struct DrawerWindowState {
    pub width: u32,
    pub height: u32,
    pub scale: i32,
    pub font_size: f32,
    pub drawer_width: u32,
    pub width_preset: u8,
    pub side: DrawerSide,
    pub configured: bool,
    pub surface_mode: SurfaceMode,
    pub drawer_focused: bool,
    pub active_tab: TabId,
    pub should_quit: bool,
    pub dirty: bool,

    // Transient UI feedback
    pub copied_feedback_until: Option<Instant>,
    pub copied_msg_idx: Option<usize>,
    pub copied_code_block: Option<(usize, usize)>,

    // Animations & cursor blink
    pub hovered_action: Option<ClickAction>,
    pub anim_tab_pos: f32,
    pub anim_tab_vel: f32,
    pub anim_hover_t: f32,
    pub anim_focus_t: f32,
    pub anim_ai_scroll_px: f32,
    pub anim_hist_page: f32,
    pub anim_app_sel_vis: f32,
    anim_menu_t: f32,
    anim_menu_owner: Option<ClickAction>,
    pub anim_copy_t: f32,
    pub anim_apps_view_t: f32,
    pub anim_clock: f32,
    pub anim_ai_gen_started: Option<Instant>,
    pub anim_hero_scramble_epoch: Instant,
    pub anim_last_tick: Instant,
    pub cursor_blink_epoch: Instant,
    pub cursor_visible: bool,

    // Selection & layout interaction state
    pub mouse_selecting: bool,
    pub scroll_drag: Option<super::scrollbar::ScrollDrag>,
    pub active_input_box: Option<(f32, f32, f32, f32, f32)>,
    pub output_text_boxes: Vec<OutputTextBox>,
    pub output_sel: Option<OutputSelection>,
    pub output_selecting: bool,
    pub submit_armed: bool,
    pub hitboxes: Vec<HitBox>,

    // Menus & modals
    pub output_width: Option<u32>,
    pub compact: bool,
    pub sidebar_open: bool,
    pub menu_open: bool,
    /// Logical coordinates, retained during the closing animation.
    pub menu_anchor: [f32; 2],
    pub menu_from_compact: bool,
    pub inspect_once: bool,
    pub info_modal_open: bool,
    pub settings_word_input: String,
    pub settings_word_editing: Option<usize>,
    pub settings_word_focused: bool,
}

pub struct AnimationInput {
    pub ai_scroll: usize,
    pub output_font_size: f32,
    pub hist_page: usize,
    pub app_sel_vis: usize,
    pub ai_generating: bool,
    pub ai_stream_fading: bool,
    pub ai_empty_hero: bool,
    pub ai_hero_loop: bool,
    pub translate_running: bool,
    pub menu_trigger: Option<ClickAction>,
    pub apps_view: super::apps_state::AppsViewMode,
}

impl DrawerWindowState {
    pub fn new(font_size: f32, drawer_width: u32, width_preset: u8) -> Self {
        let now = Instant::now();
        Self {
            width: DRAWER_WIDTH,
            height: 1080,
            scale: 1,
            font_size,
            drawer_width,
            width_preset,
            side: DrawerSide::Right,
            configured: false,
            surface_mode: SurfaceMode::None,
            drawer_focused: true,
            active_tab: TabId::Ai,
            should_quit: false,
            dirty: false,
            copied_feedback_until: None,
            copied_msg_idx: None,
            copied_code_block: None,
            hovered_action: None,
            anim_tab_pos: 0.0,
            anim_tab_vel: 0.0,
            anim_hover_t: 0.0,
            anim_focus_t: 1.0,
            anim_ai_scroll_px: 0.0,
            anim_hist_page: 0.0,
            anim_app_sel_vis: 0.0,
            anim_menu_t: 0.0,
            anim_menu_owner: None,
            anim_copy_t: 0.0,
            anim_apps_view_t: super::apps_state::AppsViewMode::List.position(),
            anim_clock: 0.0,
            anim_ai_gen_started: None,
            anim_hero_scramble_epoch: now,
            anim_last_tick: now,
            cursor_blink_epoch: now,
            cursor_visible: true,
            mouse_selecting: false,
            scroll_drag: None,
            active_input_box: None,
            output_text_boxes: Vec::new(),
            output_sel: None,
            output_selecting: false,
            submit_armed: false,
            hitboxes: Vec::new(),
            output_width: None,
            compact: false,
            sidebar_open: false,
            menu_open: false,
            menu_anchor: [8., 36.],
            menu_from_compact: false,
            inspect_once: false,
            info_modal_open: false,
            settings_word_input: String::new(),
            settings_word_editing: None,
            settings_word_focused: false,
        }
    }

    /// The popup owns the presented hitboxes until it is dismissed.
    pub fn menu_key(&mut self, key: u32) -> Option<ClickAction> {
        let (card, rows) = self.hitboxes.split_first()?;
        if !self.menu_open || card.action != ClickAction::ModalCard || rows.is_empty() {
            return None;
        }
        let current = rows.iter().position(|h| Some(h.action) == self.hovered_action);
        let last = rows.len() - 1;
        let index = match key {
            103 => current.map_or(last, |i| i.checked_sub(1).unwrap_or(last)),
            108 => current.map_or(0, |i| (i + 1) % rows.len()),
            28 | 96 => return current.map(|i| rows[i].action),
            _ => return None,
        };
        self.hovered_action = Some(rows[index].action);
        self.anim_hover_t = 1.;
        self.dirty = true;
        None
    }

    pub fn close_menu(&mut self) {
        if self.menu_open {
            self.menu_open = false;
            self.menu_from_compact = false;
            self.hitboxes.clear();
            self.hovered_action = None;
            self.dirty = true;
        }
    }

    pub fn enter_compact(&mut self) {
        self.close_menu();
        self.inspect_once = false;
        self.compact = true;
        self.sidebar_open = true;
        self.drawer_focused = false;
        self.active_input_box = None;
        self.scroll_drag = None;
        self.hitboxes.clear();
        self.disarm_submit();
    }

    pub fn expanded_width(&self) -> u32 {
        let preset = self.effective_width();
        // Keep room for a client when a wide preset follows a smaller output.
        self.output_width.map_or(preset, |w| preset.min(w.saturating_sub(320).max(w / 2)))
    }

    pub fn dock_width(&self) -> u32 {
        if self.compact {
            neuzot_ui::shell::ShellLayout::sidebar_width(self.expanded_width(), true)
        } else {
            self.expanded_width()
        }
    }

    pub fn sidebar_width(&self) -> u32 {
        if self.compact {
            return self.width;
        }
        neuzot_ui::shell::ShellLayout::sidebar_width(self.width, self.sidebar_open)
    }

    pub fn in_sidebar(&self, x: f32) -> bool {
        (0.0..self.sidebar_width() as f32).contains(&x)
    }

    pub fn effective_width(&self) -> u32 {
        match self.width_preset {
            1 => 900,
            2 => 1400,
            _ => self.drawer_width,
        }
    }

    pub fn ai_scroll_pixels(&self, steps: usize, output_font_size: f32) -> f32 {
        let width = if self.compact { self.expanded_width() } else { self.width };
        let sidebar = neuzot_ui::shell::ShellLayout::sidebar_width(width, self.sidebar_open);
        let ui = neuzot_ui::shell::ShellMetrics::content_scale(width - sidebar, self.font_size);
        let line_height = output_font_size * self.scale.max(1) as f32 * ui * 1.25;
        steps as f32 * line_height
    }

    pub fn ipc_state_str(&self) -> &'static str {
        if self.surface_mode != SurfaceMode::Drawer {
            "closed"
        } else if self.drawer_focused {
            "focused"
        } else {
            "open"
        }
    }

    pub fn with_side(mut self, side: DrawerSide) -> Self {
        self.side = side;
        self
    }

    pub fn disarm_submit(&mut self) {
        if self.submit_armed {
            self.submit_armed = false;
            self.dirty = true;
        }
    }

    pub fn clear_output_selection(&mut self) {
        self.output_sel = None;
        self.output_selecting = false;
    }

    pub fn reset_cursor_blink(&mut self) {
        self.cursor_blink_epoch = Instant::now();
        self.cursor_visible = true;
    }

    pub fn set_copied_feedback(&mut self, msg_idx: Option<usize>) {
        self.copied_feedback_until = Some(Instant::now() + Duration::from_millis(1200));
        self.copied_msg_idx = msg_idx;
        self.copied_code_block = None;
        self.anim_copy_t = 0.0;
        self.anim_last_tick = Instant::now();
        self.dirty = true;
    }

    pub fn set_copied_code_feedback(&mut self, msg_idx: usize, block_idx: usize) {
        self.copied_feedback_until = Some(Instant::now() + Duration::from_millis(1200));
        self.copied_msg_idx = None;
        self.copied_code_block = Some((msg_idx, block_idx));
        self.anim_copy_t = 0.0;
        self.anim_last_tick = Instant::now();
        self.dirty = true;
    }

    pub fn menu_progress(&self, trigger: ClickAction) -> f32 {
        if self.anim_menu_owner == Some(trigger) { self.anim_menu_t } else { 0.0 }
    }

    fn step_menu(&mut self, trigger: Option<ClickAction>, dt: f32) -> bool {
        const DURATION: f32 = 0.140;
        let previous = self.anim_menu_t;
        if trigger.is_some() && trigger != self.anim_menu_owner {
            self.anim_menu_owner = trigger;
            self.anim_menu_t = 0.0;
        }
        let direction = if trigger.is_some() { 1.0 } else { -1.0 };
        self.anim_menu_t = (self.anim_menu_t + direction * dt / DURATION).clamp(0.0, 1.0);
        if self.anim_menu_t == 0.0 {
            self.anim_menu_owner = None;
        }
        previous != self.anim_menu_t || (self.anim_menu_t > 0.0 && self.anim_menu_t < 1.0)
    }

    pub fn step_animations(
        &mut self,
        crate::state::drawer::AnimationInput {
            ai_scroll,
            output_font_size,
            hist_page,
            app_sel_vis,
            ai_generating,
            ai_stream_fading,
            ai_empty_hero,
            ai_hero_loop,
            translate_running,
            menu_trigger,
            apps_view,
        }: crate::state::drawer::AnimationInput,
    ) -> bool {
        let now = Instant::now();
        let dt = (now - self.anim_last_tick).as_secs_f32().clamp(0.001, 0.05);
        self.anim_last_tick = now;

        let target_tab = self.active_tab.index() as f32;
        let target_hover = if self.hovered_action.is_some() {
            1.0
        } else {
            0.0
        };
        let target_focus = if self.drawer_focused { 1.0 } else { 0.0 };
        let target_hist = hist_page as f32;
        let target_app_sel = app_sel_vis as f32;

        use neuzot_ui::motion::ShellTransition;
        let hover_alpha = ShellTransition::Hover.alpha(dt);
        let focus_alpha = ShellTransition::Focus.alpha(dt);
        let scroll_alpha = 1.0 - (-22.0 * dt).exp();

        let mut animating = false;

        // 1. Critically-damped Raycast spring for Fade Slide Tabs (neuzot-ui SSOT)
        let mut tab_spring = neuzot_ui::Spring {
            value: self.anim_tab_pos,
            velocity: self.anim_tab_vel,
            target: target_tab,
            config: neuzot_ui::SpringConfig::RAYCAST_SNAPPY,
        };
        if tab_spring.step(dt) {
            animating = true;
        }
        self.anim_tab_pos = tab_spring.value;
        self.anim_tab_vel = tab_spring.velocity;

        // 2. Morphing Page Dots smooth interpolation
        if (target_hist - self.anim_hist_page).abs() > 0.002 {
            self.anim_hist_page = neuzot_ui::exp_decay(self.anim_hist_page, target_hist, 0.035, dt);
            animating = true;
        } else {
            self.anim_hist_page = target_hist;
        }

        // 3. Apps Tab shared-layout selection pill glide
        if (target_app_sel - self.anim_app_sel_vis).abs() > 0.002 {
            self.anim_app_sel_vis =
                neuzot_ui::exp_decay(self.anim_app_sel_vis, target_app_sel, 0.026, dt);
            animating = true;
        } else {
            self.anim_app_sel_vis = target_app_sel;
        }

        let trigger = if self.menu_open { Some(ClickAction::OpenSidebarMenu) } else { menu_trigger };
        animating |= self.step_menu(trigger, dt);

        // 3.7. Animated Copy Icon spring morph (copy icon <-> green check circle)
        let target_copy = if self.copied_feedback_until.is_some_and(|u| now < u) {
            1.0
        } else {
            0.0
        };
        let copy_alpha = 1.0 - (-24.0 * dt).exp();
        let copy_diff = target_copy - self.anim_copy_t;
        if copy_diff.abs() > 0.003 {
            self.anim_copy_t += copy_diff * copy_alpha;
            animating = true;
        } else {
            self.anim_copy_t = target_copy;
        }

        // Keep the grid/list indicator at the last app layout while browsing files.
        let target_view = apps_view.position();
        let view_diff = target_view - self.anim_apps_view_t;
        if view_diff.abs() > 0.003 {
            self.anim_apps_view_t += view_diff * copy_alpha;
            animating = true;
        } else {
            self.anim_apps_view_t = target_view;
        }

        // 4. Live Agent Progress / Progress Button clock (only runs while active!)
        if ai_generating {
            if self.anim_ai_gen_started.is_none() {
                self.anim_ai_gen_started = Some(now);
            }
        } else {
            self.anim_ai_gen_started = None;
        }
        let hero_elapsed = now
            .duration_since(self.anim_hero_scramble_epoch)
            .as_secs_f32();
        let hero_scrambling =
            self.active_tab == TabId::Ai && ai_empty_hero && hero_elapsed >= 1.5 && {
                let active_t = hero_elapsed - 1.5;
                if ai_hero_loop {
                    (active_t % 5.0) < 1.05
                } else {
                    active_t < 1.05
                }
            };
        let tab_active_clock = (self.active_tab == TabId::Ai
            && (ai_generating || ai_stream_fading))
            || (self.active_tab == TabId::Translate && translate_running)
            || hero_scrambling;
        if !self.compact && tab_active_clock {
            self.anim_clock = (self.anim_clock + dt) % 3600.0;
            animating = true;
        }

        let hover_diff = target_hover - self.anim_hover_t;
        if hover_diff.abs() > 0.002 {
            self.anim_hover_t += hover_diff * hover_alpha;
            animating = true;
        } else {
            self.anim_hover_t = target_hover;
        }

        let focus_diff = target_focus - self.anim_focus_t;
        if focus_diff.abs() > 0.002 {
            self.anim_focus_t += focus_diff * focus_alpha;
            animating = true;
        } else {
            self.anim_focus_t = target_focus;
        }

        let target_ai_scroll_px = self.ai_scroll_pixels(ai_scroll, output_font_size);
        let scroll_diff = target_ai_scroll_px - self.anim_ai_scroll_px;
        if scroll_diff.abs() > 0.5 {
            self.anim_ai_scroll_px += scroll_diff * scroll_alpha;
            animating = true;
        } else {
            self.anim_ai_scroll_px = target_ai_scroll_px;
        }

        animating
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_selection_spans_boxes_in_both_drag_directions() {
        // Forward drag: anchor at byte 3 of box 1, focus at byte 2 of box 3.
        let fwd = OutputSelection {
            anchor_box: 1,
            anchor_byte: 3,
            focus_box: 3,
            focus_byte: 2,
        };
        assert!(!fwd.is_empty());
        assert_eq!(fwd.normalized(), ((1, 3), (3, 2)));
        assert_eq!(fwd.range_for_box(1, 10), Some((3, 10)));
        assert_eq!(fwd.range_for_box(2, 10), Some((0, 10)));
        assert_eq!(fwd.range_for_box(3, 10), Some((0, 2)));
        assert_eq!(fwd.range_for_box(4, 10), None);

        // Backward drag (focus above anchor) must normalize to the same ranges.
        let back = OutputSelection {
            anchor_box: 3,
            anchor_byte: 2,
            focus_box: 1,
            focus_byte: 3,
        };
        assert_eq!(back.normalized(), fwd.normalized());
        assert_eq!(back.range_for_box(2, 10), Some((0, 10)));
    }

    #[test]
    fn output_selection_clamps_and_skips_empty_ranges() {
        let sel = OutputSelection {
            anchor_box: 0,
            anchor_byte: 5,
            focus_box: 0,
            focus_byte: 12,
        };
        // Byte offsets are clamped to the box text length.
        assert_eq!(sel.range_for_box(0, 8), Some((5, 8)));
        // Collapsed range / empty text yields nothing to copy.
        assert_eq!(sel.range_for_box(0, 5), None);
        assert_eq!(sel.range_for_box(0, 0), None);
        assert!(
            OutputSelection {
                anchor_box: 2,
                anchor_byte: 4,
                focus_box: 2,
                focus_byte: 4,
            }
            .is_empty()
        );
    }

    #[test]
    fn switching_menus_restarts_the_transition_and_stops_at_140_ms() {
        let mut drawer = DrawerWindowState::new(14.0, 440, 0);
        let first = ClickAction::OpenSidebarMenu;
        let second = ClickAction::AiToggleEffortMenu;
        assert!(drawer.step_menu(Some(first), 0.140));
        assert_eq!(drawer.menu_progress(first), 1.0);
        assert!(drawer.step_menu(Some(second), 0.070));
        assert_eq!(drawer.menu_progress(first), 0.0);
        assert_eq!(drawer.menu_progress(second), 0.5);
        assert!(drawer.step_menu(Some(second), 0.070));
        assert_eq!(drawer.menu_progress(second), 1.0);
        assert!(!drawer.step_menu(Some(second), 0.016));
        assert!(drawer.step_menu(None, 0.140));
        assert!(!drawer.step_menu(None, 0.016));
    }

    #[test]
    fn startup_compact_follows_output_without_overwriting_preset() {
        let mut d = DrawerWindowState::new(20., 440, 2);
        d.enter_compact();
        assert!(d.sidebar_open && !d.drawer_focused);
        assert_eq!(d.dock_width(), 360);
        d.output_width = Some(1280);
        assert_eq!((d.dock_width(), d.expanded_width()), (290, 960));
        d.output_width = Some(5120);
        assert_eq!((d.dock_width(), d.expanded_width()), (360, 1400));
    }

    #[test]
    fn width_presets_and_ipc_state_contract() {
        let mut d = DrawerWindowState::new(20.0, 520, 0);
        assert_eq!(d.effective_width(), 520);
        d.width_preset = 1;
        assert_eq!(d.effective_width(), 900);
        d.width_preset = 2;
        assert_eq!(d.effective_width(), 1400);

        assert_eq!(d.ipc_state_str(), "closed");
        d.surface_mode = SurfaceMode::Drawer;
        d.drawer_focused = true;
        assert_eq!(d.ipc_state_str(), "focused");
        d.drawer_focused = false;
        assert_eq!(d.ipc_state_str(), "open");
    }

    #[test]
    fn tab_switch_spring_converges_and_goes_idle_for_zero_cpu() {
        let mut d = DrawerWindowState::new(20.0, 520, 0);
        d.active_tab = TabId::Translate;
        d.anim_tab_pos = 0.0;
        d.anim_tab_vel = 0.0;

        let mut active_frames = 0;
        for _ in 0..80 {
            d.anim_last_tick = Instant::now() - std::time::Duration::from_millis(16);
            let still_anim = d.step_animations(crate::state::drawer::AnimationInput {
                ai_scroll: 0,
                output_font_size: 14.0,
                hist_page: 0,
                app_sel_vis: 0,
                ai_generating: false,
                ai_stream_fading: false,
                ai_empty_hero: false,
                ai_hero_loop: false,
                translate_running: false,
                menu_trigger: None,
                apps_view: crate::state::apps_state::AppsViewMode::List,
            });
            if still_anim {
                active_frames += 1;
            } else {
                break;
            }
        }
        assert!(
            active_frames > 0 && active_frames < 40,
            "expected crisp spring settle, got {active_frames} frames"
        );
        assert!((d.anim_tab_pos - TabId::Translate.index() as f32).abs() < 0.005);
        assert_eq!(d.anim_tab_vel, 0.0);
    }
}
