//! Compositor-owned placement. Only a desktop startup request arms this:
//! diagnostic and nested compositors must leave the user's session alone.
mod launch;
mod store;

use super::{ManagedWindow, NeuzotCompState, WORKSPACE_COUNT};
use crate::layout::{LayoutMode, Snap};
use serde::{Deserialize, Serialize};
use smithay::{
    desktop::Window,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::Rectangle,
    wayland::{
        compositor::with_states,
        shell::xdg::{ToplevelSurface, XdgToplevelSurfaceData},
    },
};
use std::{
    collections::HashMap,
    io,
    time::{Duration, Instant},
};

const VERSION: u32 = 1;
const MAX_WINDOWS: usize = 128;
const SAMPLE: Duration = Duration::from_millis(500);
const RESTORE_WINDOW: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    version: u32,
    layout: LayoutMode,
    active_workspace: usize,
    workspaces: [Workspace; WORKSPACE_COUNT],
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Workspace {
    column_ratio: Option<f32>,
    scroll_offset: i32,
    windows: Vec<SavedWindow>,
}

// IDs identify desktop entries. Never persist titles, PIDs, argv, environment,
// input, or the contents of a window. The order in each array is the tile order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedWindow {
    app_id: String,
    focused: bool,
    floating: bool,
    floating_geo: Option<[i32; 4]>,
    snap: Option<Snap>,
    fullscreen: bool,
    maximized: bool,
    scroll_width: Option<i32>,
    row_weight: f64,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 255
        && id.trim() == id
        && !id.starts_with(['.', '-'])
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+- ".contains(&b))
        && !matches!(
            id.to_ascii_lowercase().as_str(),
            "neuzot-comp"
                | "neuzot-drawer"
                | "neuzot-lock"
                | "neuzot-keyhub-prompt"
                | "neuzot-polkit"
                | "neuzot-portal"
                | "neuzot-mouse-popup"
        )
}

fn identity(window: &Window) -> Option<String> {
    let id = if let Some(top) = window.toplevel() {
        if top.parent().is_some() {
            return None;
        }
        with_states(top.wl_surface(), |states| {
            states
                .data_map
                .get::<XdgToplevelSurfaceData>()?
                .lock()
                .ok()?
                .app_id
                .clone()
        })?
    } else {
        let x = window.x11_surface()?;
        if x.is_override_redirect() || x.is_popup() || x.is_transient_for().is_some() {
            return None;
        }
        x.class()
    };
    valid_id(&id).then_some(id)
}

impl Snapshot {
    fn validate(&self) -> io::Result<()> {
        let count: usize = self.workspaces.iter().map(|ws| ws.windows.len()).sum();
        if self.version != VERSION
            || !(1..=WORKSPACE_COUNT).contains(&self.active_workspace)
            || count > MAX_WINDOWS
        {
            return Err(io::Error::other(
                "unsupported or invalid session checkpoint",
            ));
        }
        for ws in &self.workspaces {
            if ws.column_ratio.is_some_and(|n| !(0.0..=1.0).contains(&n))
                || ws.scroll_offset < 0
                || ws.windows.iter().filter(|w| w.focused).count() > 1
            {
                return Err(io::Error::other("invalid workspace layout"));
            }
            for w in &ws.windows {
                if !valid_id(&w.app_id)
                    || w.snap == Some(Snap::Maximize)
                    || !(0.0 < w.row_weight && w.row_weight <= MAX_WINDOWS as f64)
                    || w.scroll_width
                        .is_some_and(|n| !(1..=1_000_000).contains(&n))
                    || w.floating_geo.is_some_and(|[_, _, width, height]| {
                        !(1..=1_000_000).contains(&width) || !(1..=1_000_000).contains(&height)
                    })
                {
                    return Err(io::Error::other("invalid session window"));
                }
            }
        }
        Ok(())
    }

