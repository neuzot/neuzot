//! Shared shell preferences, compositor client and translation services.
pub mod comp_ipc;
pub mod config;
pub mod desktop;
pub mod devices;
pub mod drawer_socket;
pub mod keyboard;
pub mod keyhub;
pub mod paths;
pub mod popup_config;
pub mod theme;
pub mod translate_state;
pub mod services {
    pub mod ai_backend;
    pub mod process;
    pub mod translate_provider;
    pub mod translate_store;
}
