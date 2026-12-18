//! Ephemeral desktop views. Revisions are local to a single subscription.
use serde::{Deserialize, Serialize};

/// Byte limit for one JSON frame, including the newline.
pub const FRAME_LIMIT: usize = 4 * 1024 * 1024;
pub const THEME: &str = "appearance";
pub const WORKSPACE: &str = "workspace";
pub const DEVICES: &str = "devices";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot<T> {
    pub revision: u64,
    pub value: T,
}

/// Effective appearance after resolving automatic mode and user overrides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Appearance {
    pub light: bool,
    /// sRGB bytes, independent of the target renderer's color space.
    pub accent: [u8; 3],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub workspace: usize,
    pub layout: String,
    pub clients: Vec<OpenWindow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct OpenWindow {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub is_focused: bool,
    pub id: u64,
    pub app_id: String,
    pub title: String,
    pub workspace: usize,
    pub is_visible: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioNode {
    pub id: u32,
    pub name: String,
    /// Confirmed linear gain. A silent device is Some(0.0).
    pub volume: Option<f32>,
    pub muted: bool,
    pub is_default: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Devices {
    pub sinks: Vec<AudioNode>,
    pub sources: Vec<AudioNode>,
    pub brightness: Option<u8>,
}
