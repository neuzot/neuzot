//! Event-loop controller for `SurfaceMode::Locus`:
//! handles Wayland surface creation, `org.neuzot.Store` async responses,
//! keyboard navigation, Action Panel (`Ctrl+K`), Mirroring (`Ctrl+M`),
//! Inspector (`Ctrl+I`), and inline Space creation.

use std::path::Path;
use std::process::{Command, Stdio};

use smithay_client_toolkit::shell::{
    WaylandSurface,
    wlr_layer::{Anchor, KeyboardInteractivity, Layer},
};

use crate::AppState;
use crate::app::{AppCommand, ClipboardRequestKind};
use crate::apps::{load_app_frecency, load_desktop_apps};
use crate::services::process::copy_to_clipboard;
use crate::services::store_client::{StoreEvent, StoreRequest};
use crate::state::locus_state::{
    ActionPanelMode, LOCUS_HEIGHT, LOCUS_WIDTH, LocusActionId, LocusCommandId, LocusItem,
    LocusScope, LocusState, QueryPrefix, load_mango_guide_hotkeys,
};
use crate::state::drawer::SurfaceMode;
use crate::ui::ClickAction;

impl AppState {
    pub(crate) fn open_locus(&mut self) {
        if self.domain.drawer.surface_mode != SurfaceMode::None {
            self.close_drawer();
        }
        if self.domain.apps.all_apps.is_empty() {
            let apps = load_desktop_apps();
            self.domain.apps.frecency = load_app_frecency(&apps);
            self.domain.apps.all_apps = apps;
        }

        self.domain.locus.reset_on_open();
        self.domain.locus.guide_hotkeys = load_mango_guide_hotkeys();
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
        layer_surface.set_anchor(Anchor::empty());
        layer_surface.set_size(
            (LOCUS_WIDTH as f32 * ui).round() as u32,
            (LOCUS_HEIGHT as f32 * ui).round() as u32,
        );
        layer_surface.set_exclusive_zone(-1);
        layer_surface.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer_surface.commit();

        self.runtime.wl.layer_surface = Some(layer_surface);
        self.domain.drawer.configured = false;
        self.domain.drawer.surface_mode = SurfaceMode::Locus;
        self.domain.drawer.drawer_focused = true;
        self.domain.drawer.dirty = true;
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
                if self.domain.drawer.surface_mode == SurfaceMode::Locus {
                    self.domain.drawer.dirty = true;
                }
            }
            StoreEvent::QueryResults { query, objects } => {
                if query == self.domain.locus.last_queried {
                    self.domain.locus.objects = objects;
                    if self.domain.drawer.surface_mode == SurfaceMode::Locus {
                        self.domain.drawer.dirty = true;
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
                if self.domain.drawer.surface_mode == SurfaceMode::Locus {
                    self.domain.drawer.dirty = true;
                }
            }
        }
    }

    pub(crate) fn sync_locus_query(&mut self) {
        let (prefix, term) = self.domain.locus.parse_query(&self.domain.locus.input.text);
        let query_str = match prefix {
            QueryPrefix::None | QueryPrefix::Tag => term.to_string(),
            QueryPrefix::Spaces
            | QueryPrefix::Flows
            | QueryPrefix::Clipboard
            | QueryPrefix::Commands
            | QueryPrefix::Shortcuts => return,
        };
        if query_str == self.domain.locus.last_queried {
            return;
        }
        self.domain.locus.last_queried = query_str.clone();
        self.domain.locus.selected = 0;
        self.domain.locus.scroll = 0;
        let scope_space = self
            .domain
            .locus
            .scope
            .filter_space(&self.domain.locus.active_space)
            .map(str::to_string);
        self.runtime.store_client.send(StoreRequest::Query {
            query: query_str,
            scope_space,
            limit: 40,
        });
    }

