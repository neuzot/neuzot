mod catalog;
mod launch;
mod model;
mod monitor;

#[cfg(feature = "host")]
pub mod host;
#[cfg(feature = "host")]
mod icon;

#[cfg(feature = "service")]
mod appimage;
#[cfg(feature = "service")]
mod frecency;
#[cfg(feature = "service")]
mod ranking;

#[cfg(feature = "service")]
pub use {
    catalog::load_desktop_apps,
    frecency::{export_history, load_app_frecency, record_attempt, restore_history, save_app_frecency},
    launch::start,
    model::{AppEntry, AppId, FrecencyEntry},
    monitor::{watch_appimages, watch_apps},
    ranking::{now_unix_secs, ranked},
};

#[cfg(test)]
mod tests;