    fn capture(state: &NeuzotCompState, plan: &Plan) -> Self {
        let mut left = MAX_WINDOWS - plan.pending.len();
        let workspaces = std::array::from_fn(|ws| {
            let mut windows = Vec::new();
            let mut ids = Vec::new();
            for (i, entry) in state.workspaces[ws].iter().enumerate() {
                if left == 0 {
                    break;
                }
                let Some(app_id) = identity(&entry.window) else {
                    continue;
                };
                left -= 1;
                if !plan.pending.is_empty() {
                    ids.push(entry.id);
                }
                windows.push(SavedWindow {
                    app_id,
                    focused: state.focused_idx[ws] == Some(i),
                    floating: entry.floating,
                    floating_geo: entry
                        .floating_geo
                        .map(|g| [g.loc.x, g.loc.y, g.size.w, g.size.h]),
                    snap: entry.snap,
                    fullscreen: entry.fullscreen,
                    maximized: entry.maximized,
                    scroll_width: entry.scroll_width,
                    row_weight: entry.row_weight,
                });
            }
            let mut workspace = Workspace {
                windows,
                column_ratio: state.column_ratios[ws],
                scroll_offset: state.scroll_offsets[ws],
            };
            plan.keep_pending(ws, &mut workspace, &ids);
            workspace
        });
        Self {
            version: VERSION,
            layout: state.layout_mode,
            active_workspace: state.active_ws + 1,
            workspaces,
        }
    }
}

pub(super) struct Slot {
    ws: usize,
    index: usize,
    window: SavedWindow,
    offset: Option<i32>,
}

#[derive(Default)]
struct Plan {
    pending: Vec<Slot>,
    placed: HashMap<u64, (usize, usize, Instant)>,
    // Never move an already mapped window after the user has started working.
    first_unattended_id: u64,
}

impl Plan {
    fn new(snapshot: Snapshot) -> Self {
        let mut plan = Self::default();
        for (ws, workspace) in snapshot.workspaces.into_iter().enumerate() {
            for (index, window) in workspace.windows.into_iter().enumerate() {
                plan.pending.push(Slot {
                    ws,
                    index,
                    window,
                    offset: Some(workspace.scroll_offset),
                });
            }
        }
        plan
    }

    fn claim(&mut self, id: u64, app_id: &str) -> Option<Slot> {
        if self.placed.contains_key(&id) {
            return None;
        }
        let pos = self
            .pending
            .iter()
            .position(|s| s.window.app_id.eq_ignore_ascii_case(app_id))?;
        let slot = self.pending.remove(pos);
        self.placed
            .insert(id, (slot.ws, slot.index, Instant::now()));
        Some(slot)
    }

    fn insertion(&self, slot: &Slot, ids: impl Iterator<Item = u64>) -> usize {
        ids.take_while(|id| {
            self.placed
                .get(id)
                .is_some_and(|&(ws, rank, _)| ws == slot.ws && rank < slot.index)
        })
        .count()
    }

    // Keep still-opening windows across a second crash, but never resurrect
    // a window already matched and then closed by the user.
    fn keep_pending(&self, ws: usize, workspace: &mut Workspace, ids: &[u64]) {
        for (earlier, slot) in self.pending.iter().filter(|s| s.ws == ws).enumerate() {
            if slot.window.focused {
                for window in &mut workspace.windows {
                    window.focused = false;
                }
            }
            if let Some(offset) = slot.offset {
                workspace.scroll_offset = offset;
            }
            let index = earlier + self.insertion(slot, ids.iter().copied());
            workspace.windows.insert(index, slot.window.clone());
        }
    }

    fn preserve_input(&mut self, ws: usize, next_window_id: u64) {
        self.first_unattended_id = next_window_id;
        for slot in self.pending.iter_mut().filter(|s| s.ws == ws) {
            slot.offset = None;
            slot.window.focused = false;
            slot.window.maximized = false;
            slot.window.fullscreen = false;
        }
    }
}

struct Deferred {
    top: ToplevelSurface,
    maximized: bool,
    fullscreen: bool,
}

pub(super) struct Session {
    writer: store::Writer,
    plan: Plan,
    deferred: Vec<Deferred>,
    started: Instant,
    last_sample: Instant,
    requested: usize,
    can_save: bool,
}

