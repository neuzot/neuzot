//! Native Explorer presentation. The host provides a layout cache, input,
//! and platform effects. Only Explorer's service executes filesystem work.
pub mod controls;
pub mod files;
pub mod preview;
pub mod jobs;
mod controller;
pub use controller::{Effect, Key};