    fn current_locus_items(&self) -> Vec<LocusItem> {
        let rows = self.domain.locus.build_rows(
            &self.runtime.wl.ime_preedit,
            &self.domain.apps.all_apps,
            &self.domain.apps.frecency,
        );
        LocusState::selectable_items(&rows)
            .into_iter()
            .map(|(_, it)| it.clone())
            .collect()
    }

    pub(crate) fn handle_locus_click(&mut self, act: ClickAction) {
        match act {
            ClickAction::LocusActivateRow(idx) => {
                self.domain.locus.selected = idx;
                self.execute_locus_primary();
            }
            ClickAction::LocusToggleScope => {
                self.domain.locus.toggle_scope();
                self.domain.locus.last_queried.clear();
                self.sync_locus_query();
                self.domain.drawer.dirty = true;
            }
            ClickAction::LocusToggleActions => {
                self.toggle_locus_action_panel();
            }
            ClickAction::LocusToggleInspector => {
                self.domain.locus.inspector_open = !self.domain.locus.inspector_open;
                self.domain.drawer.dirty = true;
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
                    self.domain.drawer.dirty = true;
                }
            }
            ClickAction::LocusCreateSpaceSubmit => {
                self.submit_locus_create_space();
            }
            ClickAction::LocusCreateSpaceCancel => {
                self.domain.locus.action_panel = ActionPanelMode::Closed;
                self.domain.drawer.dirty = true;
            }
            _ => {}
        }
    }

    fn toggle_locus_action_panel(&mut self) {
        match self.domain.locus.action_panel {
            ActionPanelMode::Closed => {
                if !self.current_locus_items().is_empty() {
                    self.domain.locus.action_panel = ActionPanelMode::Root { selected: 0 };
                    self.domain.drawer.dirty = true;
                }
            }
            ActionPanelMode::Root { .. } | ActionPanelMode::MirrorPicker { .. } => {
                self.domain.locus.action_panel = ActionPanelMode::Closed;
                self.domain.drawer.dirty = true;
            }
            ActionPanelMode::CreateSpace { .. } => {}
        }
    }

    fn open_locus_mirror_picker(&mut self) {
        let items = self.current_locus_items();
        if let Some(LocusItem::Object(obj)) = items.get(self.domain.locus.selected) {
            if self.domain.locus.spaces.is_empty() {
                self.domain.locus.set_flash("No spaces available");
            } else {
                self.domain.locus.action_panel = ActionPanelMode::MirrorPicker {
                    object_id: obj.id,
                    selected: 0,
                };
            }
            self.domain.drawer.dirty = true;
        }
    }

    fn execute_locus_primary(&mut self) {
        let items = self.current_locus_items();
        let Some(item) = items.get(self.domain.locus.selected).cloned() else {
            return;
        };
        match item {
            LocusItem::Space(sp) => {
                if let Some(tag) = self.domain.locus.tag_for_space(&sp.name) {
                    crate::mango_ipc::switch_tag(tag);
                }
                self.runtime
                    .store_client
                    .send(StoreRequest::SetActiveSpace(sp.name.clone()));
                self.domain.locus.active_space = sp.name;
                self.domain.locus.action_panel = ActionPanelMode::Closed;
                self.close_drawer();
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
                        let _ = Command::new("sh")
                            .args(["-c", trimmed])
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .spawn();
                    }
                }
                self.domain.locus.action_panel = ActionPanelMode::Closed;
                self.close_drawer();
                let toast = format!("⚡ Flow '{}' 활성화 · Space '{}'", flow.name, flow.space_name);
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
                self.close_drawer();
                self.runtime.osd.trigger_toast(
                    "📋 클립보드에 복사됨",
                    &self.runtime.wl.compositor_state,
                    &self.runtime.wl.layer_shell,
                    &self.runtime.wl.qh,
                    &self.runtime.wl.conn,
                );
            }
            LocusItem::Snippet(snip) => {
                crate::services::process::copy_to_clipboard(&snip.content);
                self.runtime.clipboard_history.record_copy(&snip.content);
                self.close_drawer();
                let toast = format!("✂ 스니펫 '{}' 복사됨", snip.name);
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
                let _ = Command::new("xdg-open")
                    .arg(&obj.backing_path)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
                self.close_drawer();
            }
            LocusItem::App { app_idx, .. } => {
                self.close_drawer();
                self.dispatch(AppCommand::Click(ClickAction::LaunchApp(app_idx)));
            }
            LocusItem::Command(cmd) => match cmd {
                LocusCommandId::CreateSpace => {
                    self.domain.locus.open_create_space_form("");
                    self.domain.drawer.dirty = true;
                }
                LocusCommandId::OpenControlCenter => {
                    self.open_control_center(None);
                }
                LocusCommandId::OpenClipboard => {
                    let (clips, snippets) = self.runtime.clipboard_history.snapshot();
                    self.domain.locus.clips = clips;
                    self.domain.locus.snippets = snippets;
                    self.domain.locus.input.text = "!".to_string();
                    self.domain.locus.input.cursor = 1;
                    self.domain.locus.selected = 0;
                    self.domain.locus.scroll = 0;
                    self.domain.drawer.dirty = true;
                }
                LocusCommandId::OpenShortcuts => {
                    self.domain.locus.guide_hotkeys = load_mango_guide_hotkeys();
                    self.domain.locus.input.text = "?".to_string();
                    self.domain.locus.input.cursor = 1;
                    self.domain.locus.selected = 0;
                    self.domain.locus.scroll = 0;
                    self.domain.drawer.dirty = true;
                }
                LocusCommandId::GarbageCollect => {
                    self.runtime.store_client.send(StoreRequest::GarbageCollect);
                    self.domain.drawer.dirty = true;
                }
                LocusCommandId::ToggleTheme => {
                    self.dispatch(AppCommand::ToggleThemeMode);
                }
                LocusCommandId::OpenDrawer => {
                    self.open_drawer(None);
                }
                LocusCommandId::OpenCheatsheet => {
                    self.open_cheatsheet();
                }
            },
            LocusItem::GuideHotkey(hk) => {
                copy_to_clipboard(&hk.keys);
                self.domain
                    .locus
                    .set_flash(format!("Copied: {}", hk.keys));
                self.domain.drawer.dirty = true;
            }
        }
    }

    fn execute_locus_action(&mut self, action_idx: usize) {
        let items = self.current_locus_items();
        let Some(item) = items.get(self.domain.locus.selected).cloned() else {
            return;
        };
        let actions = LocusState::actions_for_item(&item);
        let Some(act) = actions.get(action_idx) else {
            return;
        };

        match act.id {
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
                    self.domain.drawer.dirty = true;
                }
            }
            LocusActionId::CopyPath => {
                if let LocusItem::Object(obj) = item {
                    copy_to_clipboard(&obj.backing_path);
                    self.domain.locus.action_panel = ActionPanelMode::Closed;
                    self.domain.locus.set_flash("Copied backing path");
                    self.domain.drawer.dirty = true;
                }
            }
            LocusActionId::OpenInTerminal => {
                if let LocusItem::Object(obj) = item {
                    let dir = Path::new(&obj.backing_path)
                        .parent()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "/home/han".to_string());
                    let _ = Command::new("kitty")
                        .args(["--directory", &dir])
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn();
                    self.close_drawer();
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
                    self.domain.locus.last_queried.clear();
                    self.sync_locus_query();
                    self.domain.drawer.dirty = true;
                }
            }
            LocusActionId::CreateSpace => {
                self.domain.locus.open_create_space_form("");
                self.domain.drawer.dirty = true;
            }
            LocusActionId::CopyExec => {
                if let LocusItem::App { app_idx, .. } = item {
                    if let Some(app) = self.domain.apps.all_apps.get(app_idx) {
                        copy_to_clipboard(&app.exec);
                        self.domain.locus.action_panel = ActionPanelMode::Closed;
                        self.domain.locus.set_flash("Copied exec command");
                        self.domain.drawer.dirty = true;
                    }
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
        self.domain.drawer.dirty = true;
    }

    fn submit_locus_create_space(&mut self) {
        let (name, intent) = match &self.domain.locus.action_panel {
            ActionPanelMode::CreateSpace { name, intent, .. } => {
                (name.text.trim().to_string(), intent.text.trim().to_string())
            }
            _ => return,
        };
        if name.is_empty() {
            self.domain.locus.set_flash("Space name cannot be empty");
            self.domain.drawer.dirty = true;
            return;
        }
        self.runtime
            .store_client
            .send(StoreRequest::CreateSpace { name, intent });
        self.domain.locus.action_panel = ActionPanelMode::Closed;
        self.domain.drawer.dirty = true;
    }

    /// Handles evdev keycodes while `SurfaceMode::Locus` is active.
    pub(crate) fn handle_locus_key(&mut self, key: u32, ascii: Option<char>) {
        let ctrl = self.runtime.wl.ctrl_down;
        let shift = self.runtime.wl.shift_down;

        // 1. Inline Create Space form mode
        if matches!(
            self.domain.locus.action_panel,
            ActionPanelMode::CreateSpace { .. }
        ) {
            match key {
                1 => {
                    // Esc
                    self.domain.locus.action_panel = ActionPanelMode::Closed;
                    self.domain.drawer.dirty = true;
                }
                15 => {
                    // Tab toggles Name <-> Intent
                    if let ActionPanelMode::CreateSpace {
                        ref mut focus_intent,
                        ..
                    } = self.domain.locus.action_panel
                    {
                        *focus_intent = !*focus_intent;
                        self.domain.drawer.dirty = true;
                    }
                }
                28 | 96 => {
                    // Enter submits
                    self.submit_locus_create_space();
                }
                14 => {
                    self.backspace_at_cursor();
                    self.domain.drawer.dirty = true;
                }
                111 => {
                    self.delete_at_cursor();
                    self.domain.drawer.dirty = true;
                }
                105 => {
                    self.move_cursor_left(shift);
                    self.domain.drawer.dirty = true;
                }
                106 => {
                    self.move_cursor_right(shift);
                    self.domain.drawer.dirty = true;
                }
                _ => {
                    if !ctrl && let Some(ch) = ascii {
                        let mut buf = [0u8; 4];
                        self.insert_at_cursor(ch.encode_utf8(&mut buf));
                        self.domain.drawer.dirty = true;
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
                .map(|it| LocusState::actions_for_item(it).len())
                .unwrap_or(0);
            match key {
                1 => {
                    self.domain.locus.action_panel = ActionPanelMode::Closed;
                    self.domain.drawer.dirty = true;
                }
                37 if ctrl => {
                    // Ctrl+K closes
                    self.domain.locus.action_panel = ActionPanelMode::Closed;
                    self.domain.drawer.dirty = true;
                }
                103 | 25 if key == 103 || ctrl => {
                    // Up or Ctrl+P
                    if count > 0 {
                        selected = (selected + count - 1) % count;
                        self.domain.locus.action_panel = ActionPanelMode::Root { selected };
                        self.domain.drawer.dirty = true;
                    }
                }
                108 | 49 if key == 108 || ctrl => {
                    // Down or Ctrl+N
                    if count > 0 {
                        selected = (selected + 1) % count;
                        self.domain.locus.action_panel = ActionPanelMode::Root { selected };
                        self.domain.drawer.dirty = true;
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
                    self.domain.drawer.dirty = true;
                }
                103 | 25 if key == 103 || ctrl => {
                    if count > 0 {
                        selected = (selected + count - 1) % count;
                        self.domain.locus.action_panel = ActionPanelMode::MirrorPicker {
                            object_id,
                            selected,
                        };
                        self.domain.drawer.dirty = true;
                    }
                }
                108 | 49 if key == 108 || ctrl => {
                    if count > 0 {
                        selected = (selected + 1) % count;
                        self.domain.locus.action_panel = ActionPanelMode::MirrorPicker {
                            object_id,
                            selected,
                        };
                        self.domain.drawer.dirty = true;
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
        match key {
            1 => {
                // Esc: clear query first, then close
                if !self.domain.locus.input.text.is_empty() {
                    self.domain.locus.input.text.clear();
                    self.domain.locus.input.cursor = 0;
                    self.domain.locus.input.sel_anchor = None;
                    self.sync_locus_query();
                    self.domain.drawer.dirty = true;
                } else {
                    self.close_drawer();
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
                self.domain.drawer.dirty = true;
            }
            47 if ctrl => {
                // Ctrl+V -> Paste
                self.request_clipboard(false, ClipboardRequestKind::PasteIntoActiveInput);
            }
            46 if ctrl && shift => {
                // Ctrl+Shift+C -> Copy backing path or exec
                let items = self.current_locus_items();
                if let Some(item) = items.get(self.domain.locus.selected) {
                    match item {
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
                        let _ = Command::new("sh")
                            .args(["-c", trimmed])
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .spawn();
                    }
                }
                self.domain.locus.action_panel = ActionPanelMode::Closed;
                self.close_drawer();
                let toast = format!("⚡ Flow '{}' 활성화 · Space '{}'", flow.name, flow.space_name);
                self.runtime.osd.trigger_toast(
                    &toast,
                    &self.runtime.wl.compositor_state,
                    &self.runtime.wl.layer_shell,
                    &self.runtime.wl.qh,
                    &self.runtime.wl.conn,
                );
            }
            LocusItem::Object(obj) => {
                            copy_to_clipboard(&obj.backing_path);
                            self.domain.locus.set_flash("Copied backing path");
                            self.domain.drawer.dirty = true;
                        }
                        LocusItem::App { app_idx, .. } => {
                            if let Some(app) = self.domain.apps.all_apps.get(*app_idx) {
                                copy_to_clipboard(&app.exec);
                                self.domain.locus.set_flash("Copied exec command");
                                self.domain.drawer.dirty = true;
                            }
                        }
                        _ => {}
                    }
                }
            }
            103 => {
                // Up
                self.domain.locus.move_selection(-1, item_count);
                self.domain.drawer.dirty = true;
            }
            108 => {
                // Down
                self.domain.locus.move_selection(1, item_count);
                self.domain.drawer.dirty = true;
            }
            25 if ctrl => {
                // Ctrl+P -> Up
                self.domain.locus.move_selection(-1, item_count);
                self.domain.drawer.dirty = true;
            }
            49 if ctrl => {
                // Ctrl+N -> Down
                self.domain.locus.move_selection(1, item_count);
                self.domain.drawer.dirty = true;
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
                self.domain.locus.last_queried.clear();
                self.sync_locus_query();
                self.domain.drawer.dirty = true;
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
                    self.domain.locus.last_queried.clear();
                    self.sync_locus_query();
                } else {
                    self.backspace_at_cursor();
                    self.sync_locus_query();
                }
                self.domain.drawer.dirty = true;
            }
            111 => {
                self.delete_at_cursor();
                self.sync_locus_query();
                self.domain.drawer.dirty = true;
            }
            105 => {
                self.move_cursor_left(shift);
                self.domain.drawer.dirty = true;
            }
            106 => {
                self.move_cursor_right(shift);
                self.domain.drawer.dirty = true;
            }
            _ => {
                if !ctrl && let Some(ch) = ascii {
                    let mut buf = [0u8; 4];
                    self.insert_at_cursor(ch.encode_utf8(&mut buf));
                    self.sync_locus_query();
                    self.domain.drawer.dirty = true;
                }
            }
        }
    }
}
