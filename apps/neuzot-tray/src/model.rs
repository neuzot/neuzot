use std::{collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

/// Tray items shared by the D-Bus interfaces.
pub type SharedItems = Arc<RwLock<BTreeMap<String, TrayItem>>>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrayItem {
    pub bus_name: String,
    pub object_path: String,
    pub full_id: String,
}

/// Parse the `service` argument of `RegisterStatusNotifierItem` into a tray item.
pub fn parse_sni_service(sender: &str, service_or_path: &str) -> TrayItem {
    let (bus_name, object_path) = if service_or_path.starts_with('/') {
        (sender.to_string(), service_or_path.to_string())
    } else if let Some((bus_name, rest)) = service_or_path.split_once('/') {
        (bus_name.to_string(), format!("/{rest}"))
    } else {
        (
            service_or_path.to_string(),
            "/StatusNotifierItem".to_string(),
        )
    };

    TrayItem {
        full_id: format!("{bus_name}{object_path}"),
        bus_name,
        object_path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_path_only_uses_sender_as_bus_name() {
        let item = parse_sni_service(":1.42", "/org/kde/StatusNotifierItem");

        assert_eq!(
            item,
            TrayItem {
                bus_name: ":1.42".to_string(),
                object_path: "/org/kde/StatusNotifierItem".to_string(),
                full_id: ":1.42/org/kde/StatusNotifierItem".to_string(),
            }
        );
    }

    #[test]
    fn bus_name_and_path_are_split_at_first_slash() {
        let item = parse_sni_service(":1.42", "org.example.Item/extra/path");

        assert_eq!(
            item,
            TrayItem {
                bus_name: "org.example.Item".to_string(),
                object_path: "/extra/path".to_string(),
                full_id: "org.example.Item/extra/path".to_string(),
            }
        );
    }

    #[test]
    fn bus_name_only_uses_default_object_path() {
        let item = parse_sni_service(":1.42", "org.example.Item");

        assert_eq!(
            item,
            TrayItem {
                bus_name: "org.example.Item".to_string(),
                object_path: "/StatusNotifierItem".to_string(),
                full_id: "org.example.Item/StatusNotifierItem".to_string(),
            }
        );
    }
}
