use serde_json::Value;
use std::process::Stdio;

use crate::state::drawer::{DrawerSide, SurfaceMode};

/// Horizontal focus navigation direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusDir {
    Left,
    Right,
}

impl FocusDir {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        }
    }
}

/// Snapshot of a window manager client relevant to horizontal edge navigation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WmClient {
    pub id: u64,
    pub monitor: String,
    pub x: i32,
    pub width: i32,
    pub is_visible: bool,
    pub is_minimized: bool,
}

impl WmClient {
    pub fn right_edge(&self) -> i32 {
        self.x + self.width
    }
}

/// Drawer focus state abstracted from Wayland/domain details for pure navigation logic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawerFocusState {
    Closed,
    Open,
    Focused,
}

impl DrawerFocusState {
    pub fn from_drawer(surface_mode: SurfaceMode, drawer_focused: bool) -> Self {
        if surface_mode != SurfaceMode::Drawer {
            Self::Closed
        } else if drawer_focused {
            Self::Focused
        } else {
            Self::Open
        }
    }
}

/// Declarative navigation plan produced by `plan_smart_focus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartFocusAction {
    NoOp,
    FocusDrawer,
    UnfocusDrawerAndFocusClient(Option<u64>),
    FocusDir(FocusDir),
}

/// Drawer-side focus change requested after executing WM navigation.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawerFocusEffect {
    None,
    FocusDrawer,
    UnfocusDrawer,
}

/// Adapter trait decoupling smart focus navigation from concrete window manager IPC (`mmsg`).
pub trait WmAdapter {
    fn active_monitor_name(&self) -> Option<String>;
    fn focusing_client(&self) -> Option<WmClient>;
    fn visible_clients(&self, monitor: &str) -> Vec<WmClient>;
    fn focus_client(&self, id: u64);
    fn focus_dir(&self, dir: FocusDir);
}

/// Concrete `WmAdapter` backed by MangoWC's `mmsg` CLI.
#[derive(Debug, Default, Clone, Copy)]
pub struct MangoWmAdapter;

impl MangoWmAdapter {
    fn query_json(args: &[&str]) -> Option<Value> {
        let out = crate::mango_ipc::mmsg_command()
            .args(args)
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        serde_json::from_slice(&out.stdout).ok()
    }

