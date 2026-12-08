pub mod config;
mod app;
mod apps;
mod cheatsheet;
mod control_controller;
mod input_edit;
mod ipc;
mod locus_controller;
mod mango_ipc;
mod osd;
mod paths;
mod renderer;
mod runtime;
mod services;
mod state;
mod theme;
mod tr_popup;
mod ui;
mod wayland;
mod zoom;

use smithay_client_toolkit::{
    compositor::CompositorState,
    output::OutputState,
    reexports::{
        calloop::{EventLoop, LoopHandle, channel},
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
    process::{kill_pid, load_cli_backend},
    qmk_service::load_kbd_keymap,
    store_client::{StoreClientHandle, StoreEvent},
    translate_store::{load_glossary, load_translate_history, save_translate_history},
};
pub(crate) use crate::state::drawer::{
    CHEATSHEET_HEIGHT, CHEATSHEET_WIDTH, DRAWER_WIDTH, OutputTextBox, SurfaceMode,
};
use crate::state::{
    DomainState, TabId,
    ai_state::AiState,
    apps_state::AppsState,
    control_state::ControlState,
    drawer::DrawerWindowState,
    kbd_state::KbdState,
    locus_state::LocusState,
    theme_state::ThemeState,
    translate_state::TranslateState,
};
use crate::wayland::WaylandHandles;

pub(crate) const TERM_PRESETS: [(&str, &str, &str); 6] = [
    ("btop", "시스템 모니터", "kitty -e btop"),
    ("nvtop", "GPU 모니터", "kitty -e nvtop"),
    (
        "Tui typing",
        "Corne 타이핑 연습",
        "kitty -e $HOME/.local/bin/rice-type",
    ),
    (
        "corne",
        "QMK 빌드 · 플래싱",
        "kitty -e $HOME/.local/src/KBD/corne47/flash.sh",
    ),
    ("power", "전원 메뉴", "wlogout"),
    ("lazygit", "깃워크트리", "kitty -e lazygit"),
];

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
            let w = self.domain.drawer.effective_width();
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
            let w = self.domain.drawer.effective_width();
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
        if let Some(t) = tab {
            self.domain.drawer.active_tab = t;
        }

        if self.domain.drawer.active_tab == TabId::Translate {
            self.maybe_autoload_primary_translate();
        }
        if self.domain.drawer.active_tab == TabId::Term
            && self.domain.kbd.term_mode == state::kbd_state::TermSubMode::Cli
        {
            let (cols, rows) = self.domain.kbd.desired_term_grid;
            self.runtime.term_pty.ensure_started(cols, rows);
            self.refresh_term_snapshot();
        }

        if matches!(
            self.domain.drawer.surface_mode,
            SurfaceMode::Cheatsheet | SurfaceMode::Locus | SurfaceMode::ControlCenter
        ) {
            self.close_drawer();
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
        if self.domain.drawer.active_tab == TabId::Apps {
            self.domain.apps.input.text.clear();
            self.domain.apps.input.cursor = 0;
            self.domain.apps.reset_selection();
            self.clear_selection();
        }

        let surface = self.runtime.wl.compositor_state.create_surface(&self.runtime.wl.qh);
        let layer_surface = self.runtime.wl.layer_shell.create_layer_surface(
            &self.runtime.wl.qh,
            surface,
            Layer::Top,
            Some("rice-shell-drawer"),
            None,
        );
        let dw = self.domain.drawer.effective_width();
        layer_surface.set_anchor(self.drawer_anchor());
        layer_surface.set_size(dw, 0);
        layer_surface.set_exclusive_zone(dw as i32);
        layer_surface.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer_surface.commit();

        self.runtime.wl.layer_surface = Some(layer_surface);
        self.domain.drawer.configured = false;
        self.domain.drawer.surface_mode = SurfaceMode::Drawer;
        self.domain.drawer.drawer_focused = true;
        self.domain.drawer.anim_hero_scramble_epoch = std::time::Instant::now();
        self.domain.drawer.dirty = true;
        self.spawn_drawer_outside_click_watcher();
    }

    pub(crate) fn spawn_drawer_outside_click_watcher(&mut self) {
        use std::fs::OpenOptions;
        use std::io::Read;
        use std::os::unix::fs::OpenOptionsExt;
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };

        self.runtime.drawer_watch_active.store(false, Ordering::SeqCst);
        let flag = Arc::new(AtomicBool::new(true));
        self.runtime.drawer_watch_active = Arc::clone(&flag);
        let drawer_w = self.domain.drawer.effective_width() as i32;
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
                poll_delay = if saw_event { 15 } else { (poll_delay * 2).min(100) };
                if saw_click
                    && let Ok(out) = mango_ipc::mmsg_command().args(["get", "cursorpos"]).output()
                    && out.status.success()
                    && let Ok(v) = serde_json::from_slice::<serde_json::Value>(&out.stdout)
                    && let Some(cx) = v
                        .get("x")
                        .and_then(|x| x.as_f64())
                        .map(|n| n.round() as i32)
                {
                    let mon_name = v.get("monitor").and_then(|m| m.as_str()).unwrap_or("");
                    let (mut mx, mut mw) = (0i32, 5120i32);
                    if !mon_name.is_empty()
                        && let Ok(mout) = mango_ipc::mmsg_command()
                            .args(["get", "monitor", mon_name])
                            .output()
                        && mout.status.success()
                        && let Ok(mv) = serde_json::from_slice::<serde_json::Value>(&mout.stdout)
                    {
                        mx = mv.get("x").and_then(|x| x.as_f64()).unwrap_or(0.0).round() as i32;
                        mw = mv
                            .get("width")
                            .and_then(|x| x.as_f64())
                            .unwrap_or(5120.0)
                            .round() as i32;
                    }
                    // 드로어 위치(좌/우)에 따라 바깥 클릭 판정
                    let clicked_outside = match drawer_side {
                        crate::state::drawer::DrawerSide::Right => cx < mx + mw - drawer_w,
                        crate::state::drawer::DrawerSide::Left => cx > mx + drawer_w,
                    };
                    if clicked_outside {
                        flag.store(false, Ordering::SeqCst);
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
        self.domain.drawer.drawer_focused = focused;
        if let Some(ref layer) = self.runtime.wl.layer_surface {
            layer.set_keyboard_interactivity(if focused {
                KeyboardInteractivity::Exclusive
            } else {
                KeyboardInteractivity::None
            });
            layer.commit();
        }
        if focused {
            self.spawn_drawer_outside_click_watcher();
        } else {
            self.runtime.drawer_watch_active
                .store(false, std::sync::atomic::Ordering::SeqCst);
            if let Some(ref ti) = self.runtime.wl.text_input {
                ti.disable();
                ti.commit();
            }
            self.runtime.wl.ime_preedit.clear();
        }
        self.domain.drawer.dirty = true;
    }

    pub(crate) fn open_cheatsheet(&mut self) {
        if self.domain.drawer.surface_mode != SurfaceMode::None {
            self.close_drawer();
        }
        self.domain.kbd.cheatsheet_sections = load_mango_keybinds();
        self.domain.kbd.cheatsheet_scroll = 0;

        let surface = self.runtime.wl.compositor_state.create_surface(&self.runtime.wl.qh);
        let layer_surface = self.runtime.wl.layer_shell.create_layer_surface(
            &self.runtime.wl.qh,
            surface,
            Layer::Overlay,
            Some("rice-shell-cheatsheet"),
            None,
        );
        layer_surface.set_anchor(Anchor::empty());
        layer_surface.set_size(CHEATSHEET_WIDTH, CHEATSHEET_HEIGHT);
        layer_surface.set_exclusive_zone(-1);
        layer_surface.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer_surface.commit();

        self.runtime.wl.layer_surface = Some(layer_surface);
        self.domain.drawer.configured = false;
        self.domain.drawer.surface_mode = SurfaceMode::Cheatsheet;
        self.domain.drawer.dirty = true;
    }

    pub(crate) fn close_drawer(&mut self) {
        self.runtime.drawer_watch_active
            .store(false, std::sync::atomic::Ordering::SeqCst);
        if self.domain.drawer.surface_mode == SurfaceMode::None {
            return;
        }
        if let Some(ref ti) = self.runtime.wl.text_input {
            ti.disable();
            ti.commit();
        }
        self.runtime.wl.ime_preedit.clear();
        self.domain.drawer.surface_mode = SurfaceMode::None;
        self.domain.drawer.configured = false;
        self.domain.drawer.hovered_action = None;
        self.domain.drawer.hitboxes.clear();
        self.domain.drawer.menu_open = false;
        self.domain.drawer.info_modal_open = false;
        self.domain.drawer.settings_modal_open = false;
        self.runtime.renderer = None;
        self.runtime.wl.layer_surface = None;
        let _ = self.runtime.wl.conn.flush();
    }

    pub(crate) fn filtered_apps(&self) -> Vec<(usize, &crate::apps::AppEntry)> {
        let pre = if self.domain.drawer.active_tab == TabId::Apps {
            self.runtime.wl.ime_preedit.as_str()
        } else {
            ""
        };
        self.domain.apps.filtered(pre)
    }

    pub(crate) fn launch_selected_app(&mut self) {
        let orig_idx = self
            .filtered_apps()
            .get(self.domain.apps.selected)
            .map(|(orig_idx, _)| *orig_idx);
        if let Some(orig_idx) = orig_idx {
            self.dispatch(app::AppCommand::Click(ui::ClickAction::LaunchApp(orig_idx)));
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
        self.domain.drawer.step_animations(
            self.domain.ai.scroll,
            self.domain.theme.ui_config.output_font_size,
            self.domain.translate.history_page,
            app_sel_vis,
            self.domain.ai.generating,
            self.domain.ai.has_active_stream_fade(),
            ai_empty_hero,
            self.domain.theme.ui_config.ai_hero_loop_refresh,
            self.domain.translate.running,
            self.domain.ai.is_cmd_palette_visible(),
            self.domain.apps.view_mode == state::apps_state::AppsViewMode::Grid,
        )
    }

    pub(crate) fn update_layout_and_draw(&mut self) {
        if self.domain.drawer.surface_mode == SurfaceMode::None
            || !self.domain.drawer.configured
            || self.runtime.renderer.is_none()
        {
            return;
        }
        if self.domain.drawer.surface_mode == SurfaceMode::Cheatsheet {
            let frame = ui::cheatsheet::build_cheatsheet_frame(&self.domain);
            let capsules = frame.capsules;
            let texts = frame.texts;
            let hitboxes = frame.hitboxes;
            self.domain.drawer.hitboxes = hitboxes;
            if let Some(ref mut renderer) = self.runtime.renderer
                && let Err(e) = renderer.render(&self.domain.theme.theme, &capsules, &[], &texts)
            {
                eprintln!("Render error: {e}");
            }
            self.domain.drawer.dirty = false;
            return;
        }
        if self.domain.drawer.surface_mode == SurfaceMode::Locus {
            let Some(mut renderer) = self.runtime.renderer.take() else {
                return;
            };
            let scene = ui::locus::build_locus_scene(
                &mut self.domain,
                &self.runtime.wl.ime_preedit,
                &mut renderer,
            );
            if let Some([ix, iy, iw, ih]) = scene.desired_ime_rect {
                self.update_ime_cursor_rect(ix, iy, iw, ih);
            }
            self.domain.drawer.hitboxes = scene.hitboxes;
            if let Err(e) = renderer.render_with_overlay(
                &self.domain.theme.theme,
                &scene.capsules,
                &scene.icons,
                &scene.texts,
                &scene.overlay_capsules,
                &scene.overlay_icons,
                &scene.overlay_texts,
            ) {
                eprintln!("Render error: {e}");
            }
            self.runtime.renderer = Some(renderer);
            self.domain.drawer.dirty = false;
            return;
        }
        if self.domain.drawer.surface_mode == SurfaceMode::ControlCenter {
            let scene = ui::control_center::build_control_center_scene(&mut self.domain);
            self.domain.drawer.hitboxes = scene.hitboxes;
            if let Some(ref mut renderer) = self.runtime.renderer
                && let Err(e) = renderer.render(
                    &self.domain.theme.theme,
                    &scene.capsules,
                    &scene.icons,
                    &scene.texts,
                )
            {
                eprintln!("Render error: {e}");
            }
            self.domain.drawer.dirty = false;
            return;
        }

        if self.domain.drawer.active_tab == TabId::Term {
            if self.domain.kbd.keymap.layers.is_empty() {
                self.domain.kbd.keymap = load_kbd_keymap();
            }
            if self.domain.kbd.cheatsheet_sections.is_empty() {
                self.domain.kbd.cheatsheet_sections = load_mango_keybinds();
            }
        }

        let Some(mut renderer) = self.runtime.renderer.take() else {
            return;
        };
        let scene =
            ui::layout::build_drawer_scene(&mut self.domain, &self.runtime.wl.ime_preedit, &mut renderer);
        self.sync_term_pty_size();
        if let Some([ix, iy, iw, ih]) = scene.desired_ime_rect {
            self.update_ime_cursor_rect(ix, iy, iw, ih);
        }
        self.domain.drawer.hitboxes = scene.hitboxes;
        if let Err(e) = renderer.render_with_overlay(
            &self.domain.theme.theme,
            &scene.capsules,
            &scene.icons,
            &scene.texts,
            &scene.overlay_capsules,
            &scene.overlay_icons,
            &scene.overlay_texts,
        ) {
            eprintln!("Render error: {e}");
        }
        self.runtime.renderer = Some(renderer);
        self.domain.drawer.dirty = false;
    }

    fn hot_reload_configs(&mut self) {
        if self.hot_reload_theme_configs() {
            self.domain.drawer.dirty = true;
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
                "Usage: rice-shell ipc <drawer toggle|tab ai|tab translate|tab apps|tab term|theme toggle|quit>"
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
            eprintln!("rice-shell is already running. Use --replace to restart.");
            std::process::exit(0);
        }
        if let Err(e) = ipc::request_daemon_quit() {
            eprintln!("Failed to stop the running rice-shell: {e}");
            std::process::exit(1);
        }
        if !ipc::wait_for_daemon_exit(Duration::from_secs(2)) {
            eprintln!("Timed out waiting for the running rice-shell to exit.");
            std::process::exit(1);
        }
    }

    run_daemon();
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

    let (ai_tx, ai_rx) = channel::channel::<AiEvent>();
    let (im_tx, im_rx) = channel::channel::<String>();
    let init_im = cheatsheet::current_fcitx_im();

    let (ipc_tx, ipc_rx) = channel::channel::<IpcCommand>();
    let (store_tx, store_rx) = channel::channel::<StoreEvent>();
    let store_client = StoreClientHandle::spawn(store_tx);
    store_client.send(crate::services::store_client::StoreRequest::RefreshAll {
        scope_space: None,
    });
    let (control_tx, control_rx) = channel::channel::<ControlEvent>();
    let control_client = ControlClientHandle::spawn(control_tx);
    let (term_tx, term_rx) = channel::channel::<services::term_pty::TermEvent>();
    let persisted = load_persisted_drawer_state();

    let domain = DomainState {
        drawer: DrawerWindowState::new(
            persisted.font_size,
            persisted.drawer_width,
            persisted.width_preset,
        )
        .with_side(persisted.side),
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
        ai: AiState::new(load_cli_backend())
            .with_sessions(crate::services::ai_history::load_ai_sessions()),
        translate: TranslateState::new(
            load_translate_history(),
            load_glossary(),
            tr_popup::PopupTranslateConfig::load(),
        ),
        apps: {
            let all_apps = load_desktop_apps();
            let frecency = load_app_frecency(&all_apps);
            let app_config = config::load_app_config();
            AppsState::new(all_apps)
                .with_frecency(frecency)
                .with_view_mode(app_config.apps.view_mode.into())
        },
        kbd: KbdState::new(load_kbd_keymap(), init_im),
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
        pointer: None,
        cursor_shape_manager,
        cursor_shape_device: None,
        pointer_enter_serial: 0,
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

    let mut state = AppState {
        runtime: ShellRuntime {
            renderer: None,
            osd: osd::VolumeOsd::new(),
            tr_popup: tr_popup::TranslatePopup::new(),
            wl,
            pending_drawer_close: false,
            drawer_watch_active: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            ai_tx,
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
    let loop_handle: LoopHandle<AppState> = event_loop.handle();

    WaylandSource::new(conn, event_queue)
        .insert(loop_handle.clone())
        .expect("Failed to insert WaylandSource");

    let (mango_tx, mango_rx) = channel::channel::<MangoEvent>();
    mango_ipc::spawn_watchers(mango_tx);
    loop_handle
        .insert_source(mango_rx, |event, _, state| {
            if let channel::Event::Msg(ev) = event {
                match ev {
                    MangoEvent::TagsUpdated {
                        active_tag,
                        tag_counts,
                        layout,
                    } => {
                        let prev_tag = state.domain.mango.active_tag;
                        state.domain.mango.active_tag = active_tag;
                        state.domain.mango.tag_counts = tag_counts;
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
                    MangoEvent::FocusUpdated { title } => {
                        state.domain.mango.focused_title = title;
                    }
                }
            }
        })
        .expect("Failed to insert mango_rx");

    cheatsheet::spawn_im_watcher(im_tx);
    loop_handle
        .insert_source(term_rx, |event, _, state| {
            if let channel::Event::Msg(_) = event {
                state.refresh_term_snapshot();
                if state.domain.drawer.surface_mode == SurfaceMode::Drawer
                    && state.domain.drawer.active_tab == TabId::Term
                {
                    state.domain.drawer.dirty = true;
                }
            }
        })
        .expect("Failed to insert term_rx");
    loop_handle
        .insert_source(im_rx, |event, _, state| {
            if let channel::Event::Msg(im) = event {
                state.domain.kbd.hangul = im == "hangul";
                state.domain.kbd.active_im = im;
                if state.domain.drawer.surface_mode == SurfaceMode::Drawer
                    && state.domain.drawer.active_tab == TabId::Term
                {
                    state.domain.drawer.dirty = true;
                }
            }
        })
        .expect("Failed to insert im_rx");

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
        .insert_source(ai_rx, |event, _, state| {
            if let channel::Event::Msg(ev) = event {
                match ev {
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
                    AiEvent::FilePicked { path } => {
                        if !state.domain.ai.can_add_attachment() {
                            state.runtime.osd.trigger_toast(
                                "첨부 파일은 최대 4개까지 가능합니다",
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
                    AiEvent::TranslateChunk { gen_id, text } if gen_id == state.runtime.tr_popup.gen_id => {
                        state.runtime.tr_popup.result.push_str(&text);
                        state.runtime.tr_popup.fit_to_content(&state.runtime.wl.conn);
                        state.runtime.tr_popup.dirty = true;
                    }
                    AiEvent::TranslateDone { gen_id, ok, err }
                        if gen_id == state.runtime.tr_popup.gen_id =>
                    {
                        state.runtime.tr_popup.running = false;
                        if ok {
                            if state.domain.translate.record_history(
                                &state.runtime.tr_popup.source,
                                &state.runtime.tr_popup.result,
                                &state.runtime.tr_popup.target_lang,
                            ) {
                                save_translate_history(&state.domain.translate.history);
                            }
                        } else if let Some(e) = err {
                            state.runtime.tr_popup.error = e;
                        }
                        state.runtime.tr_popup.fit_to_content(&state.runtime.wl.conn);
                        state.runtime.tr_popup.dirty = true;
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
                        if ok {
                            let src = state.domain.translate.input.text.clone();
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
                    AiEvent::CursorOcrDone { text, err } => {
                        if let Some(clean) =
                            text.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
                        {
                            state.domain.translate.popup_cfg =
                                tr_popup::PopupTranslateConfig::load();
                            state.run_popup_translate(clean);
                        } else if let Some(e) = err {
                            state.runtime.osd.trigger_toast(
                                &e,
                                &state.runtime.wl.compositor_state,
                                &state.runtime.wl.layer_shell,
                                &state.runtime.wl.qh,
                                &state.runtime.wl.conn,
                            );
                        } else {
                            state.runtime.osd.trigger_toast(
                                "커서 아래 텍스트 없음",
                                &state.runtime.wl.compositor_state,
                                &state.runtime.wl.layer_shell,
                                &state.runtime.wl.qh,
                                &state.runtime.wl.conn,
                            );
                        }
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

    let mut was_animating = false;
    let mut was_osd_animating = false;
    while !state.domain.drawer.should_quit {
        let mut timeout = if was_animating || was_osd_animating {
            Some(Duration::from_millis(8))
        } else if state.domain.drawer.surface_mode != SurfaceMode::None {
            Some(Duration::from_millis(200))
        } else {
            None
        };
        if let Some(osd_t) = state.runtime.osd.remaining_timeout() {
            timeout = Some(match timeout {
                Some(t) => t.min(osd_t),
                None => osd_t,
            });
        }
        event_loop
            .dispatch(timeout, &mut state)
            .expect("EventLoop dispatch failed");
        if state.runtime.tr_popup.pending_close {
            state.runtime.tr_popup.close(&state.runtime.wl.conn);
        }
        if state.runtime.osd.pending_close {
            state.runtime.osd.pending_close = false;
            state.runtime.osd.close(&state.runtime.wl.conn);
        }
        if state.runtime.pending_drawer_close {
            state.runtime.pending_drawer_close = false;
            state.close_drawer();
        }
        if state.domain.drawer.surface_mode != SurfaceMode::None {
            state.hot_reload_configs();
            if let Some(until) = state.domain.drawer.copied_feedback_until
                && std::time::Instant::now() >= until
            {
                state.domain.drawer.copied_feedback_until = None;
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
                    TabId::Ai | TabId::Translate | TabId::Apps
                )
            {
                let vis =
                    (state.domain.drawer.cursor_blink_epoch.elapsed().as_millis() / 530) % 2 == 0;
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
        was_osd_animating = state.runtime.osd.step(&state.runtime.wl.conn);
        if state.domain.drawer.dirty {
            state.update_layout_and_draw();
        }
        if state.runtime.osd.dirty {
            state
                .runtime
                .osd
                .draw(&state.domain.theme.theme, state.domain.drawer.scale);
        }
        if state.runtime.tr_popup.dirty {
            state.runtime.tr_popup.draw(
                &state.domain.theme.theme,
                state.domain.drawer.scale,
                &state.runtime.wl.ime_preedit,
            );
        }
    }
    state.close_drawer();
    state.runtime.osd.close(&state.runtime.wl.conn);
    state.runtime.tr_popup.close(&state.runtime.wl.conn);
    kill_pid(&state.domain.ai.pid);
    kill_pid(&state.domain.translate.pid);
    kill_pid(&state.runtime.tr_popup.pid);
}
