//! The compositor socket and configured shortcuts accept the same commands.
use crate::CompLayoutMode as LayoutMode;

pub const WORKSPACE_COUNT: usize = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusDirection {
    Left,
    Right,
    Up,
    Down,
}

impl FocusDirection {
    pub fn from_arg(s: &str) -> Option<Self> {
        match s {
            "left" | "l" => Some(Self::Left),
            "right" | "r" => Some(Self::Right),
            "up" | "u" => Some(Self::Up),
            "down" | "d" => Some(Self::Down),
            _ => None,
        }
    }
}

impl LayoutMode {
    pub fn next(self) -> Self {
        match self {
            Self::CenterTile => Self::Tile,
            Self::Tile => Self::Scroller,
            Self::Scroller => Self::Floating,
            Self::Floating => Self::CenterTile,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Floating => "floating",
            Self::CenterTile => "center_tile",
            Self::Tile => "tile",
            Self::Scroller => "scroller",
        }
    }

    pub fn from_arg(s: &str) -> Option<Self> {
        match s {
            "floating" => Some(Self::Floating),
            "center_tile" | "ct" => Some(Self::CenterTile),
            "tile" => Some(Self::Tile),
            "scroller" => Some(Self::Scroller),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeAxis {
    Width,
    Height,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcCommand {
    Status,
    SessionStart,
    SessionStatus,
    Monitors,
    Clients,
    Focused,
    DialTarget(u128),
    DialFocus(u64),
    Browser(Option<u64>, crate::browser::BrowserCommand),
    Cursor,
    TextTarget(bool),
    SwitchWorkspace(usize),
    RelativeWorkspace {
        step: isize,
        occupied: bool,
        carry: bool,
    },
    MoveTile(FocusDirection),
    ResizeFocused(ResizeAxis, i32),
    MoveToWorkspace(usize),
    MoveFocusedId(u64, usize),
    MapDrop(u64, usize, Option<u64>),
    SetLayout(LayoutMode),
    CycleLayout,
    FocusDelta(isize),
    FocusDir(FocusDirection),
    Overview,
    FocusId(u64),
    ToggleFloating,
    ToggleMaximized,
    ToggleFullscreen,
    CloseFocused,
    SpawnTerminal,
    Spawn(String),
    Reload,
    Quit,
}

pub fn parse_ipc_command(line: &str) -> Result<IpcCommand, String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Err("empty ipc command".to_string());
    }

    // Handle `spawn <cmd...>` before splitting whitespace so inner arguments/quotes stay intact.
    if let Some(rest) = trimmed.strip_prefix("spawn") {
        if rest.is_empty() {
            return Err("spawn requires a command".to_string());
        }
        if rest.starts_with(char::is_whitespace) {
            let cmd = rest.trim();
            if cmd.is_empty() {
                return Err("spawn requires a command".to_string());
            }
            return Ok(IpcCommand::Spawn(cmd.to_string()));
        }
    }

    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    match parts.as_slice() {
        ["status"] => Ok(IpcCommand::Status),
        ["session-start"] => Ok(IpcCommand::SessionStart),
        ["session-status"] => Ok(IpcCommand::SessionStatus),
        ["monitors"] => Ok(IpcCommand::Monitors),
        ["clients"] => Ok(IpcCommand::Clients),
        ["browser", target, action] => {
            let id = match *target {
                "focused" => None,
                value => Some(value.parse().map_err(|_| "invalid window id")?),
            };
            let cmd =
                crate::browser::BrowserCommand::parse(action).ok_or("unknown browser action")?;
            Ok(IpcCommand::Browser(id, cmd))
        }
        ["dial-target", at] => at
            .parse()
            .map(IpcCommand::DialTarget)
            .map_err(|_| "invalid timestamp".into()),
        ["dial-focus", id] => id
            .parse()
            .map(IpcCommand::DialFocus)
            .map_err(|_| "invalid id".into()),
        ["focused"] => Ok(IpcCommand::Focused),
        ["text-target", "selection"] => Ok(IpcCommand::TextTarget(true)),
        ["text-target", "pointer"] => Ok(IpcCommand::TextTarget(false)),
        ["cursor"] => Ok(IpcCommand::Cursor),
        ["resize-focused", axis, step] => {
            let axis = match *axis {
                "width" => ResizeAxis::Width,
                "height" => ResizeAxis::Height,
                _ => return Err("expected width or height".into()),
            };
            let step = step
                .parse::<i32>()
                .ok()
                .filter(|v| (1..=4096).contains(&v.unsigned_abs()))
                .ok_or("expected a nonzero resize step within 4096 pixels")?;
            Ok(IpcCommand::ResizeFocused(axis, step))
        }
        ["move-tile", dir] => FocusDirection::from_arg(dir)
            .map(IpcCommand::MoveTile)
            .ok_or_else(|| format!("invalid direction: {dir}")),
        [op @ ("ws" | "move-ws"), dir @ ("next" | "prev")]
        | [op @ "ws", dir @ ("next-used" | "prev-used")] => Ok(IpcCommand::RelativeWorkspace {
            step: if dir.starts_with("next") { 1 } else { -1 },
            occupied: dir.ends_with("-used"),
            carry: *op == "move-ws",
        }),
        ["ws", n] => parse_ws(n).map(IpcCommand::SwitchWorkspace),
        ["map-drop", id, n, anchor] => Ok(IpcCommand::MapDrop(
            id.parse().map_err(|_| "invalid window id")?,
            parse_ws(n)?,
            if *anchor == "end" {
                None
            } else {
                Some(anchor.parse().map_err(|_| "invalid target")?)
            },
        )),
        ["move-id", id, n] => Ok(IpcCommand::MoveFocusedId(
            id.parse().map_err(|_| "invalid window id")?,
            parse_ws(n)?,
        )),
        ["move-ws", n] => parse_ws(n).map(IpcCommand::MoveToWorkspace),
        ["layout", "next"] => Ok(IpcCommand::CycleLayout),
        ["layout", mode] => LayoutMode::from_arg(mode)
            .map(IpcCommand::SetLayout)
            .ok_or_else(|| format!("unknown layout: {mode}")),
        ["focus", "next"] => Ok(IpcCommand::FocusDelta(1)),
        ["focus", "prev"] => Ok(IpcCommand::FocusDelta(-1)),
        ["focus-dir", dir] => FocusDirection::from_arg(dir)
            .map(IpcCommand::FocusDir)
            .ok_or_else(|| format!("unknown focus direction: {dir}")),
        ["overview"] => Ok(IpcCommand::Overview),
        ["focus-id", id] => id
            .parse::<u64>()
            .map(IpcCommand::FocusId)
            .map_err(|_| format!("invalid window id: {id}")),
        ["toggle-floating"] => Ok(IpcCommand::ToggleFloating),
        ["toggle-maximized"] => Ok(IpcCommand::ToggleMaximized),
        ["toggle-fullscreen"] => Ok(IpcCommand::ToggleFullscreen),
        ["close"] => Ok(IpcCommand::CloseFocused),
        ["spawn-terminal"] => Ok(IpcCommand::SpawnTerminal),
        ["reload"] => Ok(IpcCommand::Reload),
        ["quit"] => Ok(IpcCommand::Quit),
        _ => Err(format!("unknown ipc command: {trimmed}")),
    }
}

fn parse_ws(s: &str) -> Result<usize, String> {
    let n: usize = s.parse().map_err(|_| format!("invalid workspace: {s}"))?;
    if (1..=WORKSPACE_COUNT).contains(&n) {
        Ok(n - 1)
    } else {
        Err(format!("workspace out of range (1..={WORKSPACE_COUNT}): {n}"))
    }
}
