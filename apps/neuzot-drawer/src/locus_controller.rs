//! Event-loop controller for the independent Omni-Locus overlay surface:
//! handles Wayland surface creation, `org.neuzot.Store` async responses,
//! keyboard navigation, Action Panel (`Ctrl+K`), Mirroring (`Ctrl+M`),
//! Inspector (`Ctrl+I`), and inline Space creation.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use smithay_client_toolkit::{
    reexports::client::{Proxy, protocol::wl_surface},
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface, LayerSurfaceConfigure},
    },
};

use crate::AppState;
use crate::app::{AppCommand, ClipboardRequestKind};
use crate::apps::{load_app_frecency, load_desktop_apps};
use crate::renderer::GlassRenderer;
use crate::services::files::{Request as FileRequest, Work as FileWork};
use crate::services::job_runs::{Reply as JobReply, Request as JobRequest};
use crate::services::process::{copy_to_clipboard, launch_detached};
use crate::services::store_client::{StoreEvent, StoreRequest};
use crate::state::locus_state::{
    ActionPanelMode, LOCUS_HEIGHT, LOCUS_WIDTH, LocusActionId, LocusCommandId, LocusItem,
    LocusScope, LocusState, load_mango_guide_hotkeys,
};
use crate::ui::{ClickAction, HitBox};

/// Independent Wayland Layer::Overlay surface + GPU renderer for Omni-Locus.
/// Drop order is critical: `renderer` (wgpu::Surface) MUST drop before `layer_surface` (wl_surface).
pub(crate) struct LocusSurface {
    pub(crate) renderer: Option<GlassRenderer>,
    pub(crate) layer_surface: Option<LayerSurface>,
    pub(crate) configured: bool,
    pub(crate) pending_close: bool,
    pub(crate) dirty: bool,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) hitboxes: Vec<HitBox>,
    pub(crate) hovered_action: Option<ClickAction>,
    pub(crate) cursor_visible: bool,
    pub(crate) cursor_blink_epoch: Instant,
    job_generation: u64,
    job_open_pending: bool,
}

impl LocusSurface {
    pub(crate) fn new() -> Self {
        Self {
            renderer: None,
            layer_surface: None,
            configured: false,
            pending_close: false,
            dirty: false,
            width: LOCUS_WIDTH,
            height: LOCUS_HEIGHT,
            hitboxes: Vec::new(),
            hovered_action: None,
            cursor_visible: true,
            cursor_blink_epoch: Instant::now(),
            job_generation: 0,
            job_open_pending: false,
        }
    }

    fn shows_item(&self, index: usize, item: &LocusItem) -> bool {
        let action = match item {
            LocusItem::Window(window) => ClickAction::LocusFocusWindow(window.id),
            _ => ClickAction::LocusActivateRow(index),
        };
        self.hitboxes.iter().any(|hit| hit.action == action)
    }

    pub(crate) fn matches_surface(&self, surface: &wl_surface::WlSurface) -> bool {
        self.layer_surface
            .as_ref()
            .is_some_and(|l| l.wl_surface().id() == surface.id())
    }

    pub(crate) fn request_close(&mut self) {
        self.pending_close = true;
    }

    pub(crate) fn resize_scale(&mut self, scale: i32) {
        if let Some(ref layer) = self.layer_surface {
            layer.wl_surface().set_buffer_scale(scale.max(1));
        }
        if let Some(ref mut r) = self.renderer {
            let s = scale.max(1) as u32;
            r.resize(self.width * s, self.height * s);
            self.dirty = true;
        }
    }

    pub(crate) fn reset_cursor_blink(&mut self) {
        self.cursor_visible = true;
        self.cursor_blink_epoch = Instant::now();
    }
}

