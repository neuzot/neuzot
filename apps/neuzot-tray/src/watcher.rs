use zbus::{fdo, interface, message::Header, object_server::SignalEmitter};

use crate::model::{SharedItems, parse_sni_service};

pub struct StatusNotifierWatcher {
    items: SharedItems,
}

impl StatusNotifierWatcher {
    pub fn new(items: SharedItems) -> Self {
        Self { items }
    }

    async fn register_once(&self, sender: &str, service: &str) -> Option<String> {
        let item = parse_sni_service(sender, service);
        let id = item.full_id.clone();
        let previous = self.items.write().await.insert(id.clone(), item);
        previous.is_none().then_some(id)
    }
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl StatusNotifierWatcher {
    async fn register_status_notifier_item(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        service: &str,
    ) -> fdo::Result<()> {
        let sender = header.sender().map(ToString::to_string).unwrap_or_default();
        if let Some(id) = self.register_once(&sender, service).await {
            Self::status_notifier_item_registered(&emitter, &id).await?;
        }

        Ok(())
    }

    async fn register_status_notifier_host(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        _service: &str,
    ) -> fdo::Result<()> {
        Self::status_notifier_host_registered(&emitter).await?;

        Ok(())
    }

    #[zbus(property)]
    async fn registered_status_notifier_items(&self) -> Vec<String> {
        self.items.read().await.keys().cloned().collect()
    }

    #[zbus(property)]
    async fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    async fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_item_unregistered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_host_registered(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

#[tokio::test]
async fn repeat_registration_announces_only_new_items() {
    let watcher = StatusNotifierWatcher::new(SharedItems::default());
    assert_eq!(
        watcher.register_once(":1.8", "/Icon").await.as_deref(),
        Some(":1.8/Icon")
    );
    assert!(watcher.register_once(":1.8", "/Icon").await.is_none());
    assert!(watcher.register_once(":1.9", "/Icon").await.is_some());
    assert!(watcher.register_once(":1.8", "/OtherIcon").await.is_some());
    assert_eq!(watcher.items.read().await.len(), 3);
}