impl Session {
    // An idle desktop or a transient dialog after failed activations must
    // not replace the last session. Closing a real window is meaningful.
    fn should_save(&mut self, workspaces: &[Vec<ManagedWindow>]) -> bool {
        if !self.can_save {
            self.can_save = !self.plan.placed.is_empty()
                || workspaces
                    .iter()
                    .flatten()
                    .any(|w| identity(&w.window).is_some());
        }
        self.can_save
    }
}

impl NeuzotCompState {
    pub(crate) fn start_session(&mut self) -> io::Result<()> {
        if self.session.is_some() {
            return Ok(());
        }
        if self.locked || self.should_exit {
            return Err(io::Error::other("session unavailable"));
        }
        let (writer, previous) = store::Writer::open()?;
        let mut early = Vec::new();
        let mut running = Vec::new();
        let plan = if let Some(snapshot) = previous {
            // A fast client can arrive while autostart waits for XWayland.
            // Reuse that window and launch only the remaining applications.
            let mut plan = Plan::new(snapshot.clone());
            for entry in self.workspaces.iter().flatten() {
                if let Some(app) = identity(&entry.window) {
                    if let Some(slot) = plan.claim(entry.id, &app) {
                        early.push((entry.clone(), slot));
                    }
                    running.push(app);
                }
            }
            for (entry, _) in &early {
                self.remove_window_by_id(entry.id);
            }
            if self.active_windows().is_empty() {
                self.switch_workspace(snapshot.active_workspace - 1);
            }
            self.layout_mode = snapshot.layout;
            self.desktop.changed();
            self.column_ratios = std::array::from_fn(|i| snapshot.workspaces[i].column_ratio);
            self.scroll_offsets = std::array::from_fn(|i| snapshot.workspaces[i].scroll_offset);
            if !self.active_windows().is_empty() {
                self.retile();
            }
            plan
        } else {
            Plan::default()
        };
        let ids = plan
            .pending
            .iter()
            .map(|s| s.window.app_id.clone())
            .collect();
        let now = Instant::now();
        self.session = Some(Session {
            writer,
            requested: plan.pending.len() + early.len(),
            can_save: !running.is_empty() || plan.pending.is_empty(),
            plan,
            deferred: Vec::new(),
            started: now,
            last_sample: now,
        });
        for (entry, slot) in early {
            self.place_restored(entry, slot);
        }
        launch::restore(ids, running, self.socket_name.clone(), self.x11_display);
        Ok(())
    }

    pub(crate) fn session_status(&self) -> serde_json::Value {
        let session = self.session.as_ref();
        serde_json::json!({
            "ok": true,
            "enabled": session.is_some(),
            "requested": session.map_or(0, |s| s.requested),
            "pending": session.map_or(0, |s| s.plan.pending.len()),
            "placed": session.map_or(0, |s| s.plan.placed.len()),
            "expired": session.map_or(0, |s| s.requested - s.plan.pending.len() - s.plan.placed.len()),
            "write_failed": session.is_some_and(|s| s.writer.failed),
        })
    }

