pub use neuzot_shell_common::config;
use neuzot_shell_common::{paths,mango_ipc,theme,popup_config as tr_popup};
mod accessibility;
mod app;
mod apps;
mod cheatsheet;
mod control_controller;
mod frame_pacing;
mod input_edit;
mod ipc;
mod locus_controller;
mod osd;
mod renderer;
mod runtime;
mod services;
mod state;
mod ui;
mod wayland;
mod zoom;

use smithay_client_toolkit::{
    compositor::{CompositorState, FrameCallbackData},
    output::OutputState,
    reexports::{
        calloop::{Error as CalloopError, EventLoop, LoopHandle, channel},
        calloop_wayland_source::WaylandSource,
        protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape,
    },
    registry::RegistryState,
    seat::{SeatState, pointer::cursor_shape::CursorShapeManager},
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell},
    },
};
use std::env;
use std::time::Duration;
use wayland_client::Connection;
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3;

use crate::app::ClipboardRequestKind;
use crate::apps::{load_app_frecency, load_desktop_apps};
use crate::cheatsheet::load_mango_keybinds;
use crate::ipc::IpcCommand;
use crate::mango_ipc::{MangoEvent, MangoState};
use crate::runtime::ShellRuntime;
use crate::services::{
    ai_backend::AiEvent,
    control_backend::{ControlClientHandle, ControlEvent},
    drawer_persistence::load_persisted_drawer_state,
    process::kill_pid,
    qmk_service::load_kbd_keymap,
    store_client::{StoreClientHandle, StoreEvent},
    translate_store::{load_glossary, load_translate_history, save_translate_history},
};
pub(crate) use crate::state::drawer::{OutputTextBox, SurfaceMode};
use crate::state::{
    DomainState, TabId, ai_state::AiState, apps_state::AppsState, control_state::ControlState,
    drawer::DrawerWindowState, kbd_state::KbdState, locus_state::LocusState,
    theme_state::ThemeState, translate_state::TranslateState,
};
use crate::wayland::WaylandHandles;

/// Event-loop state = pure `DomainState` + non-domain `ShellRuntime`.
/// `reduce()` only receives `&mut DomainState`, so runtime handles cannot be
/// mutated by reducer logic. Runtime handles are accessed via `state.runtime.*`.
pub(crate) struct AppState {
    pub(crate) runtime: ShellRuntime,
    pub(crate) domain: DomainState,
}

impl AppState {
    pub(crate) fn sync_drawer_size(&mut self) {
        if self.domain.drawer.surface_mode == SurfaceMode::Drawer
            && let Some(ref layer) = self.runtime.wl.layer_surface
        {
            let w = self.domain.drawer.dock_width();
            layer.set_size(w, 0);
            layer.set_exclusive_zone(w as i32);
            layer.commit();
            self.domain.drawer.dirty = true;
            self.spawn_drawer_outside_click_watcher();
        }
    }

    pub(crate) fn drawer_anchor(&self) -> Anchor {
        match self.domain.drawer.side {
            crate::state::drawer::DrawerSide::Left => Anchor::LEFT | Anchor::TOP | Anchor::BOTTOM,
            crate::state::drawer::DrawerSide::Right => Anchor::RIGHT | Anchor::TOP | Anchor::BOTTOM,
        }
    }

    pub(crate) fn sync_drawer_side(&mut self) {
        if self.domain.drawer.surface_mode == SurfaceMode::Drawer
            && let Some(ref layer) = self.runtime.wl.layer_surface
        {
            let anchor = self.drawer_anchor();
            layer.set_anchor(anchor);
            let w = self.domain.drawer.dock_width();
            layer.set_size(w, 0);
            layer.set_exclusive_zone(w as i32);
            layer.commit();
            self.domain.drawer.dirty = true;
            self.spawn_drawer_outside_click_watcher();
        }
    }

    pub(crate) fn maybe_autoload_primary_translate(&mut self) {
        self.request_clipboard(true, ClipboardRequestKind::AutoloadPrimaryTranslate);
    }

    pub(crate) fn open_drawer(&mut self, tab: Option<TabId>) {
        if self.domain.drawer.compact {
            self.set_drawer_focus(true);
        }
        self.show_drawer(tab);
    }

    fn show_drawer(&mut self, tab: Option<TabId>) {
        if let Some(t) = tab {
            self.domain.drawer.active_tab = t;
        }

        if self.domain.drawer.active_tab == TabId::Memo {
            self.domain.memo.refresh();
        }
        if !self.domain.drawer.compact && self.domain.files_active() {
            let mut effects = Vec::new();
            self.domain.files_action(state::files::Action::Refresh, &mut effects);
            self.execute_effects(effects);
        }
        if !self.domain.drawer.compact && self.domain.drawer.active_tab == TabId::Translate {
            self.maybe_autoload_primary_translate();
        }
        if !self.domain.drawer.compact && self.domain.drawer.active_tab == TabId::Term {
            let (cols, rows) = self.domain.kbd.desired_term_grid;
            self.runtime.term_pty.ensure_started(cols, rows);
            self.refresh_term_snapshot();
        }

        if self.domain.drawer.surface_mode == SurfaceMode::Drawer {
            self.domain.drawer.dirty = true;
            return;
        }

        if self.domain.apps.all_apps.is_empty() {
            let apps = load_desktop_apps();
            self.domain.apps.frecency = load_app_frecency(&apps);
            self.domain.apps.all_apps = apps;
        }
        let surface = self
            .runtime
            .wl
            .compositor_state
            .create_surface(&self.runtime.wl.qh);
        let layer_surface = self.runtime.wl.layer_shell.create_layer_surface(
            &self.runtime.wl.qh,
            surface,
            Layer::Bottom,
            Some("rice-shell-drawer"),
            None,
        );
        let dw = self.domain.drawer.dock_width();
        layer_surface.set_anchor(self.drawer_anchor());
        layer_surface.set_size(dw, 0);
        layer_surface.set_exclusive_zone(dw as i32);
        layer_surface
            .set_keyboard_interactivity(self.drawer_keyboard_mode(!self.domain.drawer.compact));
        layer_surface.commit();

        self.runtime.wl.layer_surface = Some(layer_surface);
        self.domain.drawer.configured = false;
        self.domain.drawer.surface_mode = SurfaceMode::Drawer;
        self.start_accessibility();
        // The layer's keyboard focus is asynchronous. `wl_keyboard::Enter`
        // marks it focused once the compositor actually gives us the seat.
        self.domain.drawer.drawer_focused = false;
        self.domain.drawer.anim_hero_scramble_epoch = std::time::Instant::now();
        self.domain.drawer.dirty = true;
    }

