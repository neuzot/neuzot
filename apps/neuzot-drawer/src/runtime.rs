//! Non-domain runtime state: Wayland/wgpu handles, overlay surfaces and channels.
//!
//! Keeping this separate from `DomainState` makes the reducer boundary
//! explicit: `reduce` only ever receives `&mut DomainState`. `AppState`
//! dereferences to `ShellRuntime` so existing call sites keep using
//! `state.wl` without leaking runtime handles into the domain
//! model. Declaration order is significant: GPU surfaces must be dropped
//! before the Wayland handles they were created from.

use std::collections::HashMap;
use std::sync::mpsc;

use smithay_client_toolkit::reexports::calloop::channel;

use crate::app::ClipboardRequestKind;
use crate::ipc::IpcCommand;
use crate::locus_controller::LocusSurface;
use crate::renderer::GlassRenderer;
use crate::services::ai_backend::AiEvent;
use crate::services::clipboard_store::ClipboardHistoryHandle;
use crate::services::control_backend::ControlClientHandle;
use crate::services::store_client::StoreClientHandle;
use crate::services::term_pty::TermPtyService;
use crate::wayland::WaylandHandles;

pub(crate) struct ShellRuntime {
    pub(crate) accessibility_tx: channel::Sender<neuzot_ui::accessibility::Event>,
    pub(crate) accessibility: Option<neuzot_ui::accessibility::Window<crate::accessibility::Target>>,
    pub(crate) inspector: crate::services::component_inspector::ComponentInspector,
    pub(crate) renderer: Option<GlassRenderer>,
    pub(crate) locus_surface: LocusSurface,
    pub(crate) wl: WaylandHandles,
    pub(crate) pending_drawer_close: bool,
    pub(crate) hub_tx: channel::Sender<crate::state::keyhub::Reply>,
    pub(crate) ai_tx: channel::Sender<AiEvent>,
    pub(crate) terminal_copy_tx: channel::Sender<(u64, bool)>,
    pub(crate) ai_stdin_tx: Option<mpsc::Sender<String>>,
    pub(crate) ipc_tx: channel::Sender<IpcCommand>,
    pub(crate) store_client: StoreClientHandle,
    pub(crate) levels: crate::services::volume::Worker,
    pub(crate) level_id: u64,
    pub(crate) pointer_status_tx: channel::Sender<neuzot_proto::PointerCapabilities>,
    pub(crate) job_runs_tx: mpsc::Sender<crate::services::job_runs::Request>,
    pub(crate) files_tx: mpsc::Sender<crate::services::files::Request>,
    pub(crate) preview_tx: mpsc::Sender<crate::services::file_preview::Request>,
    pub(crate) memo_import_tx: channel::Sender<crate::wayland::memo_transfer::Import>,
    pub(crate) memo_analysis_tx: mpsc::Sender<crate::state::memo::analysis::Job>,
    pub(crate) memo_image_tx: mpsc::Sender<crate::services::file_preview::Request>,
    pub(crate) control_client: ControlClientHandle,
    pub(crate) clipboard_history: ClipboardHistoryHandle,
    pub(crate) clipboard_requests: HashMap<u64, (ClipboardRequestKind, crate::app::clipboard::Destination)>,
    pub(crate) clipboard_next_id: u64,
    pub(crate) term_pty: TermPtyService,
}