    fn dispatch(args: &[&str]) {
        let _ = crate::mango_ipc::mmsg_command()
            .arg("dispatch")
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

impl WmAdapter for MangoWmAdapter {
    fn active_monitor_name(&self) -> Option<String> {
        let v = Self::query_json(&["get", "all-monitors"])?;
        parse_active_monitor_name(&v)
    }

    fn focusing_client(&self) -> Option<WmClient> {
        let v = Self::query_json(&["get", "focusing-client"])?;
        parse_client(&v)
    }

    fn visible_clients(&self, monitor: &str) -> Vec<WmClient> {
        let Some(v) = Self::query_json(&["get", "all-clients"]) else {
            return Vec::new();
        };
        parse_visible_clients(&v, monitor)
    }

    fn focus_client(&self, id: u64) {
        let target = format!("client,{id}");
        Self::dispatch(&["focusid", &target]);
    }

    fn focus_dir(&self, dir: FocusDir) {
        let arg = format!("focusdir,{}", dir.as_str());
        Self::dispatch(&[&arg]);
    }
}

/// Concrete `WmAdapter` backed by `neuzot-comp`'s Unix domain socket IPC.
#[derive(Debug, Default, Clone, Copy)]
pub struct NeuzotCompWmAdapter;

impl WmAdapter for NeuzotCompWmAdapter {
    fn active_monitor_name(&self) -> Option<String> {
        let v = crate::mango_ipc::query_comp_json("monitors")?;
        parse_active_monitor_name(&v)
    }

    fn focusing_client(&self) -> Option<WmClient> {
        let v = crate::mango_ipc::query_comp_json("focused")?;
        parse_client(&v)
    }

    fn visible_clients(&self, monitor: &str) -> Vec<WmClient> {
        let Some(v) = crate::mango_ipc::query_comp_json("clients") else {
            return Vec::new();
        };
        parse_visible_clients(&v, monitor)
    }

    fn focus_client(&self, id: u64) {
        let _ = crate::mango_ipc::send_comp_ipc(&format!("focus-id {id}"));
    }

    fn focus_dir(&self, dir: FocusDir) {
        let _ = crate::mango_ipc::send_comp_ipc(&format!("focus-dir {}", dir.as_str()));
    }
}

/// Auto-detecting `WmAdapter`: uses `NeuzotCompWmAdapter` when the `neuzot-comp` IPC socket
/// is present, and falls back to `MangoWmAdapter` (`mmsg`) otherwise.
#[derive(Debug, Default, Clone, Copy)]
pub struct AutoWmAdapter;

impl WmAdapter for AutoWmAdapter {
    fn active_monitor_name(&self) -> Option<String> {
        if crate::mango_ipc::is_neuzot_comp_available() {
            NeuzotCompWmAdapter.active_monitor_name()
        } else {
            MangoWmAdapter.active_monitor_name()
        }
    }

    fn focusing_client(&self) -> Option<WmClient> {
        if crate::mango_ipc::is_neuzot_comp_available() {
            NeuzotCompWmAdapter.focusing_client()
        } else {
            MangoWmAdapter.focusing_client()
        }
    }

    fn visible_clients(&self, monitor: &str) -> Vec<WmClient> {
        if crate::mango_ipc::is_neuzot_comp_available() {
            NeuzotCompWmAdapter.visible_clients(monitor)
        } else {
            MangoWmAdapter.visible_clients(monitor)
        }
    }

    fn focus_client(&self, id: u64) {
        if crate::mango_ipc::is_neuzot_comp_available() {
            NeuzotCompWmAdapter.focus_client(id);
        } else {
            MangoWmAdapter.focus_client(id);
        }
    }

    fn focus_dir(&self, dir: FocusDir) {
        if crate::mango_ipc::is_neuzot_comp_available() {
            NeuzotCompWmAdapter.focus_dir(dir);
        } else {
            MangoWmAdapter.focus_dir(dir);
        }
    }
}

fn json_i32(v: &Value, key: &str) -> Option<i32> {
    let field = v.get(key)?;
    field
        .as_i64()
        .map(|n| n as i32)
        .or_else(|| field.as_f64().map(|f| f.round() as i32))
}

pub fn parse_active_monitor_name(v: &Value) -> Option<String> {
    v.get("monitors")?
        .as_array()?
        .iter()
        .find(|m| m.get("active").and_then(|a| a.as_bool()).unwrap_or(false))
        .and_then(|m| m.get("name"))
        .and_then(|n| n.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn parse_client(v: &Value) -> Option<WmClient> {
    let id = v.get("id")?.as_u64()?;
    let monitor = v
        .get("monitor")
        .and_then(|m| m.as_str())
        .unwrap_or("")
        .to_string();
    let x = json_i32(v, "x").unwrap_or(0);
    let width = json_i32(v, "width").unwrap_or(0);
    let is_visible = v
        .get("is_visible")
        .and_then(|b| b.as_bool())
        .unwrap_or(false);
    let is_minimized = v
        .get("is_minimized")
        .and_then(|b| b.as_bool())
        .unwrap_or(false);
    Some(WmClient {
        id,
        monitor,
        x,
        width,
        is_visible,
        is_minimized,
    })
}

pub fn parse_visible_clients(v: &Value, monitor: &str) -> Vec<WmClient> {
    let Some(arr) = v.get("clients").and_then(|c| c.as_array()) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(parse_client)
        .filter(|c| c.monitor == monitor && c.is_visible && !c.is_minimized)
        .collect()
}

fn edge_client(clients: &[WmClient], side: DrawerSide) -> Option<&WmClient> {
    match side {
        DrawerSide::Right => clients.iter().max_by_key(|c| c.right_edge()),
        DrawerSide::Left => clients.iter().min_by_key(|c| c.x),
    }
}

/// Computes symmetric horizontal focus movement treating an open drawer as the leftmost or
/// rightmost tile on the active monitor depending on `drawer_side`.
pub fn plan_smart_focus(
    wm: &dyn WmAdapter,
    drawer_state: DrawerFocusState,
    drawer_side: DrawerSide,
    dir: FocusDir,
) -> SmartFocusAction {
    const EDGE_TOLERANCE_PX: i32 = 5;

    let (toward_dir, away_dir) = match drawer_side {
        DrawerSide::Right => (FocusDir::Right, FocusDir::Left),
        DrawerSide::Left => (FocusDir::Left, FocusDir::Right),
    };

    // 1. Moving away from the drawer side
    if dir == away_dir {
        if drawer_state == DrawerFocusState::Focused {
            let edge_id = wm.active_monitor_name().and_then(|mon| {
                let clients = wm.visible_clients(&mon);
                edge_client(&clients, drawer_side).map(|c| c.id)
            });
            return SmartFocusAction::UnfocusDrawerAndFocusClient(edge_id);
        }
        return SmartFocusAction::FocusDir(away_dir);
    }

    // 2. Moving toward the drawer side
    match drawer_state {
        DrawerFocusState::Focused => SmartFocusAction::NoOp,
        DrawerFocusState::Closed => SmartFocusAction::FocusDir(toward_dir),
        DrawerFocusState::Open => {
            let cur = wm.focusing_client();
            let clients = wm
                .active_monitor_name()
                .map(|mon| wm.visible_clients(&mon))
                .unwrap_or_default();
            let edge = edge_client(&clients, drawer_side);

            let at_edge = match (cur, edge) {
                (None, _) | (_, None) => true,
                (Some(c), Some(e)) => {
                    c.id == e.id
                        || match drawer_side {
                            DrawerSide::Right => c.right_edge() >= e.right_edge() - EDGE_TOLERANCE_PX,
                            DrawerSide::Left => c.x <= e.x + EDGE_TOLERANCE_PX,
                        }
                }
            };

            if at_edge {
                SmartFocusAction::FocusDrawer
            } else {
                SmartFocusAction::FocusDir(toward_dir)
            }
        }
    }
}

/// Plans and applies WM-side focus actions, returning any required drawer focus transition.
#[cfg(test)]
pub fn execute_smart_focus(
    wm: &dyn WmAdapter,
    drawer_state: DrawerFocusState,
    drawer_side: DrawerSide,
    dir: FocusDir,
) -> DrawerFocusEffect {
    match plan_smart_focus(wm, drawer_state, drawer_side, dir) {
        SmartFocusAction::NoOp => DrawerFocusEffect::None,
        SmartFocusAction::FocusDrawer => DrawerFocusEffect::FocusDrawer,
        SmartFocusAction::UnfocusDrawerAndFocusClient(client_id) => {
            if let Some(id) = client_id {
                wm.focus_client(id);
            }
            DrawerFocusEffect::UnfocusDrawer
        }
        SmartFocusAction::FocusDir(d) => {
            wm.focus_dir(d);
            DrawerFocusEffect::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum WmCall {
        FocusClient(u64),
        FocusDir(FocusDir),
    }

    struct MockWmAdapter {
        monitor: Option<String>,
        focusing: Option<WmClient>,
        clients: Vec<WmClient>,
        calls: RefCell<Vec<WmCall>>,
    }

    impl MockWmAdapter {
        fn new(monitor: &str, focusing: Option<WmClient>, clients: Vec<WmClient>) -> Self {
            Self {
                monitor: Some(monitor.to_string()),
                focusing,
                clients,
                calls: RefCell::new(Vec::new()),
            }
        }

        fn calls(&self) -> Vec<WmCall> {
            self.calls.borrow().clone()
        }
    }

    impl WmAdapter for MockWmAdapter {
        fn active_monitor_name(&self) -> Option<String> {
            self.monitor.clone()
        }

        fn focusing_client(&self) -> Option<WmClient> {
            self.focusing.clone()
        }

        fn visible_clients(&self, monitor: &str) -> Vec<WmClient> {
            self.clients
                .iter()
                .filter(|c| c.monitor == monitor && c.is_visible && !c.is_minimized)
                .cloned()
                .collect()
        }

        fn focus_client(&self, id: u64) {
            self.calls.borrow_mut().push(WmCall::FocusClient(id));
        }

        fn focus_dir(&self, dir: FocusDir) {
            self.calls.borrow_mut().push(WmCall::FocusDir(dir));
        }
    }

    fn client(id: u64, x: i32, width: i32) -> WmClient {
        WmClient {
            id,
            monitor: "DP-2".into(),
            x,
            width,
            is_visible: true,
            is_minimized: false,
        }
    }

    #[test]
    fn right_drawer_enter_from_edge_and_normal_move_from_inner_tile() {
        let left_tile = client(1, 0, 1200);
        let right_tile = client(2, 1200, 1200);

        // Inner tile moving right -> normal focusdir right
        let wm_inner = MockWmAdapter::new(
            "DP-2",
            Some(left_tile.clone()),
            vec![left_tile.clone(), right_tile.clone()],
        );
        let eff = execute_smart_focus(
            &wm_inner,
            DrawerFocusState::Open,
            DrawerSide::Right,
            FocusDir::Right,
        );
        assert_eq!(eff, DrawerFocusEffect::None);
        assert_eq!(wm_inner.calls(), vec![WmCall::FocusDir(FocusDir::Right)]);

        // Rightmost tile moving right -> focuses drawer
        let wm_edge = MockWmAdapter::new(
            "DP-2",
            Some(right_tile.clone()),
            vec![left_tile, right_tile],
        );
        let eff = execute_smart_focus(
            &wm_edge,
            DrawerFocusState::Open,
            DrawerSide::Right,
            FocusDir::Right,
        );
        assert_eq!(eff, DrawerFocusEffect::FocusDrawer);
        assert!(wm_edge.calls().is_empty());
    }

    #[test]
    fn right_drawer_escape_focuses_rightmost_tile_and_toward_is_noop() {
        let left_tile = client(1, 0, 1200);
        let right_tile = client(2, 1200, 1200);
        let minimized_farther = WmClient {
            id: 3,
            monitor: "DP-2".into(),
            x: 2400,
            width: 1200,
            is_visible: true,
            is_minimized: true,
        };

        let wm = MockWmAdapter::new(
            "DP-2",
            None,
            vec![left_tile, right_tile, minimized_farther],
        );
        let eff_escape = execute_smart_focus(
            &wm,
            DrawerFocusState::Focused,
            DrawerSide::Right,
            FocusDir::Left,
        );
        assert_eq!(eff_escape, DrawerFocusEffect::UnfocusDrawer);
        assert_eq!(wm.calls(), vec![WmCall::FocusClient(2)]);

        // Already focused on right drawer, pressing right is a no-op
        let wm_noop = MockWmAdapter::new("DP-2", None, vec![]);
        let eff_noop = execute_smart_focus(
            &wm_noop,
            DrawerFocusState::Focused,
            DrawerSide::Right,
            FocusDir::Right,
        );
        assert_eq!(eff_noop, DrawerFocusEffect::None);
        assert!(wm_noop.calls().is_empty());
    }

    #[test]
    fn left_drawer_enter_from_leftmost_tile_and_escape_to_leftmost_tile() {
        let left_tile = client(10, 440, 1000);
        let right_tile = client(20, 1440, 1000);

        // Moving left from right tile -> normal focusdir left
        let wm_inner = MockWmAdapter::new(
            "DP-2",
            Some(right_tile.clone()),
            vec![left_tile.clone(), right_tile.clone()],
        );
        assert_eq!(
            execute_smart_focus(
                &wm_inner,
                DrawerFocusState::Open,
                DrawerSide::Left,
                FocusDir::Left
            ),
            DrawerFocusEffect::None
        );
        assert_eq!(wm_inner.calls(), vec![WmCall::FocusDir(FocusDir::Left)]);

        // Moving left from leftmost tile (or within 5px tolerance) -> enters left drawer
        let almost_left = client(11, 444, 1000);
        let wm_edge = MockWmAdapter::new(
            "DP-2",
            Some(almost_left),
            vec![left_tile.clone(), right_tile.clone()],
        );
        assert_eq!(
            execute_smart_focus(
                &wm_edge,
                DrawerFocusState::Open,
                DrawerSide::Left,
                FocusDir::Left
            ),
            DrawerFocusEffect::FocusDrawer
        );
        assert!(wm_edge.calls().is_empty());

        // Escaping left drawer (pressing right) -> unfocuses drawer and focuses leftmost visible tile
        let wm_escape = MockWmAdapter::new("DP-2", None, vec![left_tile, right_tile]);
        assert_eq!(
            execute_smart_focus(
                &wm_escape,
                DrawerFocusState::Focused,
                DrawerSide::Left,
                FocusDir::Right
            ),
            DrawerFocusEffect::UnfocusDrawer
        );
        assert_eq!(wm_escape.calls(), vec![WmCall::FocusClient(10)]);

        // Already focused on left drawer, pressing left is a no-op
        let wm_noop = MockWmAdapter::new("DP-2", None, vec![]);
        assert_eq!(
            execute_smart_focus(
                &wm_noop,
                DrawerFocusState::Focused,
                DrawerSide::Left,
                FocusDir::Left
            ),
            DrawerFocusEffect::None
        );
        assert!(wm_noop.calls().is_empty());
    }

    #[test]
    fn closed_drawer_always_delegates_to_wm_focus_dir() {
        let tile = client(1, 0, 2560);
        let wm = MockWmAdapter::new("DP-2", Some(tile.clone()), vec![tile]);

        assert_eq!(
            execute_smart_focus(&wm, DrawerFocusState::Closed, DrawerSide::Right, FocusDir::Right),
            DrawerFocusEffect::None
        );
        assert_eq!(
            execute_smart_focus(&wm, DrawerFocusState::Closed, DrawerSide::Right, FocusDir::Left),
            DrawerFocusEffect::None
        );
        assert_eq!(
            execute_smart_focus(&wm, DrawerFocusState::Closed, DrawerSide::Left, FocusDir::Left),
            DrawerFocusEffect::None
        );
        assert_eq!(
            wm.calls(),
            vec![
                WmCall::FocusDir(FocusDir::Right),
                WmCall::FocusDir(FocusDir::Left),
                WmCall::FocusDir(FocusDir::Left),
            ]
        );
    }

    #[test]
    fn parses_mmsg_monitor_and_visible_client_json() {
        let mon_json: Value = serde_json::json!({
            "monitors": [
                { "name": "HDMI-1", "active": false },
                { "name": "DP-2", "active": true }
            ]
        });
        assert_eq!(parse_active_monitor_name(&mon_json).as_deref(), Some("DP-2"));

        let clients_json: Value = serde_json::json!({
            "clients": [
                { "id": 15, "monitor": "DP-2", "x": 1405, "width": 3710, "is_visible": true, "is_minimized": false },
                { "id": 16, "monitor": "DP-2", "x": 0, "width": 1000, "is_visible": false, "is_minimized": false },
                { "id": 17, "monitor": "DP-2", "x": 0, "width": 1000, "is_visible": true, "is_minimized": true },
                { "id": 18, "monitor": "HDMI-1", "x": 0, "width": 1000, "is_visible": true, "is_minimized": false }
            ]
        });
        let visible = parse_visible_clients(&clients_json, "DP-2");
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].id, 15);
        assert_eq!(visible[0].right_edge(), 5115);
    }

    #[test]
    fn parses_neuzot_comp_monitors_clients_and_focused_json() {
        let monitors_json: Value = serde_json::json!({
            "monitors": [
                { "name": "DP-1", "x": 0, "y": 0, "width": 5120, "height": 2160, "scale": 1.0, "active": true }
            ]
        });
        assert_eq!(parse_active_monitor_name(&monitors_json).as_deref(), Some("DP-1"));

        let clients_json: Value = serde_json::json!({
            "clients": [
                {
                    "id": 101,
                    "app_id": "kitty",
                    "title": "fish",
                    "monitor": "DP-1",
                    "x": 0,
                    "y": 0,
                    "width": 2560,
                    "height": 2160,
                    "workspace": 1,
                    "is_visible": true,
                    "is_minimized": false,
                    "is_floating": false,
                    "is_fullscreen": false
                },
                {
                    "id": 102,
                    "app_id": "chromium",
                    "title": "Browser",
                    "monitor": "DP-1",
                    "x": 2560,
                    "y": 0,
                    "width": 2560,
                    "height": 2160,
                    "workspace": 1,
                    "is_visible": true,
                    "is_minimized": false,
                    "is_floating": false,
                    "is_fullscreen": false
                },
                {
                    "id": 103,
                    "app_id": "hidden",
                    "title": "WS2",
                    "monitor": "DP-1",
                    "x": 0,
                    "y": 0,
                    "width": 5120,
                    "height": 2160,
                    "workspace": 2,
                    "is_visible": false,
                    "is_minimized": false,
                    "is_floating": false,
                    "is_fullscreen": false
                }
            ]
        });
        let visible = parse_visible_clients(&clients_json, "DP-1");
        assert_eq!(visible.len(), 2);
        assert_eq!(visible[0].id, 101);
        assert_eq!(visible[1].id, 102);
        assert_eq!(visible[1].right_edge(), 5120);

        let focused_obj: Value = serde_json::json!({
            "id": 102,
            "app_id": "chromium",
            "title": "Browser",
            "monitor": "DP-1",
            "x": 2560,
            "y": 0,
            "width": 2560,
            "height": 2160,
            "workspace": 1,
            "is_visible": true,
            "is_minimized": false,
            "is_floating": false,
            "is_fullscreen": false
        });
        let focused = parse_client(&focused_obj).unwrap();
        assert_eq!(focused.id, 102);
        assert_eq!(focused.monitor, "DP-1");

        // `focused` returns JSON null when no client is focused
        assert_eq!(parse_client(&Value::Null), None);
    }
}