    pub(super) fn poll_session(&mut self) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let interval = if session.writer.failed {
            Duration::from_secs(5)
        } else {
            SAMPLE
        };
        if session.last_sample.elapsed() < interval {
            return;
        }
        session.last_sample = Instant::now();
        if session.started.elapsed() >= RESTORE_WINDOW {
            session.plan.pending.clear();
        }
        if session.should_save(&self.workspaces) && session.writer.ready() {
            let snapshot = Snapshot::capture(self, &self.session.as_ref().unwrap().plan);
            self.session.as_mut().unwrap().writer.submit(snapshot);
        }
    }

    pub(crate) fn finish_session(&mut self) {
        if let Some(mut session) = self.session.take() {
            if !session.should_save(&self.workspaces) {
                return;
            }
            session
                .writer
                .finish(Snapshot::capture(self, &session.plan));
        }
    }

    pub(crate) fn defer_for_restore(&mut self, top: &ToplevelSurface) -> bool {
        if let Some(s) = self.session.as_mut().filter(|s| !s.plan.pending.is_empty()) {
            s.deferred.push(Deferred {
                top: top.clone(),
                maximized: false,
                fullscreen: false,
            });
            return true;
        }
        false
    }

    pub(super) fn defer_window_state(
        &mut self,
        surface: &WlSurface,
        maximized: Option<bool>,
        fullscreen: Option<bool>,
    ) -> bool {
        let Some(new) = self.session.as_mut().and_then(|s| {
            s.deferred
                .iter_mut()
                .find(|d| d.top.wl_surface() == surface)
        }) else {
            return false;
        };
        if let Some(value) = maximized {
            new.maximized = value;
        }
        if let Some(value) = fullscreen {
            new.fullscreen = value;
        }
        true
    }

    pub(crate) fn map_deferred_toplevel(&mut self, surface: &WlSurface) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        if let Some(i) = session
            .deferred
            .iter()
            .position(|d| d.top.wl_surface() == surface)
        {
            let deferred = session.deferred.swap_remove(i);
            self.manage_window(
                Window::new_wayland_window(deferred.top),
                deferred.maximized,
                deferred.fullscreen,
            );
        }
    }

    pub(crate) fn forget_deferred_toplevel(&mut self, top: &ToplevelSurface) {
        if let Some(session) = &mut self.session {
            session
                .deferred
                .retain(|d| d.top.xdg_toplevel() != top.xdg_toplevel());
        }
    }

    pub(crate) fn is_startup_activation(&self, id: u64) -> bool {
        self.session
            .as_ref()
            .and_then(|s| s.plan.placed.get(&id))
            .is_some_and(|(_, _, at)| at.elapsed() < Duration::from_secs(2))
    }

    pub(super) fn restore_slot(&mut self, entry: &ManagedWindow) -> Option<Slot> {
        let s = self.session.as_mut()?;
        if s.plan.pending.is_empty() || s.started.elapsed() >= RESTORE_WINDOW {
            return None;
        }
        s.plan.claim(entry.id, &identity(&entry.window)?)
    }

    // Some clients publish app_id or WM_CLASS only after their first map.
    pub(crate) fn retry_session_placement(&mut self, id: u64) {
        if self.locked
            || self.active_grab.is_some()
            || !self.session.as_ref().is_some_and(|s| {
                !s.plan.pending.is_empty()
                    && id >= s.plan.first_unattended_id
                    && !s.plan.placed.contains_key(&id)
            })
        {
            return;
        }
        let Some(entry) = self
            .workspaces
            .iter()
            .flatten()
            .find(|w| w.id == id)
            .cloned()
        else {
            return;
        };
        if let Some(slot) = self.restore_slot(&entry) {
            self.remove_window_by_id(id);
            self.place_restored(entry, slot);
        }
    }

    pub(crate) fn preserve_session_input(&mut self) {
        if self.locked || self.focused_idx[self.active_ws].is_none() {
            return;
        }
        if let Some(s) = &mut self.session {
            s.plan.preserve_input(self.active_ws, self.next_window_id);
        }
    }

    pub(super) fn place_restored(&mut self, mut entry: ManagedWindow, slot: Slot) {
        let plan = &self.session.as_ref().unwrap().plan;
        let ws = slot.ws;
        let stack = &mut self.workspaces[ws];
        let index = plan.insertion(&slot, stack.iter().map(|w| w.id));
        let saved = slot.window;
        let current = self.focused_idx[ws];
        let focus = current.is_none()
            || (saved.focused && current.is_some_and(|i| plan.placed.contains_key(&stack[i].id)));
        self.focused_idx[ws] = if focus {
            Some(index)
        } else {
            current.map(|i| i + usize::from(index <= i))
        };
        if let Some(offset) = slot.offset {
            self.scroll_offsets[ws] = offset;
        }
        entry.floating = saved.floating;
        entry.floating_geo = saved
            .floating_geo
            .map(|[x, y, w, h]| Rectangle::new((x, y).into(), (w, h).into()));
        entry.snap = saved.snap;
        entry.scroll_width = saved.scroll_width;
        entry.row_weight = saved.row_weight;
        entry.fullscreen = saved.fullscreen && focus;
        entry.maximized = saved.maximized && focus;
        stack.insert(index, entry);
        if ws == self.active_ws {
            self.retile();
        } else {
            // Restore geometry without mapping a hidden window or moving input.
            self.configure_workspace(ws, None);
        }
    }
}

#[cfg(test)]
mod tests;
