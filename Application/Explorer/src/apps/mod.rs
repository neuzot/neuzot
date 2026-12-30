mod catalog;
mod launch;
mod model;
mod monitor;

pub use model::AppMetadata;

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
    monitor::{CatalogWatch, watch_appimages},
    ranking::{now_unix_secs, ranked},
};
