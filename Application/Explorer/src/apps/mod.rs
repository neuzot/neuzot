use neuzot_config::paths;
mod ranking;
pub use ranking::{ranked, now_unix_secs};
mod appimage;
mod monitor;
pub use monitor::{watch_apps, watch_appimages};
mod catalog;
mod frecency;
mod icon;
mod launch;
pub use launch::start;
mod model;

pub use catalog::load_desktop_apps;
pub use frecency::{export_history, load_app_frecency, restore_history, save_app_frecency};
pub use icon::resolve_icon_path;
pub use frecency::record_attempt;
pub use model::{AppEntry, AppId, FrecencyEntry};

#[cfg(test)]
mod tests;