impl AppState {
    pub(crate) fn open_locus(&mut self) {
        if self.runtime.locus_surface.layer_surface.is_some() {
            self.close_locus();
        }
        if self.domain.apps.all_apps.is_empty() {
            let apps = load_desktop_apps();
            self.domain.apps.frecency = load_app_frecency(&apps);
            self.domain.apps.all_apps = apps;
        }

        self.domain.locus.reset_on_open();
        let locus = &mut self.runtime.locus_surface;
        locus.job_generation = locus.job_generation.wrapping_add(1);
        locus.job_open_pending = false;
        let _ = self.runtime.job_runs_tx.send(JobRequest::List(locus.job_generation));
        // Keep selection stable while background window updates arrive.
        self.domain.locus.windows.clone_from(&self.domain.mango.windows);
        self.domain.locus.is_open = true;
        self.domain.locus.guide_hotkeys = load_mango_guide_hotkeys(self.domain.theme.ui_config.language);
        let (clips, snippets) = self.runtime.clipboard_history.snapshot();
        self.domain.locus.clips = clips;
        self.domain.locus.snippets = snippets;
        let scope_space = self
            .domain
            .locus
            .scope
            .filter_space(&self.domain.locus.active_space)
            .map(str::to_string);
        self.runtime
            .store_client
            .send(StoreRequest::RefreshAll { scope_space });

        let surface = self
            .runtime
            .wl
            .compositor_state
            .create_surface(&self.runtime.wl.qh);
        let layer_surface = self.runtime.wl.layer_shell.create_layer_surface(
            &self.runtime.wl.qh,
            surface,
            Layer::Overlay,
            Some("neuzot-locus"),
            None,
        );
        let ui = (self.domain.drawer.font_size / 13.0).clamp(1.0, 1.65);
        let target_w = (LOCUS_WIDTH as f32 * ui).round() as u32;
        let target_h = (LOCUS_HEIGHT as f32 * ui).round() as u32;
        layer_surface.set_anchor(Anchor::empty());
        layer_surface.set_size(target_w, target_h);
        layer_surface.set_exclusive_zone(-1);
        layer_surface.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer_surface.commit();

        self.runtime.locus_surface.layer_surface = Some(layer_surface);
        self.runtime.locus_surface.configured = false;
        self.runtime.locus_surface.pending_close = false;
        self.runtime.locus_surface.width = target_w;
        self.runtime.locus_surface.height = target_h;
        self.runtime.locus_surface.hitboxes.clear();
        self.runtime.locus_surface.hovered_action = None;
        self.runtime.locus_surface.reset_cursor_blink();
        self.runtime.locus_surface.dirty = true;
        let _ = self.runtime.wl.conn.flush();
    }

    pub(crate) fn close_locus(&mut self) {
        self.domain.locus.leave_downloads();
        self.domain.locus.is_open = false;
        self.runtime.locus_surface.pending_close = false;
        self.runtime.locus_surface.configured = false;
        self.runtime.locus_surface.dirty = false;
        self.runtime.locus_surface.hitboxes.clear();
        self.runtime.locus_surface.hovered_action = None;
        // Drop GPU surface before wl_surface!
        self.runtime.locus_surface.renderer = None;
        self.runtime.locus_surface.layer_surface = None;
        self.reset_ime_input();
        let _ = self.runtime.wl.conn.flush();
    }

    pub(crate) fn handle_locus_configure(
        &mut self,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
    ) {
        let w = if configure.new_size.0 == 0 {
            self.runtime.locus_surface.width.max(LOCUS_WIDTH)
        } else {
            configure.new_size.0
        };
        let h = if configure.new_size.1 == 0 {
            self.runtime.locus_surface.height.max(LOCUS_HEIGHT)
        } else {
            configure.new_size.1
        };
        self.runtime.locus_surface.width = w;
        self.runtime.locus_surface.height = h;
        self.runtime.locus_surface.configured = true;

        let scale = crate::wayland::layer_scale(Some(layer));
        let phys_w = w * scale as u32;
        let phys_h = h * scale as u32;

        if self.runtime.locus_surface.renderer.is_none() {
            let display_ptr = self.runtime.wl.conn.backend().display_ptr() as *mut c_void;
            let surface_ptr = layer.wl_surface().id().as_ptr() as *mut c_void;
            match GlassRenderer::new(display_ptr, surface_ptr, phys_w, phys_h) {
                Ok(r) => self.runtime.locus_surface.renderer = Some(r),
                Err(e) => {
                    eprintln!("Failed to initialize Locus GlassRenderer: {e}");
                    self.runtime.locus_surface.request_close();
                    return;
                }
            }
        } else if let Some(ref mut r) = self.runtime.locus_surface.renderer {
            r.resize(phys_w, phys_h);
        }

        layer.wl_surface().set_buffer_scale(scale);
        self.runtime.locus_surface.dirty = true;
        self.render_locus();
    }