    fn drawer_keyboard_mode(&self, focused: bool) -> KeyboardInteractivity {
        if !focused {
            KeyboardInteractivity::None
        } else if self.runtime.native_drawer_focus {
            KeyboardInteractivity::OnDemand
        } else {
            KeyboardInteractivity::Exclusive
        }
    }

    pub(crate) fn spawn_drawer_outside_click_watcher(&mut self) {
        if self.runtime.native_drawer_focus
            || !self.domain.drawer.drawer_focused
            || self.domain.drawer.compact
            || std::env::var_os("NEUZOT_TEST_CHILD").is_some()
        {
            return;
        }
        use std::fs::OpenOptions;
        use std::io::Read;
        use std::os::unix::fs::OpenOptionsExt;
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };

        self.runtime
            .drawer_watch_active
            .store(false, Ordering::SeqCst);
        let flag = Arc::new(AtomicBool::new(true));
        self.runtime.drawer_watch_active = Arc::clone(&flag);
        let drawer_w = self.domain.drawer.dock_width() as i32;
        let drawer_side = self.domain.drawer.side;
        let ipc_tx = self.runtime.ipc_tx.clone();

        std::thread::spawn(move || {
            // Parse `struct input_event` from bytes instead of casting to a
            // `#[repr(C)]` struct: no `unsafe`, no alignment/layout assumptions.
            fn parse_input_event(buf: &[u8]) -> Option<(u16, u16, i32)> {
                Some((
                    u16::from_ne_bytes(buf.get(16..18)?.try_into().ok()?),
                    u16::from_ne_bytes(buf.get(18..20)?.try_into().ok()?),
                    i32::from_ne_bytes(buf.get(20..24)?.try_into().ok()?),
                ))
            }

            let mut files = Vec::new();
            if let Ok(entries) = std::fs::read_dir("/dev/input") {
                for ent in entries.flatten() {
                    let name = ent.file_name();
                    if name.to_string_lossy().starts_with("event")
                        && let Ok(f) = OpenOptions::new()
                            .read(true)
                            .custom_flags(0o4000)
                            .open(ent.path())
                    {
                        files.push(f);
                    }
                }
            }
            if files.is_empty() {
                return;
            }
            let mut drain_buf = [0u8; 24 * 16];
            for f in &mut files {
                while let Ok(n) = f.read(&mut drain_buf) {
                    if n == 0 {
                        break;
                    }
                }
            }

            let mut buf = [0u8; 24];
            // Back off while idle: a full-speed /dev/input poll is wasteful when
            // the pointer is still, and the wake-up latency still stays <= 100ms.
            let mut poll_delay = 15u64;
            while flag.load(Ordering::SeqCst) {
                let mut saw_event = false;
                let mut saw_click = false;
                for f in &mut files {
                    while let Ok(n) = f.read(&mut buf) {
                        if n < 24 {
                            break;
                        }
                        saw_event = true;
                        if let Some((type_, code, value)) = parse_input_event(&buf)
                            && type_ == 1
                            && value == 1
                            && (0x110..=0x112).contains(&code)
                        {
                            saw_click = true;
                        }
                    }
                }
                poll_delay = if saw_event {
                    15
                } else {
                    (poll_delay * 2).min(100)
                };
                if saw_click && let Some((cx, cy, mon_name)) = mango_ipc::query_cursor_pos() {
                    let (mx, _, mw, _) = mango_ipc::find_monitor_rect(cx, cy, mon_name.as_deref())
                        .unwrap_or((0i32, 0i32, 5120i32, 2160i32));
                    // 드로어 위치(좌/우)에 따라 바깥 클릭 판정
                    let clicked_outside = match drawer_side {
                        crate::state::drawer::DrawerSide::Right => cx < mx + mw - drawer_w,
                        crate::state::drawer::DrawerSide::Left => cx > mx + drawer_w,
                    };
                    if clicked_outside && flag.swap(false, Ordering::SeqCst) {
                        let _ = ipc_tx.send(IpcCommand::DrawerUnfocus);
                        return;
                    }
                }
                std::thread::sleep(Duration::from_millis(poll_delay));
            }
        });
    }

    pub(crate) fn set_drawer_focus(&mut self, focused: bool) {
        if self.domain.drawer.surface_mode != SurfaceMode::Drawer {
            return;
        }
        if !focused && self.domain.drawer.menu_open {
            self.dispatch(app::AppCommand::DismissOverlays);
        }
        let expanding = focused && self.domain.drawer.compact;
        if expanding {
            self.domain.drawer.compact = false;
            self.sync_drawer_size();
        }
        // Do not show focused state optimistically: keyboard focus is confirmed
        // by the matching wl_keyboard::Enter event.
        if !focused {
            self.domain.drawer.inspect_once = false;
            self.runtime.wl.alt_down = false;
            self.domain.files.leave();
            self.domain.ai.pending_terminal_copy = None;
            self.domain.drawer.drawer_focused = false;
        }
        if let Some(ref layer) = self.runtime.wl.layer_surface {
            // After an outside press the layer is still OnDemand. Renew
            // its grant with a mode transition on an explicit request.
            if focused
                && self.runtime.native_drawer_focus
                && !expanding
                && !self.domain.drawer.drawer_focused
            {
                layer.set_keyboard_interactivity(KeyboardInteractivity::None);
                layer.commit();
            }
            layer.set_keyboard_interactivity(self.drawer_keyboard_mode(focused));
            layer.commit();
        }
        if !focused {
            self.runtime
                .drawer_watch_active
                .store(false, std::sync::atomic::Ordering::SeqCst);
            self.domain.preserve_drawer_preedit(&self.runtime.wl.ime_preedit);
            self.deactivate_text_input();
        }
        self.domain.drawer.dirty = true;
    }

    pub(crate) fn close_drawer(&mut self) {
        self.domain.files.leave();
        self.domain.ai.pending_terminal_copy = None;
        self.domain.ai.dashboard_return = None;
        self.domain.control.activity.clear();
        self.domain.control.visible = false;
        self.domain.control.return_to = None;
        self.domain.hub.hide();
        self.runtime.accessibility = None;
        self.domain.drawer.compact = false;
        self.domain.drawer.sidebar_open = false;
        self.domain.mango.drag = None;
        self.domain.mango.moving = None;
        self.runtime.clipboard_requests.clear();
        self.runtime.pending_drawer_close = false;
        self.runtime
            .drawer_watch_active
            .store(false, std::sync::atomic::Ordering::SeqCst);
        if self.domain.drawer.surface_mode == SurfaceMode::None {
            return;
        }
        self.domain.preserve_drawer_preedit(&self.runtime.wl.ime_preedit);
        self.deactivate_text_input();
        self.domain.memo.flush();
        self.domain.drawer.surface_mode = SurfaceMode::None;
        self.domain.drawer.drawer_focused = false;
        self.domain.drawer.configured = false;
        self.domain.drawer.hovered_action = None;
        self.domain.drawer.hitboxes.clear();
        self.domain.drawer.mouse_selecting = false;
        self.domain.drawer.clear_output_selection();
        self.domain.drawer.disarm_submit();
        self.domain.drawer.scroll_drag = None;
        self.domain.ai.close_popups();
        self.domain.kbd.kbd_menu_open = false;
        self.domain.drawer.close_menu();
        self.domain.drawer.info_modal_open = false;
        self.runtime.renderer = None;
        self.runtime.wl.drawer_pointer.record(false);
        self.domain.drawer.inspect_once = false;
        self.runtime.inspector = Default::default();
        self.runtime.wl.alt_down = false;
        self.runtime.wl.layer_surface = None;
        self.runtime.wl.drawer_pacing = Default::default();
        let _ = self.runtime.wl.conn.flush();
    }

    fn refresh_apps(&mut self, apps: Vec<apps::AppEntry>) {
        use state::locus_state::{ActionPanelMode, LocusItem};
        let selected = self.filtered_apps().get(self.domain.apps.selected)
            .map(|(_, app)| app.id.clone());
        let old = self.domain.locus.is_open.then(|| self.current_locus_items()
            .get(self.domain.locus.selected).cloned()).flatten();
        let previous = std::mem::replace(&mut self.domain.apps.all_apps, apps);
        self.domain.apps.icon_path_cache.clear();
        if let Some(id) = selected {
            let position = self.filtered_apps().iter().position(|(_, app)| app.id == id);
            if let Some(index) = position {
                self.domain.apps.selected = index;
            } else {
                self.domain.apps.reset_selection();
            }
        }
        if self.domain.apps_active() {
            self.domain.drawer.hitboxes.clear();
        }
        self.domain.drawer.dirty = true;
        if self.domain.locus.is_open {
            let position = self.current_locus_items().iter().position(|item| match (&old, item) {
                (Some(LocusItem::App { app_idx: before, .. }), LocusItem::App { app_idx, .. }) =>
                    previous[*before].id == self.domain.apps.all_apps[*app_idx].id,
                _ => old.as_ref() == Some(item),
            });
            self.domain.locus.selected = position.unwrap_or(0);
            if position.is_none() && old.is_some() {
                self.domain.locus.scroll = 0;
                if matches!(self.domain.locus.action_panel, ActionPanelMode::Root { .. }) {
                    self.domain.locus.action_panel = ActionPanelMode::Closed;
                }
            }
            self.runtime.locus_surface.hitboxes.clear();
            self.runtime.locus_surface.dirty = true;
        }
    }

    pub(crate) fn filtered_apps(&self) -> Vec<(usize, &crate::apps::AppEntry)> {
        let pre = if self.domain.apps_active() {
            self.runtime.wl.ime_preedit.as_str()
        } else {
            ""
        };
        self.domain.apps.filtered(pre, self.domain.files.show_search)
    }

    pub(crate) fn launch_selected_app(&mut self) {
        let selected = self.domain.apps.selected;
        let scroll = self.domain.apps.scroll;
        let results = self.filtered_apps();
        if results.is_empty() {
            return;
        }
        if let Some(&(orig_idx, _)) = results.get(selected)
            && ui::apps_tab::visible_app_target(
                &self.domain.drawer.hitboxes, selected, scroll, orig_idx,
            )
        {
            self.dispatch(app::AppCommand::Click(ui::ClickAction::LaunchApp(orig_idx)));
        } else {
            // First Enter brings selection back into view. Only a subsequent
            // Enter after the matching frame is drawn may launch this app.
            self.domain.apps.selected = scroll.min(results.len() - 1);
            self.domain.apps.follow_selected = true;
            self.domain.drawer.anim_app_sel_vis = 0.0;
            self.domain.drawer.dirty = true;
        }
    }

    pub(crate) fn disarm_submit(&mut self) {
        self.domain.drawer.disarm_submit();
    }

    fn step_animations(&mut self) -> bool {
        let app_sel_vis = self
            .domain
            .apps
            .selected
            .saturating_sub(self.domain.apps.scroll);
        let ai_empty_hero = self.domain.ai.messages.is_empty()
            && self.domain.ai.streaming.trim().is_empty()
            && self.domain.ai.error.trim().is_empty()
            && self.domain.ai.auth_prompt.is_none();
        use ui::ClickAction;
        let menu_trigger = match self.domain.drawer.active_tab {
            TabId::Ai => {
                let ai = &self.domain.ai;
                if let Some(selector) = ai.selector {
                    Some(ClickAction::AiToggleSelector(selector))
                } else if ai.effort_menu_open {
                    Some(ClickAction::AiToggleEffortMenu)
                } else {
                    ai.is_cmd_palette_visible().then_some(ClickAction::AiToggleCmdPalette)
                }
            }
            TabId::System if self.domain.kbd.kbd_menu_open => Some(ClickAction::ToggleKbdMenu),
            _ => None,
        };
        self.domain
            .drawer
            .step_animations(state::drawer::AnimationInput {
                ai_scroll: self.domain.ai.scroll,
                output_font_size: self.domain.theme.ui_config.output_font_size,
                hist_page: self.domain.translate.history_page,
                app_sel_vis,
                ai_generating: self.domain.ai.generating,
                ai_stream_fading: self.domain.ai.has_active_stream_fade(),
                ai_empty_hero,
                ai_hero_loop: self.domain.theme.ui_config.ai_hero_loop_refresh,
                translate_running: self.domain.translate.running,
                menu_trigger,
                apps_view: self.domain.apps.last_app_view,
            })
    }

    pub(crate) fn update_layout_and_draw(&mut self) {
        if self.domain.drawer.surface_mode == SurfaceMode::None
            || !self.domain.drawer.configured
            || self.runtime.renderer.is_none()
        {
            return;
        }
        // A configure can still refer to the previous column width. Reflowing the
        // editor at rail width would change its scroll position and line wrapping.
        if self.domain.drawer.width != self.domain.drawer.dock_width() {
            return;
        }
        let control_visible = self.domain.control_active();
        if control_visible && !self.domain.control.visible {
            self.refresh_control();
        }
        self.domain.control.visible = control_visible;
        let hub_visible = !self.domain.drawer.compact && self.domain.drawer.active_tab == TabId::System
            && self.domain.kbd.system_tab == state::kbd_state::SystemSubTab::KeyHub;
        if hub_visible && !self.domain.hub.visible {
            self.dispatch(app::AppCommand::Click(ui::ClickAction::KeyHub(
                state::keyhub::Action::Refresh,
            )));
        }
        if hub_visible {
            self.domain.hub.visible = true;
        } else if self.domain.hub.visible {
            self.domain.hub.hide();
        }
        if self.domain.drawer.active_tab == TabId::System {
            if self.domain.kbd.keymap.layers.is_empty() {
                self.domain.kbd.keymap = load_kbd_keymap();
            }
            if self.domain.kbd.cheatsheet_sections.is_empty() {
                self.domain.kbd.cheatsheet_sections = load_mango_keybinds(self.domain.theme.ui_config.language);
            }
        }

        let Some(mut renderer) = self.runtime.renderer.take() else {
            return;
        };
        let mut scene = ui::layout::build_drawer_scene(
            &mut self.domain,
            &self.runtime.wl.ime_preedit,
            &mut renderer,
        );
        let inspection = self.runtime.inspector.draw(
            &mut scene,
            &self.domain,
            self.runtime.wl.alt_only(),
            &mut renderer,
        );
        self.sync_term_pty_size();
        if let Some([ix, iy, iw, ih]) = scene.desired_ime_rect
            && !self.domain.locus.is_open
        {
            self.update_ime_cursor_rect(ix, iy, iw, ih, self.domain.drawer.scale);
        }
        // Queue before wgpu commits the buffer. Keep serving events while
        // the compositor displays it and draw the latest dirty state on frame.
        let wl = &mut self.runtime.wl;
        if let Some(layer) = &wl.layer_surface
            && wl.drawer_pacing.request()
        {
            let surface = layer.wl_surface();
            surface.frame(&wl.qh, FrameCallbackData(surface.clone()));
        }
        match renderer.render_with_overlay(
            &self.domain.theme.theme,
            &scene.capsules,
            &scene.icons,
            &scene.texts,
            &scene.overlay_capsules,
            &scene.overlay_icons,
            &scene.overlay_texts,
        ) {
            Ok(true) => {
                self.runtime.wl.drawer_pacing.presented(std::time::Instant::now());
                if let Some(window) = self.runtime.accessibility.as_mut() {
                    let d = &self.domain.drawer;
                    let bounds = neuzot_ui::accessibility::Rect::new(0., 0., d.width.into(), d.height.into());
                    window.present("Neuzot Drawer", bounds, d.drawer_focused && !self.domain.locus.is_open, |frame| {
                        accessibility::build(&self.domain, &scene, frame);
                    });
                }
                // Never publish a new launch target for a frame that failed to draw.
                self.runtime.inspector.present(inspection);
                self.domain.drawer.hitboxes = scene.hitboxes;
                self.domain.drawer.dirty = false;
            }
            // No frame was presented (surface lost/outdated/timeout): keep the
            // dirty flag so the next tick retries instead of leaving a stale frame.
            Ok(false) => {}
            Err(e) => {
                eprintln!("Render error: {e}");
                self.domain.drawer.dirty = false;
            }
        }
        self.runtime.renderer = Some(renderer);
    }

    fn hot_reload_configs(&mut self) {
        let previous = self.domain.theme.ui_config.language;
        if self.hot_reload_theme_configs() {
            let lang = self.domain.theme.ui_config.language;
            if previous != lang {
                self.domain.kbd.cheatsheet_sections = load_mango_keybinds(lang);
                if self.domain.locus.is_open {
                    self.domain.locus.guide_hotkeys = state::locus_state::load_mango_guide_hotkeys(lang);
                }
            }
            self.domain.drawer.dirty = true;
            if self.domain.locus.is_open {
                self.runtime.locus_surface.dirty = true;
            }
        }
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.first().map(|s| s.as_str()) == Some("zoom") {
        zoom::run_zoom();
        return;
    }
    if args.first().map(|s| s.as_str()) == Some("ipc") {
        let cmd_args = &args[1..];
        if cmd_args.is_empty() {
            eprintln!(
                "Usage: neuzot-drawer ipc <drawer toggle|tab ai|tab dashboard|tab translate|tab apps|tab files|tab term|tab system|tab memo|theme toggle|quit>"
            );
            std::process::exit(1);
        }
        if let Err(e) = ipc::send_ipc_command(cmd_args) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }

    let replace = args.iter().any(|a| a == "--replace");
    if ipc::is_daemon_running() {
        if !replace {
            eprintln!("neuzot-drawer is already running. Use --replace to restart.");
            std::process::exit(0);
        }
        if let Err(e) = ipc::request_daemon_quit() {
            eprintln!("Failed to stop the running neuzot-drawer: {e}");
            std::process::exit(1);
        }
        if !ipc::wait_for_daemon_exit(Duration::from_secs(2)) {
            eprintln!("Timed out waiting for the running neuzot-drawer to exit.");
            std::process::exit(1);
        }
    }

    run_daemon();
}

