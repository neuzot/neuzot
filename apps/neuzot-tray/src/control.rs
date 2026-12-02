use zbus::interface;

use crate::model::{SharedItems, TrayItem};

pub struct NeuzotTrayControl {
    items: SharedItems,
}

impl NeuzotTrayControl {
    pub fn new(items: SharedItems) -> Self {
        Self { items }
    }
}

#[interface(name = "org.neuzot.Tray")]
impl NeuzotTrayControl {
    /// Return all registered tray items as a JSON array.
    async fn list_items(&self) -> String {
        let items = self.items.read().await;
        let values: Vec<&TrayItem> = items.values().collect();

        serde_json::to_string(&values).unwrap_or_else(|_| "[]".to_string())
    }

    async fn count(&self) -> u32 {
        self.items.read().await.len() as u32
    }
}

#[zbus::proxy(
    interface = "org.neuzot.Tray",
    default_service = "org.neuzot.Tray",
    default_path = "/org/neuzot/Tray"
)]
pub trait TrayControl {
    async fn list_items(&self) -> zbus::Result<String>;
    async fn count(&self) -> zbus::Result<u32>;
}
