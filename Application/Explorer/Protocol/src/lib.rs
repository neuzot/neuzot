//! The session bus activates Explorer and hands the caller a private socket.
//! Each file operation has one reply. Preview is a separate cancellable stream.
pub const BUS: &str = "org.neuzot.Explorer";
pub const VIEW: &str = "explorer";
pub const FILES_PATH: &str = "/org/neuzot/Explorer/Files";
pub const FILES_IFACE: &str = "org.neuzot.Explorer.Files2";
pub const FILES_VERSION: u32 = 2;
pub const OPEN_FILES: &str = "OpenFiles";
pub const OPEN_PREVIEW: &str = "OpenPreview";
pub const OPEN_WATCH: &str = "OpenWatch";

// Independent of Files2 and View1. Snapshot(u) returns a(ssssssb).
// Launch(us) accepts one desktop ID and returns no data.
pub const CATALOG_PATH: &str = "/org/neuzot/Explorer/Catalog";
pub const CATALOG_IFACE: &str = "org.neuzot.Explorer.Catalog1";
pub const CATALOG_VERSION: u32 = 1;
pub const SNAPSHOT: &str = "Snapshot";
pub const LAUNCH: &str = "Launch";