    pub(crate) fn render_locus(&mut self) {
        if !self.domain.locus.is_open
            || !self.runtime.locus_surface.configured
            || self.runtime.locus_surface.renderer.is_none()
        {
            return;
        }
        let Some(mut renderer) = self.runtime.locus_surface.renderer.take() else {
            return;
        };
        let scene = crate::ui::locus::build_locus_scene(
            &mut self.domain,
            (
                self.runtime.locus_surface.width,
                self.runtime.locus_surface.height,
            ),
            crate::wayland::layer_scale(self.runtime.locus_surface.layer_surface.as_ref()),
            self.runtime.locus_surface.hovered_action,
            self.runtime.locus_surface.cursor_visible,
            &self.runtime.wl.ime_preedit,
            &mut renderer,
        );
        if let Some([ix, iy, iw, ih]) = scene.desired_ime_rect {
            self.update_ime_cursor_rect(
                ix,
                iy,
                iw,
                ih,
                crate::wayland::layer_scale(self.runtime.locus_surface.layer_surface.as_ref()),
            );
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
                self.runtime.locus_surface.hitboxes = scene.hitboxes;
                self.runtime.locus_surface.dirty = false;
            }
            Ok(false) => {}
            Err(e) => {
                eprintln!("Locus render error: {e}");
                self.runtime.locus_surface.dirty = false;
            }
        }
        self.runtime.locus_surface.renderer = Some(renderer);
    }

    pub(crate) fn handle_job_run_reply(&mut self, reply: JobReply) {
        if !self.domain.locus.is_open {
            return;
        }
        let current = self.runtime.locus_surface.job_generation;
        match reply {
            JobReply::Listed(serial, jobs) if serial == current && !jobs.is_empty() => {
                let selected = self.current_locus_items().get(self.domain.locus.selected).cloned();
                self.domain.locus.job_runs = jobs;
                self.domain.locus.selected = selected.and_then(|item|
                    self.current_locus_items().iter().position(|row| *row == item)
                ).unwrap_or(0);
                self.runtime.locus_surface.hitboxes.clear();
                self.runtime.locus_surface.dirty = true;
            }
            JobReply::LogOpened(serial, opened) if serial == current => {
                self.runtime.locus_surface.job_open_pending = false;
                if opened {
                    self.close_locus();
                } else {
                    self.job_log_error();
                }
            }
            _ => {}
        }
    }

    fn job_log_error(&mut self) {
        let lang = self.domain.theme.ui_config.language;
        self.runtime.osd.trigger_toast(
            lang.pick("작업 로그를 열 수 없습니다", "Could not open the job log"),
            &self.runtime.wl.compositor_state, &self.runtime.wl.layer_shell,
            &self.runtime.wl.qh, &self.runtime.wl.conn,
        );
    }

    pub(crate) fn handle_store_event(&mut self, ev: StoreEvent) {
        match ev {
            StoreEvent::Snapshot {
                online,
                active_space,
                spaces,
                flows,
                objects,
            } => {
                self.domain.locus.store_online = online;
                self.domain.locus.active_space = active_space;
                self.domain.locus.spaces = spaces;
                self.domain.locus.flows = flows;
                self.domain.locus.objects = objects;
                if self.domain.locus.is_open {
                    self.runtime.locus_surface.dirty = true;
                }
            }
            StoreEvent::QueryResults { query, scope_space, objects } => {
                if self.domain.locus.accepts_results(&query, scope_space.as_deref()) {
                    self.domain.locus.objects = objects;
                    if self.domain.locus.is_open {
                        self.runtime.locus_surface.dirty = true;
                    }
                }
            }
            StoreEvent::ActionFeedback {
                message,
                active_space,
                refresh,
            } => {
                if let Some(sp) = active_space {
                    self.domain.locus.active_space = sp;
                }
                self.domain.locus.set_flash(message);
                if refresh {
                    let scope_space = self
                        .domain
                        .locus
                        .scope
                        .filter_space(&self.domain.locus.active_space)
                        .map(str::to_string);
                    self.runtime
                        .store_client
                        .send(StoreRequest::RefreshAll { scope_space });
                }
                if self.domain.locus.is_open {
                    self.runtime.locus_surface.dirty = true;
                }
            }
        }
    }

    pub(crate) fn sync_locus_query(&mut self) {
        let Some((query, scope_space)) = self.domain.locus.sync_query() else {
            return;
        };
        self.runtime.store_client.send(StoreRequest::Query {
            query,
            scope_space,
            limit: 40,
        });
    }

    pub(crate) fn current_locus_items(&self) -> Vec<LocusItem> {
        let rows = self.domain.locus.build_rows(
            self.domain.theme.ui_config.language,
            &self.runtime.wl.ime_preedit,
            &self.domain.apps.all_apps,
            &self.domain.apps.frecency,
        );
        LocusState::selectable_items(&rows)
            .into_iter()
            .map(|(_, it)| it.clone())
            .collect()
    }

    fn focus_locus_window(&mut self, id: u64) {
        // focus-id acknowledges even a stale ID. Check before dismissing the picker.
        if crate::mango_ipc::send_comp_ipc(&format!("focus-id {id}")).as_deref() == Some("ok")
            && crate::mango_ipc::query_comp_json("focused")
                .and_then(|v| v["id"].as_u64()) == Some(id)
        {
            self.set_drawer_focus(false);
            self.close_locus();
        } else {
            self.domain.locus.windows.clone_from(&self.domain.mango.windows);
            self.domain.locus.selected = 0;
            self.domain.locus.scroll = 0;
            self.domain.locus.set_flash(self.domain.theme.ui_config.language.pick("선택한 창으로 전환할 수 없습니다", "Cannot focus this window"));
            self.runtime.locus_surface.dirty = true;
        }
    }

    fn back_or_close_locus(&mut self) {
        if self.domain.locus.leave_downloads() {
            self.runtime.locus_surface.hitboxes.clear();
            self.runtime.locus_surface.dirty = true;
        } else {
            self.close_locus();
        }
    }

    pub(crate) fn finish_recent_downloads(
        &mut self,
        id: u64,
        result: Result<Vec<PathBuf>, neuzot_file_system::Error>,
    ) {
        if self.domain.locus.finish_downloads(id, result) {
            self.runtime.locus_surface.hitboxes.clear();
            self.runtime.locus_surface.dirty = true;
        }
    }

    pub(crate) fn handle_locus_click(&mut self, act: ClickAction) {
        match act {
            ClickAction::OpenWindows => {
                self.set_drawer_focus(false);
                if crate::mango_ipc::is_neuzot_comp_available() {
                    let _ = crate::mango_ipc::send_comp_ipc("overview");
                } else {
                    crate::mango_ipc::dispatch("toggleoverview");
                }
            }
            ClickAction::LocusFocusWindow(id) => self.focus_locus_window(id),
            ClickAction::LocusActivateRow(idx) => {
                self.domain.locus.selected = idx;
                self.execute_locus_primary();
            }
            ClickAction::LocusClose => self.back_or_close_locus(),
            ClickAction::LocusToggleScope => {
                self.domain.locus.toggle_scope();
                self.sync_locus_query();
                self.runtime.locus_surface.dirty = true;
            }
            ClickAction::LocusToggleActions => {
                self.toggle_locus_action_panel();
            }
            ClickAction::LocusToggleInspector => {
                self.domain.locus.inspector_open = !self.domain.locus.inspector_open;
                self.runtime.locus_surface.dirty = true;
            }
            ClickAction::LocusRunAction(idx) => {
                self.execute_locus_action(idx);
            }
            ClickAction::LocusMirrorPickSpace(idx) => {
                if let ActionPanelMode::MirrorPicker { object_id, .. } =
                    self.domain.locus.action_panel
                {
                    self.execute_locus_mirror(object_id, idx);
                }
            }
            ClickAction::LocusCreateSpaceFocus(focus_intent) => {
                if let ActionPanelMode::CreateSpace {
                    focus_intent: ref mut fi,
                    ..
                } = self.domain.locus.action_panel
                {
                    *fi = focus_intent;
                    self.runtime.locus_surface.dirty = true;
                }
            }
            ClickAction::LocusCreateSpaceSubmit => {
                self.submit_locus_create_space();
            }
            ClickAction::LocusCreateSpaceCancel => {
                self.domain.locus.action_panel = ActionPanelMode::Closed;
                self.runtime.locus_surface.dirty = true;
            }
            _ => {}
        }
    }

    fn toggle_locus_action_panel(&mut self) {
        match self.domain.locus.action_panel {
            ActionPanelMode::Closed => {
                if !self.current_locus_items().is_empty() {
                    self.domain.locus.action_panel = ActionPanelMode::Root { selected: 0 };
                    self.runtime.locus_surface.dirty = true;
                }
            }
            ActionPanelMode::Root { .. } | ActionPanelMode::MirrorPicker { .. } => {
                self.domain.locus.action_panel = ActionPanelMode::Closed;
                self.runtime.locus_surface.dirty = true;
            }
            ActionPanelMode::CreateSpace { .. } => {}
        }
    }

    fn open_locus_mirror_picker(&mut self) {
        let items = self.current_locus_items();
        if let Some(LocusItem::Object(obj)) = items.get(self.domain.locus.selected) {
            if self.domain.locus.spaces.is_empty() {
                self.domain.locus.set_flash(self.domain.theme.ui_config.language.pick("사용 가능한 공간이 없습니다", "No spaces available"));
            } else {
                self.domain.locus.action_panel = ActionPanelMode::MirrorPicker {
                    object_id: obj.id,
                    selected: 0,
                };
            }
            self.runtime.locus_surface.dirty = true;
        }
    }

    fn execute_locus_primary(&mut self) {
        let items = self.current_locus_items();
        let Some(item) = items.get(self.domain.locus.selected).cloned() else {
            return;
        };
        // A query or arrow key may change the target before the next frame.
        // Reveal the item first instead of acting on an invisible selection.
        if !self.runtime.locus_surface.shows_item(self.domain.locus.selected, &item) {
            self.runtime.locus_surface.dirty = true;
            return;
        }
        match item {
            LocusItem::Window(w) => self.focus_locus_window(w.id),
            LocusItem::Space(sp) => {
                if let Some(tag) = self.domain.locus.tag_for_space(&sp.name) {
                    crate::mango_ipc::switch_tag(tag);
                }
                self.runtime
                    .store_client
                    .send(StoreRequest::SetActiveSpace(sp.name.clone()));
                self.domain.locus.active_space = sp.name;
                self.domain.locus.action_panel = ActionPanelMode::Closed;
                self.close_locus();
            }
            LocusItem::Flow(flow) => {
                if let Some(tag) = self.domain.locus.tag_for_space(&flow.space_name) {
                    crate::mango_ipc::switch_tag(tag);
                }
                self.runtime
                    .store_client
                    .send(StoreRequest::SetActiveSpace(flow.space_name.clone()));
                self.domain.locus.active_space = flow.space_name.clone();
                for cmd in &flow.commands {
                    let trimmed = cmd.trim();
                    if !trimmed.is_empty() {
                        let _ = launch_detached(Command::new("sh")
                            .args(["-c", trimmed]));
                    }
                }
                self.domain.locus.action_panel = ActionPanelMode::Closed;
                self.close_locus();
                let toast = format!(
                    "⚡ {} · {} · {}", self.domain.theme.ui_config.language.pick("흐름 실행", "Flow activated"),
                    flow.name, flow.space_name
                );
                self.runtime.osd.trigger_toast(
                    &toast,
                    &self.runtime.wl.compositor_state,
                    &self.runtime.wl.layer_shell,
                    &self.runtime.wl.qh,
                    &self.runtime.wl.conn,
                );
            }
            LocusItem::ClipEntry(clip) => {
                crate::services::process::copy_to_clipboard(&clip.content);
                self.runtime.clipboard_history.record_copy(&clip.content);
                self.close_locus();
                self.runtime.osd.trigger_toast(
                    self.domain.theme.ui_config.language.pick("📋 클립보드에 복사됨", "Copied to clipboard"),
                    &self.runtime.wl.compositor_state,
                    &self.runtime.wl.layer_shell,
                    &self.runtime.wl.qh,
                    &self.runtime.wl.conn,
                );
            }
            LocusItem::Snippet(snip) => {
                crate::services::process::copy_to_clipboard(&snip.content);
                self.runtime.clipboard_history.record_copy(&snip.content);
                self.close_locus();
                let toast = format!("✂ {} · {}", self.domain.theme.ui_config.language.pick("스니펫 복사됨", "Snippet copied"), snip.name);
                self.runtime.osd.trigger_toast(
                    &toast,
                    &self.runtime.wl.compositor_state,
                    &self.runtime.wl.layer_shell,
                    &self.runtime.wl.qh,
                    &self.runtime.wl.conn,
                );
            }
            LocusItem::Object(obj) => {
                self.runtime
                    .store_client
                    .send(StoreRequest::TouchObject(obj.id));
                let _ = launch_detached(Command::new("xdg-open")
                    .arg(&obj.backing_path));
                self.close_locus();
            }
            LocusItem::RecentDownloads => {
                let id = self.domain.locus.request_downloads();
                self.runtime.locus_surface.hitboxes.clear();
                if self.runtime.files_tx.send(FileRequest {
                    serial: id,
                    work: FileWork::RecentDownloads,
                }).is_err() {
                    self.finish_recent_downloads(id, Err(neuzot_file_system::Error::Changed));
                }
                self.runtime.locus_surface.dirty = true;
            }
            LocusItem::DownloadFile(path) => {
                let _ = launch_detached(Command::new("xdg-open").arg(path));
                self.close_locus();
            }
            LocusItem::JobRun(job) => {
                let locus = &mut self.runtime.locus_surface;
                if !locus.job_open_pending {
                    locus.job_open_pending = self.runtime.job_runs_tx
                        .send(JobRequest::OpenLog(locus.job_generation, job.id)).is_ok();
                    if !locus.job_open_pending {
                        self.job_log_error();
                    }
                }
            }
            LocusItem::App { app_idx, .. } => {
                self.close_locus();
                self.dispatch(AppCommand::Click(ClickAction::LaunchApp(app_idx)));
            }
            LocusItem::Command(cmd) => match cmd {
                LocusCommandId::CreateSpace => {
                    self.domain.locus.open_create_space_form("");
                    self.runtime.locus_surface.dirty = true;
                }
                LocusCommandId::OpenControlCenter => {
                    self.close_locus();
                    self.dispatch(AppCommand::ControlOpen(None));
                }
                LocusCommandId::OpenClipboard => {
                    let (clips, snippets) = self.runtime.clipboard_history.snapshot();
                    self.domain.locus.clips = clips;
                    self.domain.locus.snippets = snippets;
                    self.domain.locus.input.text = "!".to_string();
                    self.domain.locus.input.cursor = 1;
                    self.domain.locus.selected = 0;
                    self.domain.locus.scroll = 0;
                    self.runtime.locus_surface.dirty = true;
                }
                LocusCommandId::OpenShortcuts => {
                    self.domain.locus.guide_hotkeys = load_mango_guide_hotkeys(self.domain.theme.ui_config.language);
                    self.domain.locus.input.text = "?".to_string();
                    self.domain.locus.input.cursor = 1;
                    self.domain.locus.selected = 0;
                    self.domain.locus.scroll = 0;
                    self.runtime.locus_surface.dirty = true;
                }
                LocusCommandId::GarbageCollect => {
                    self.runtime.store_client.send(StoreRequest::GarbageCollect);
                    self.runtime.locus_surface.dirty = true;
                }
                LocusCommandId::ToggleTheme => {
                    self.dispatch(AppCommand::ToggleThemeMode);
                }
                LocusCommandId::OpenDrawer => {
                    self.open_drawer(None);
                }
            },
            LocusItem::GuideHotkey(hk) => {
                copy_to_clipboard(&hk.keys);
                self.domain.locus.set_flash(format!("{}: {}", self.domain.theme.ui_config.language.pick("복사됨", "Copied"), hk.keys));
                self.runtime.locus_surface.dirty = true;
            }
        }
    }

    fn execute_locus_action(&mut self, action_idx: usize) {
        let items = self.current_locus_items();
        let Some(item) = items.get(self.domain.locus.selected).cloned() else {
            return;
        };
        let actions = LocusState::actions_for_item(&item, self.domain.theme.ui_config.language);
        let Some(act) = actions.get(action_idx) else {
            return;
        };

        self.run_locus_action(item, act.id);
    }

    fn run_locus_action(&mut self, item: LocusItem, action: LocusActionId) {
        match action {
            LocusActionId::Primary => {
                self.domain.locus.action_panel = ActionPanelMode::Closed;
                self.execute_locus_primary();
            }
            LocusActionId::MirrorToSpace => {
                if let LocusItem::Object(obj) = item {
                    self.domain.locus.action_panel = ActionPanelMode::MirrorPicker {
                        object_id: obj.id,
                        selected: 0,
                    };
                    self.runtime.locus_surface.dirty = true;
                }
            }
            LocusActionId::CopyPath => {
                if let LocusItem::Object(obj) = item {
                    copy_to_clipboard(&obj.backing_path);
                    self.domain.locus.action_panel = ActionPanelMode::Closed;
                    self.domain.locus.set_flash(self.domain.theme.ui_config.language.pick("원본 경로 복사됨", "Copied backing path"));
                    self.runtime.locus_surface.dirty = true;
                }
            }
            LocusActionId::OpenInTerminal => {
                if let LocusItem::Object(obj) = item {
                    let dir = Path::new(&obj.backing_path)
                        .parent()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_else(|| crate::paths::home_dir().to_string_lossy().into_owned());
                    let _ = launch_detached(Command::new("kitty")
                        .args(["--directory", &dir]));
                    self.close_locus();
                }
            }
            LocusActionId::BrowseSpace => {
                if let LocusItem::Space(sp) = item {
                    self.domain.locus.scope = LocusScope::Space(sp.name);
                    self.domain.locus.input.text.clear();
                    self.domain.locus.input.cursor = 0;
                    self.domain.locus.selected = 0;
                    self.domain.locus.scroll = 0;
                    self.domain.locus.action_panel = ActionPanelMode::Closed;
                    self.sync_locus_query();
                    self.runtime.locus_surface.dirty = true;
                }
            }
            LocusActionId::CreateSpace => {
                self.domain.locus.open_create_space_form("");
                self.runtime.locus_surface.dirty = true;
            }
            LocusActionId::CopyExec => {
                if let LocusItem::App { app_idx, .. } = item
                    && let Some(app) = self.domain.apps.all_apps.get(app_idx)
                {
                    copy_to_clipboard(&app.exec);
                    self.domain.locus.action_panel = ActionPanelMode::Closed;
                    self.domain.locus.set_flash(self.domain.theme.ui_config.language.pick("실행 명령 복사됨", "Copied exec command"));
                    self.runtime.locus_surface.dirty = true;
                }
            }
        }
    }

    fn execute_locus_mirror(&mut self, object_id: i64, space_idx: usize) {
        if let Some(sp) = self.domain.locus.spaces.get(space_idx).cloned() {
            self.runtime.store_client.send(StoreRequest::MirrorObject {
                object_id,
                space: sp.name,
            });
        }
        self.domain.locus.action_panel = ActionPanelMode::Closed;
        self.runtime.locus_surface.dirty = true;
    }

    fn submit_locus_create_space(&mut self) {
        let (name, intent) = match &self.domain.locus.action_panel {
            ActionPanelMode::CreateSpace { name, intent, .. } => {
                (name.text.trim().to_string(), intent.text.trim().to_string())
            }
            _ => return,
        };
        if name.is_empty() {
            self.domain.locus.set_flash(self.domain.theme.ui_config.language.pick("공간 이름을 입력하세요", "Space name cannot be empty"));
            self.runtime.locus_surface.dirty = true;
            return;
        }
        self.runtime
            .store_client
            .send(StoreRequest::CreateSpace { name, intent });
        self.domain.locus.action_panel = ActionPanelMode::Closed;
        self.runtime.locus_surface.dirty = true;
    }

    /// Handles evdev keycodes while `SurfaceMode::Locus` is active.
    pub(crate) fn handle_locus_key(&mut self, key: u32, ascii: Option<char>) {
        let ctrl = self.runtime.wl.ctrl_down;
        let shift = self.runtime.wl.shift_down;

        let downloads = self.domain.locus.recent_downloads.is_some();
        let query = !downloads && matches!(self.domain.locus.action_panel, ActionPanelMode::Closed);
        let form = matches!(self.domain.locus.action_panel, ActionPanelMode::CreateSpace { .. });
        let select_all = ctrl && !shift && key == 30 && query;
        if select_all || (ctrl && key == 47 && (query || form)) {
            if !self.runtime.wl.ime_preedit.is_empty() {
                self.commit_ime_preedit();
                self.sync_locus_query();
                self.runtime.locus_surface.dirty = true;
            }
            if select_all {
                self.domain.locus.select_query();
                self.runtime.locus_surface.dirty = true;
            } else {
                self.request_clipboard(false, ClipboardRequestKind::PasteIntoActiveInput);
            }
            return;
        }

        // 1. Inline Create Space form mode
        if form {
            match key {
                1 => {
                    // Esc
                    self.domain.locus.action_panel = ActionPanelMode::Closed;
                    self.runtime.locus_surface.dirty = true;
                }
                15 => {
                    // Tab toggles Name <-> Intent
                    if let ActionPanelMode::CreateSpace {
                        ref mut focus_intent,
                        ..
                    } = self.domain.locus.action_panel
                    {
                        *focus_intent = !*focus_intent;
                        self.runtime.locus_surface.dirty = true;
                    }
                }
                28 | 96 => {
                    // Enter submits
                    self.submit_locus_create_space();
                }
                14 => {
                    self.backspace_at_cursor();
                    self.runtime.locus_surface.dirty = true;
                }
                111 => {
                    self.delete_at_cursor();
                    self.runtime.locus_surface.dirty = true;
                }
                105 => {
                    self.move_cursor_left(shift);
                    self.runtime.locus_surface.dirty = true;
                }
                106 => {
                    self.move_cursor_right(shift);
                    self.runtime.locus_surface.dirty = true;
                }
                _ => {
                    if !ctrl && let Some(ch) = ascii {
                        let mut buf = [0u8; 4];
                        self.insert_at_cursor(ch.encode_utf8(&mut buf));
                        self.runtime.locus_surface.dirty = true;
                    }
                }
            }
            return;
        }

        // 2. Action Panel Root mode
        if let ActionPanelMode::Root { mut selected } = self.domain.locus.action_panel {
            let items = self.current_locus_items();
            let count = items
                .get(self.domain.locus.selected)
                .map(|it| LocusState::actions_for_item(it, self.domain.theme.ui_config.language).len())
                .unwrap_or(0);
            match key {
                1 => {
                    self.domain.locus.action_panel = ActionPanelMode::Closed;
                    self.runtime.locus_surface.dirty = true;
                }
                37 if ctrl => {
                    // Ctrl+K closes
                    self.domain.locus.action_panel = ActionPanelMode::Closed;
                    self.runtime.locus_surface.dirty = true;
                }
                103 | 25 if key == 103 || ctrl => {
                    // Up or Ctrl+P
                    if count > 0 {
                        selected = (selected + count - 1) % count;
                        self.domain.locus.action_panel = ActionPanelMode::Root { selected };
                        self.runtime.locus_surface.dirty = true;
                    }
                }
                108 | 49 if key == 108 || ctrl => {
                    // Down or Ctrl+N
                    if count > 0 {
                        selected = (selected + 1) % count;
                        self.domain.locus.action_panel = ActionPanelMode::Root { selected };
                        self.runtime.locus_surface.dirty = true;
                    }
                }
                28 | 96 => {
                    self.execute_locus_action(selected);
                }
                _ => {}
            }
            return;
        }

        // 3. Mirror Picker mode
        if let ActionPanelMode::MirrorPicker {
            object_id,
            mut selected,
        } = self.domain.locus.action_panel
        {
            let count = self.domain.locus.spaces.len().min(8);
            match key {
                1 => {
                    self.domain.locus.action_panel = ActionPanelMode::Closed;
                    self.runtime.locus_surface.dirty = true;
                }
                103 | 25 if key == 103 || ctrl => {
                    if count > 0 {
                        selected = (selected + count - 1) % count;
                        self.domain.locus.action_panel = ActionPanelMode::MirrorPicker {
                            object_id,
                            selected,
                        };
                        self.runtime.locus_surface.dirty = true;
                    }
                }
                108 | 49 if key == 108 || ctrl => {
                    if count > 0 {
                        selected = (selected + 1) % count;
                        self.domain.locus.action_panel = ActionPanelMode::MirrorPicker {
                            object_id,
                            selected,
                        };
                        self.runtime.locus_surface.dirty = true;
                    }
                }
                28 | 96 => {
                    self.execute_locus_mirror(object_id, selected);
                }
                _ => {}
            }
            return;
        }

        // 4. Root Omni-Locus input & navigation mode
        let item_count = self.current_locus_items().len();
        if downloads
            && !(matches!(key, 1 | 14 | 28 | 96 | 103 | 108)
                || ctrl && matches!(key, 23 | 25 | 37 | 49))
        {
            return;
        }
        match key {
            1 | 14 if downloads => self.back_or_close_locus(),
            1 => {
                // The bare window prefix is the initial state of the drawer picker.
                if self.domain.locus.input.text == "=" {
                    self.close_locus();
                } else if !self.domain.locus.input.text.is_empty() {
                    self.domain.locus.input.text.clear();
                    self.domain.locus.input.cursor = 0;
                    self.domain.locus.input.sel_anchor = None;
                    self.sync_locus_query();
                    self.runtime.locus_surface.dirty = true;
                } else {
                    self.close_locus();
                }
            }
            37 if ctrl => {
                // Ctrl+K -> Action Panel
                self.toggle_locus_action_panel();
            }
            50 if ctrl => {
                // Ctrl+M -> Direct Mirror to Space
                self.open_locus_mirror_picker();
            }
            23 if ctrl => {
                // Ctrl+I -> Toggle Inspector
                self.domain.locus.inspector_open = !self.domain.locus.inspector_open;
                self.runtime.locus_surface.dirty = true;
            }
            46 if ctrl && shift => {
                let items = self.current_locus_items();
                if let Some(item) = items.get(self.domain.locus.selected)
                    && let Some(action) = LocusState::copy_action(item)
                {
                    self.run_locus_action(item.clone(), action);
                } else {
                    self.domain.locus.set_flash(self.domain.theme.ui_config.language.pick("복사할 경로나 실행 명령이 없습니다", "No path or command to copy"));
                    self.runtime.locus_surface.dirty = true;
                }
            }
            103 => {
                // Up
                self.domain.locus.move_selection(-1, item_count);
                self.runtime.locus_surface.dirty = true;
            }
            108 => {
                // Down
                self.domain.locus.move_selection(1, item_count);
                self.runtime.locus_surface.dirty = true;
            }
            25 if ctrl => {
                // Ctrl+P -> Up
                self.domain.locus.move_selection(-1, item_count);
                self.runtime.locus_surface.dirty = true;
            }
            49 if ctrl => {
                // Ctrl+N -> Down
                self.domain.locus.move_selection(1, item_count);
                self.runtime.locus_surface.dirty = true;
            }
            15 => {
                // Tab -> drill into Space if Space selected, else toggle All <-> ActiveSpace
                let items = self.current_locus_items();
                if let Some(LocusItem::Space(sp)) = items.get(self.domain.locus.selected) {
                    self.domain.locus.scope = LocusScope::Space(sp.name.clone());
                    self.domain.locus.input.text.clear();
                    self.domain.locus.input.cursor = 0;
                    self.domain.locus.selected = 0;
                    self.domain.locus.scroll = 0;
                } else {
                    self.domain.locus.toggle_scope();
                }
                self.sync_locus_query();
                self.runtime.locus_surface.dirty = true;
            }
            28 | 96 => {
                // Enter -> Primary action
                self.execute_locus_primary();
            }
            14 => {
                // Backspace: pop Space scope if input empty
                if self.domain.locus.input.text.is_empty()
                    && !matches!(self.domain.locus.scope, LocusScope::All)
                {
                    self.domain.locus.scope = LocusScope::All;
                    self.sync_locus_query();
                } else {
                    self.backspace_at_cursor();
                    self.sync_locus_query();
                }
                self.runtime.locus_surface.dirty = true;
            }
            111 => {
                self.delete_at_cursor();
                self.sync_locus_query();
                self.runtime.locus_surface.dirty = true;
            }
            105 => {
                self.move_cursor_left(shift);
                self.runtime.locus_surface.dirty = true;
            }
            106 => {
                self.move_cursor_right(shift);
                self.runtime.locus_surface.dirty = true;
            }
            _ => {
                if !ctrl && let Some(ch) = ascii {
                    let mut buf = [0u8; 4];
                    self.insert_at_cursor(ch.encode_utf8(&mut buf));
                    self.sync_locus_query();
                    self.runtime.locus_surface.dirty = true;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_requires_painted_window_identity_even_with_matching_query() {
        let mut state = LocusState::new();
        state.windows.push(crate::mango_ipc::OpenWindow {
            id: 29, app_id: "Browser".into(), title: "alpha".into(),
            workspace: 3, is_visible: false,
                ..Default::default()
        });
        state.input.text = "=alpha".into();
        state.input.cursor = state.input.text.len();
        let rows = state.build_rows(crate::config::UiLanguage::Ko, "", &[], &std::collections::HashMap::new());
        let items = LocusState::selectable_items(&rows);
        let mut surface = LocusSurface::new();
        let item = items[0].1;
        assert!(!surface.shows_item(0, item));
        surface.hitboxes.push(HitBox {
            x: 0.0, y: 0.0, w: 120.0, h: 52.0,
            action: ClickAction::LocusFocusWindow(28),
        });
        assert!(!surface.shows_item(0, item));
        surface.hitboxes[0].action = ClickAction::LocusFocusWindow(29);
        assert!(surface.shows_item(0, item));
        surface.hitboxes[0].action = ClickAction::LocusActivateRow(0);
        assert!(!surface.shows_item(0, item));
    }
}
