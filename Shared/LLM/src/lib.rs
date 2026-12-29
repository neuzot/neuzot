//! Headless CLI providers, model resolution and streaming. Callers choose the
//! task, model preferences, credentials and how to present a result.
mod catalog;
mod execution;
mod models;
mod process;
mod providers;
mod wire;

pub use catalog::*;
pub use execution::*;
pub use models::*;
pub use process::*;
pub use providers::*;
pub use wire::*;