fn dispatch_timeout(
    animating: bool,
    retry_frame: bool,
    visible: bool,
    osd: Option<Duration>,
) -> Option<Duration> {
    let next = if animating {
        Some(Duration::from_millis(8))
    } else if retry_frame {
        Some(Duration::from_millis(32))
    } else if visible {
        Some(Duration::from_millis(200))
    } else {
        None
    };
    next.into_iter().chain(osd).min()
}

#[test]
fn idle_overlay_still_wakes_for_redraw_and_expiry() {
    let ms = |n| Some(Duration::from_millis(n));
    assert_eq!(dispatch_timeout(false, false, false, None), None);
    assert_eq!(dispatch_timeout(false, false, true, None), ms(200));
    assert_eq!(dispatch_timeout(false, true, false, None), ms(32));
    assert_eq!(dispatch_timeout(true, true, true, None), ms(8));
    assert_eq!(dispatch_timeout(false, true, false, ms(3)), ms(3));
}

fn run_daemon() {
    let conn = Connection::connect_to_env().expect("Failed to connect to Wayland display");
    let (globals, event_queue) = wayland_client::globals::registry_queue_init(&conn)
        .expect("Failed to init Wayland registry");
    let qh = event_queue.handle();

    let compositor_state =
        CompositorState::bind(&globals, &qh).expect("wl_compositor not available");
    let layer_shell = LayerShell::bind(&globals, &qh).expect("wlr_layer_shell not available");
    let cursor_shape_manager = CursorShapeManager::bind(&globals, &qh).ok();
    let text_input_manager: Option<ZwpTextInputManagerV3> = globals.bind(&qh, 1..=1, ()).ok();

    let (volume_tx, volume_rx) = channel::channel();
    let (hub_tx, hub_rx) = channel::channel::<state::keyhub::Reply>();
    let (vault_tx, vault_rx) = channel::channel();
    std::thread::spawn(move || {
        let _ = state::keyhub::watch_changes(|| vault_tx.send(()).is_ok());
    });
    let (pointer_status_tx, pointer_status_rx) = channel::channel();
    let (job_runs_tx, job_runs_rx) = channel::channel();
    let job_runs_tx = services::job_runs::spawn(job_runs_tx);
    let (files_tx, files_rx) = channel::channel();
    let files_tx = services::files::spawn(files_tx);
    let (preview_tx, preview_rx) = channel::sync_channel(3);
    let preview_tx = services::file_preview::spawn(preview_tx);
    let (ai_tx, ai_rx) = channel::channel::<AiEvent>();

    let (ipc_tx, ipc_rx) = channel::channel::<IpcCommand>();
    let (store_tx, store_rx) = channel::channel::<StoreEvent>();
    let store_client = StoreClientHandle::spawn(store_tx);
    store_client
        .send(crate::services::store_client::StoreRequest::RefreshAll { scope_space: None });
    let (control_tx, control_rx) = channel::channel::<ControlEvent>();
    let control_client = ControlClientHandle::spawn(control_tx);
    let (term_tx, term_rx) = channel::channel::<services::term_pty::TermEvent>();
    let (terminal_copy_tx, terminal_copy_rx) = channel::channel::<(u64, bool)>();
    let persisted = load_persisted_drawer_state();
    let files_config = config::load_app_config().apps;
    let initial_view = state::apps_state::AppsViewMode::from(files_config.view_mode);
    let mut drawer = DrawerWindowState::new(
        persisted.font_size,
        persisted.drawer_width,
        persisted.width_preset,
    )
    .with_side(persisted.side);
    drawer.anim_apps_view_t = initial_view.position();

    let domain = DomainState {
        memo: Default::default(),
        drawer,
        theme: {
            let (ui_config, ui_config_mtime) = config::load_ui_config();
            let colors_css_mtime = std::fs::metadata(theme::colors_css_path())
                .and_then(|m| m.modified())
                .ok();
            let system_color_scheme_dark =
                theme::current_system_color_scheme().contains("prefer-dark");
            let theme = theme::Theme::from_mode_with_accent(
                persisted.theme_mode,
                persisted.accent_override.as_deref(),
            );
            ThemeState::new(
                theme,
                persisted.accent_override,
                system_color_scheme_dark,
                ui_config,
                ui_config_mtime,
                colors_css_mtime,
                std::time::Instant::now() - Duration::from_secs(1),
            )
        },
        mango: MangoState::default(),
        ai: AiState::from_config()
            .with_sessions(crate::services::ai_history::load_ai_sessions()),
        translate: TranslateState::new(
            load_translate_history(),
            load_glossary(),
            tr_popup::PopupTranslateConfig::load(),
        ),
        apps: {
            let all_apps = load_desktop_apps();
            let frecency = load_app_frecency(&all_apps);
            AppsState::new(all_apps)
                .with_frecency(frecency)
                .with_view_mode(initial_view)
        },
        files: state::files::FilesState::new(paths::home_dir()).with_config(&files_config),
        hub: Default::default(),
        kbd: KbdState::new(load_kbd_keymap()),
        locus: LocusState::new(),
        control: ControlState::new(),
    };

    let wl = WaylandHandles {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor_state,
        layer_shell,
        conn: conn.clone(),
        qh,
        layer_surface: None,
        drawer_pacing: Default::default(),
        pointer: None,
        cursor_shape_manager,
        cursor_shape_device: None,
        pointer_enter_serial: 0,
        drawer_pointer: Default::default(),
        current_cursor_shape: Shape::Default,
        keyboard: None,
        text_input_manager,
        text_input: None,
        shift_down: false,
        ctrl_down: false,
        alt_down: false,
        super_down: false,
        ime_preedit: String::new(),
        ime_pending_preedit: None,
        ime_pending_commit: None,
        ime_cursor_rect: [24, 140, 2, 24],
    };

    let (accessibility_tx, accessibility_rx) = channel::channel();
    let mut state = AppState {
        runtime: ShellRuntime {
            accessibility_tx,
            accessibility: None,
            inspector: Default::default(),
            renderer: None,
            osd: osd::VolumeOsd::new(services::volume::Worker::spawn(volume_tx)),
            locus_surface: locus_controller::LocusSurface::new(),
            wl,
            pending_drawer_close: false,
            native_drawer_focus: mango_ipc::query_comp_json("status").is_some_and(|status| {
                status["native_drawer_focus"] == true
                    && std::env::var("WAYLAND_DISPLAY").is_ok_and(|name| status["socket"] == name)
            }),
            drawer_watch_active: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            hub_tx,
            pointer_status_tx,
            job_runs_tx,
            files_tx,
            preview_tx,
            ai_tx,
            terminal_copy_tx,
            ai_stdin_tx: None,
            ipc_tx,
            store_client,
            control_client,
            clipboard_history: services::clipboard_store::ClipboardHistoryHandle::start_watching(),
            clipboard_requests: std::collections::HashMap::new(),
            clipboard_next_id: 0,
            term_pty: services::term_pty::TermPtyService::new(term_tx),
        },
        domain,
    };

    let mut event_loop: EventLoop<AppState> =
        EventLoop::try_new().expect("Failed to create calloop EventLoop");
    if state.domain.ai.cli_backend == "agy" {
        state.execute_effects(vec![app::SideEffect::LoadAgyModels]);
    }
    let loop_handle: LoopHandle<AppState> = event_loop.handle();

    loop_handle.insert_source(accessibility_rx, |event, _, state| {
        if let channel::Event::Msg(event) = event {
            state.accessibility_event(event);
        }
    }).expect("Failed to insert accessibility events");
    WaylandSource::new(conn, event_queue)
        .insert(loop_handle.clone())
        .expect("Failed to insert WaylandSource");

    let (apps_tx, apps_rx) = channel::channel();
    apps::watch_apps(move |apps| apps_tx.send(apps).is_ok());
    loop_handle.insert_source(apps_rx, |event, _, state| {
        if let channel::Event::Msg(apps) = event {
            state.refresh_apps(apps);
        }
    }).expect("Failed to insert app catalog events");

    let (mango_tx, mango_rx) = channel::channel::<MangoEvent>();
    mango_ipc::spawn_watchers(mango_tx);
    loop_handle
        .insert_source(mango_rx, |event, _, state| {
            if let channel::Event::Msg(ev) = event {
                match ev {
                    MangoEvent::WindowsChanged(windows) => {
                        if state.domain.mango.moving.is_some_and(|id| {
                            !windows.iter().any(|w| w.id == id && w.is_focused)
                        }) {
                            state.domain.mango.moving = None;
                        }
                        state.domain.mango.windows = windows;
                        state.domain.drawer.dirty = true;
                    }
                    MangoEvent::TagsUpdated {
                        active_tag,
                        layout,
                    } => {
                        let prev_tag = state.domain.mango.active_tag;
                        state.domain.mango.active_tag = active_tag;
                        state.domain.mango.layout = layout;
                        if prev_tag != active_tag
                            && let Some(sp) = state.domain.locus.space_for_tag(active_tag)
                            && !sp
                                .name
                                .eq_ignore_ascii_case(&state.domain.locus.active_space)
                        {
                            let new_space = sp.name.clone();
                            state.domain.locus.active_space = new_space.clone();
                            state.runtime.store_client.send(
                                crate::services::store_client::StoreRequest::SetActiveSpace(
                                    new_space,
                                ),
                            );
                        }
                        if state.domain.drawer.surface_mode != SurfaceMode::None {
                            state.domain.drawer.dirty = true;
                        }
                    }
                }
            }
        })
        .expect("Failed to insert mango_rx");

    loop_handle
        .insert_source(volume_rx, |event, _, state| {
            if let channel::Event::Msg(update) = event {
                state.show_volume(update);
            }
        })
        .expect("Failed to insert volume_rx");
    loop_handle
        .insert_source(terminal_copy_rx, |event, _, state| {
            if let channel::Event::Msg((id, ok)) = event {
                state.dispatch(app::AppCommand::TerminalCopyDone { id, ok });
            }
        })
        .expect("Failed to insert terminal_copy_rx");
    loop_handle
        .insert_source(term_rx, |event, _, state| {
            if let channel::Event::Msg(term_event) = event {
                match term_event {
                    services::term_pty::TermEvent::Clipboard(text) => {
                        services::process::copy_to_clipboard(&text);
                    }
                    services::term_pty::TermEvent::Output
                    | services::term_pty::TermEvent::Exited => {
                        state.domain.kbd.term_snapshot_pending = true;
                        if state.domain.drawer.surface_mode == SurfaceMode::Drawer
                            && state.domain.drawer.active_tab == TabId::Term
                        {
                            state.domain.drawer.dirty = true;
                        }
                    }
                }
            }
        })
        .expect("Failed to insert term_rx");
    loop_handle
        .insert_source(store_rx, |event, _, state| {
            if let channel::Event::Msg(ev) = event {
                state.handle_store_event(ev);
            }
        })
        .expect("Failed to insert store_rx");

    loop_handle
        .insert_source(control_rx, |event, _, state| {
            if let channel::Event::Msg(ev) = event {
                state.handle_control_event(ev);
            }
        })
        .expect("Failed to insert control_rx");

    loop_handle
        .insert_source(vault_rx, |event, _, state| {
            if let channel::Event::Msg(()) = event {
                state.domain.hub.invalidate();
                state.domain.drawer.dirty = true;
            }
        })
        .expect("Failed to insert vault_rx");

    loop_handle
        .insert_source(hub_rx, |event, _, state| {
            if let channel::Event::Msg(reply) = event {
                if state.domain.hub.finish(reply)
                    && let Some((id, _)) = services::ai_backend::AI_BACKENDS.iter()
                        .find(|(id, _)| *id == state.domain.hub.snapshot.chat)
                {
                    let mut effects = Vec::new();
                    app::reducer::apply_backend(&mut state.domain, id, &mut effects);
                    state.execute_effects(effects);
                }
                state.domain.drawer.dirty = true;
            }
        })
        .expect("Failed to insert hub_rx");

    loop_handle
        .insert_source(pointer_status_rx, |event, _, state| {
            if let channel::Event::Msg(caps) = event {
                state.dispatch(app::AppCommand::PointerCapabilities(caps));
            }
        })
        .expect("Failed to insert pointer capability events");

    loop_handle
        .insert_source(job_runs_rx, |event, _, state| {
            if let channel::Event::Msg(reply) = event {
                state.handle_job_run_reply(reply);
            }
        })
        .expect("Failed to insert job_runs_rx");

    loop_handle
        .insert_source(files_rx, |event, _, state| {
            if let channel::Event::Msg(reply) = event {
                use services::files::ResultData;
                match reply.result {
                    Ok(ResultData::RecentDownloads(result)) => {
                        state.finish_recent_downloads(reply.serial, result);
                    }
                    _ => {
                        let effects = state.domain.finish_files(reply);
                        state.execute_effects(effects);
                    }
                }
            }
        })
        .expect("Failed to insert files_rx");

    loop_handle
        .insert_source(preview_rx, |event, _, state| {
            if let channel::Event::Msg(reply) = event
                && state.domain.files.preview.receive(reply)
            {
                state.domain.drawer.dirty = true;
            }
        })
        .expect("Failed to insert preview_rx");

    loop_handle
        .insert_source(ai_rx, |event, _, state| {
            if let channel::Event::Msg(ev) = event {
                match ev {
                    AiEvent::AgyModels(models) => {
                        state.domain.ai.agy_loading = false;
                        state.domain.ai.agy_models = models;
                        state.domain.ai.selector_row = None;
                        state.domain.drawer.dirty = true;
                    }
                    AiEvent::ChatChunk { gen_id, text } => {
                        if state.domain.ai.push_chunk(gen_id, &text)
                            && state.domain.drawer.surface_mode == SurfaceMode::Drawer
                            && state.domain.drawer.active_tab == TabId::Ai
                        {
                            state.domain.drawer.dirty = true;
                        }
                    }
                    AiEvent::ChatStderr { gen_id, text } => {
                        if state.domain.ai.push_stderr(gen_id, &text)
                            && state.domain.drawer.surface_mode == SurfaceMode::Drawer
                            && state.domain.drawer.active_tab == TabId::Ai
                        {
                            state.domain.drawer.dirty = true;
                        }
                    }
                    AiEvent::ChatDone { gen_id, ok, err } => {
                        if gen_id == state.domain.ai.gen_id {
                            state.runtime.ai_stdin_tx = None;
                        }
                        if state.domain.ai.finish_stream(gen_id, ok, err) {
                            if state.domain.ai.archive_current_session() {
                                crate::services::ai_history::save_ai_sessions(
                                    &state.domain.ai.sessions,
                                );
                            }
                            if state.domain.drawer.surface_mode == SurfaceMode::Drawer
                                && state.domain.drawer.active_tab == TabId::Ai
                            {
                                state.domain.drawer.dirty = true;
                            }
                        }
                    }
                    AiEvent::FilePicked { gen_id, path } => {
                        if gen_id != state.domain.ai.gen_id {
                            return;
                        }
                        if !state.domain.ai.can_add_attachment() {
                            state.runtime.osd.trigger_toast(
                                state.domain.theme.ui_config.language.pick("첨부 파일은 최대 4개까지 가능합니다", "Attach up to four files"),
                                &state.runtime.wl.compositor_state,
                                &state.runtime.wl.layer_shell,
                                &state.runtime.wl.qh,
                                &state.runtime.wl.conn,
                            );
                        } else {
                            match crate::services::ai_backend::load_file_attachment(&path) {
                                Ok(att) => {
                                    if state.domain.ai.push_attachment(att)
                                        && state.domain.drawer.surface_mode == SurfaceMode::Drawer
                                    {
                                        state.domain.drawer.dirty = true;
                                    }
                                }
                                Err(e) => {
                                    state.runtime.osd.trigger_toast(
                                        &e,
                                        &state.runtime.wl.compositor_state,
                                        &state.runtime.wl.layer_shell,
                                        &state.runtime.wl.qh,
                                        &state.runtime.wl.conn,
                                    );
                                }
                            }
                        }
                    }
                    AiEvent::TranslateChunk { gen_id, text }
                        if gen_id == state.domain.translate.gen_id =>
                    {
                        state.domain.translate.result.push_str(&text);
                        if state.domain.drawer.surface_mode == SurfaceMode::Drawer
                            && state.domain.drawer.active_tab == TabId::Translate
                        {
                            state.domain.drawer.dirty = true;
                        }
                    }
                    AiEvent::TranslateDone { gen_id, ok, err }
                        if gen_id == state.domain.translate.gen_id =>
                    {
                        state.domain.translate.running = false;
                        let source = state.domain.translate.pending_source.take();
                        if ok && let Some(src) = source {
                            let res = state.domain.translate.result.clone();
                            let lang = state.domain.translate.target_lang.clone();
                            if state.domain.translate.record_history(&src, &res, &lang) {
                                save_translate_history(&state.domain.translate.history);
                            }
                        } else if let Some(e) = err {
                            state.domain.translate.error = e;
                        }
                        if state.domain.drawer.surface_mode == SurfaceMode::Drawer
                            && state.domain.drawer.active_tab == TabId::Translate
                        {
                            state.domain.drawer.dirty = true;
                        }
                    }
                    AiEvent::ClipboardDone { request_id, text } => {
                        state.handle_clipboard_result(request_id, &text);
                    }
                    _ => {}
                }
            }
        })
        .expect("Failed to insert ai_rx");

    // Keep the identity-checked socket guard alive for the whole daemon loop.
    let _ipc_socket = match ipc::spawn_ipc_server(state.runtime.ipc_tx.clone()) {
        Ok(guard) => guard,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    loop_handle
        .insert_source(ipc_rx, |event, _, state| {
            if let channel::Event::Msg(cmd) = event {
                app::ipc_dispatch::dispatch_ipc(state, cmd);
            }
        })
        .expect("Failed to insert ipc_rx");

    state.domain.drawer.enter_compact();
    state.show_drawer(None);

    let mut was_animating = false;
    let mut was_osd_animating = false;
    let mut next_sidebar_refresh = None;
    let mut next_metrics = None;
    while !state.domain.drawer.should_quit {
        if state.domain.ai.dashboard_return.is_some() && !state.domain.drawer.compact
            && state.domain.drawer.surface_mode == SurfaceMode::Drawer {
            let now = std::time::Instant::now();
            use services::control_backend::DashboardQuery;
            let control = &state.domain.control;
            let query = if control.dashboard_page == state::control_state::DashboardPage::Activity {
                DashboardQuery::Activity(control.activity.epoch)
            } else {
                DashboardQuery::Metrics(services::agent_metrics::Query {
                    week: control.dashboard_week,
                    light: state.domain.theme.theme.is_light > 0.5,
                })
            };
            if next_metrics.is_none_or(|(old, due)| old != query || now >= due)
                && state.runtime.control_client.refresh_metrics(query)
            {
                next_metrics = Some((query, now + std::time::Duration::from_secs(5)));
            }
        } else {
            next_metrics = None;
        }
        if (state.domain.drawer.sidebar_open || state.domain.ai.dashboard_return.is_some()) && state.domain.drawer.surface_mode == SurfaceMode::Drawer {
            let now = std::time::Instant::now();
            if next_sidebar_refresh.is_none_or(|deadline| now >= deadline) {
                state.refresh_sidebar();
                next_sidebar_refresh = Some(now + std::time::Duration::from_secs(5));
            }
        } else {
            next_sidebar_refresh = None;
        }
        let retry_frame = [
            (state.domain.drawer.dirty, &state.runtime.renderer),
            (
                state.runtime.locus_surface.dirty,
                &state.runtime.locus_surface.renderer,
            ),
            (state.runtime.osd.dirty, &state.runtime.osd.renderer),
        ]
        .iter()
        .any(|(dirty, r)| *dirty && r.as_ref().is_some_and(|r| r.needs_frame_retry()));
        let frame_wait = state.runtime.wl.drawer_pacing.remaining(std::time::Instant::now());
        let timeout = dispatch_timeout(
            (was_animating && frame_wait.is_none()) || was_osd_animating,
            retry_frame,
            state.domain.drawer.surface_mode != SurfaceMode::None || state.domain.locus.is_open,
            state.runtime.osd.remaining_timeout(),
        )
        .into_iter()
        .chain(frame_wait.filter(|_| state.domain.drawer.dirty || was_animating))
        .min();
        if let Err(err) = event_loop.dispatch(timeout, &mut state) {
            if is_disconnect(&err) {
                break;
            }
            panic!("EventLoop dispatch failed: {err:?}");
        }
        state.domain.memo.sync_search();
        if state.domain.memo.autosave() {
            state.domain.drawer.dirty = true;
        }
        // Multiple PTY reads in one dispatch share the latest parsed screen.
        if state.domain.kbd.term_snapshot_pending {
            state.refresh_term_snapshot();
        }
        if state.runtime.locus_surface.pending_close {
            state.close_locus();
        }
        if state.runtime.osd.pending_close {
            state.runtime.osd.pending_close = false;
            state.runtime.osd.close(&state.runtime.wl.conn);
        }
        if state.runtime.pending_drawer_close {
            state.runtime.pending_drawer_close = false;
            state.close_locus();
            state.close_drawer();
        }
        state.sync_file_preview();
        if state.domain.drawer.surface_mode != SurfaceMode::None {
            state.hot_reload_configs();
            if let Some(until) = state.domain.drawer.copied_feedback_until
                && std::time::Instant::now() >= until
            {
                state.domain.drawer.copied_feedback_until = None;
                if state.domain.files.notice == Some(state::files::Notice::Copied) {
                    state.domain.files.notice = None;
                }
                state.domain.drawer.copied_msg_idx = None;
                state.domain.drawer.copied_code_block = None;
                state.domain.drawer.dirty = true;
            }
            was_animating = state.step_animations();
            if was_animating {
                state.domain.drawer.dirty = true;
            }
            if state.domain.drawer.surface_mode == SurfaceMode::Drawer
                && state.domain.drawer.drawer_focused
                && matches!(
                    state.domain.drawer.active_tab,
                    TabId::Ai | TabId::Translate | TabId::Files | TabId::Memo
                )
                && state.domain.active_input().is_some()
            {
                let vis = (state.domain.drawer.cursor_blink_epoch.elapsed().as_millis() / 530)
                    .is_multiple_of(2);
                if vis != state.domain.drawer.cursor_visible {
                    state.domain.drawer.cursor_visible = vis;
                    state.domain.drawer.dirty = true;
                }
            } else if !state.domain.drawer.cursor_visible {
                state.domain.drawer.cursor_visible = true;
            }
        } else {
            was_animating = false;
        }
        if state.domain.locus.is_open {
            state.hot_reload_configs();
            let vis = (state
                .runtime
                .locus_surface
                .cursor_blink_epoch
                .elapsed()
                .as_millis()
                / 530)
                .is_multiple_of(2);
            if vis != state.runtime.locus_surface.cursor_visible {
                state.runtime.locus_surface.cursor_visible = vis;
                state.runtime.locus_surface.dirty = true;
            }
        }
        was_osd_animating = state.runtime.osd.step(&state.runtime.wl.conn);
        // Configure events still draw the new size immediately.
        if state.domain.drawer.dirty
            && state.runtime.wl.drawer_pacing.remaining(std::time::Instant::now()).is_none()
        {
            state.update_layout_and_draw();
        }
        if state.runtime.locus_surface.dirty {
            state.render_locus();
        }
        if state.runtime.osd.dirty {
            state.runtime.osd.draw(
                &state.domain.theme.theme,
                state.domain.theme.ui_config.language,
                wayland::layer_scale(state.runtime.osd.layer_surface.as_ref()),
            );
        }
    }
    state.close_locus();
    state.close_drawer();
    state.runtime.osd.close(&state.runtime.wl.conn);
    kill_pid(&state.domain.ai.pid);
    kill_pid(&state.domain.translate.pid);
}

fn is_disconnect(err: &CalloopError) -> bool {
    use std::io::ErrorKind::*;
    match err {
        CalloopError::IoError(io) => matches!(
            io.kind(),
            BrokenPipe | ConnectionReset | ConnectionAborted | NotConnected | UnexpectedEof
        ),
        // Calloop wraps errors returned by WaylandSource in OtherError.
        CalloopError::OtherError(source) => {
            source.downcast_ref::<CalloopError>().is_some_and(is_disconnect)
        }
        _ => false,
    }
}

#[test]
fn dispatch_disconnects_exclude_unrelated_errors() {
    use std::io::ErrorKind::*;
    for (kind, expected) in [
        (BrokenPipe, true),
        (ConnectionReset, true),
        (PermissionDenied, false),
        (WouldBlock, false),
    ] {
        let direct = CalloopError::IoError(kind.into());
        assert_eq!(is_disconnect(&direct), expected);
        let wrapped = CalloopError::OtherError(Box::new(direct));
        assert_eq!(is_disconnect(&wrapped), expected);
    }
}
