//! One short-lived request per snapshot or notification click. Never accept
//! command text, paths or arguments from the caller.
use crate::{app_view::Catalog, channels::Channels};
use neuzot_explorer::apps::{self, AppEntry, AppMetadata};
use neuzot_explorer_protocol::{BUS, CATALOG_VERSION};
use std::sync::{Arc, Mutex};
use zbus::{Connection, fdo, message::Header};

pub(super) struct Endpoint {
    catalog: Arc<Mutex<Catalog>>,
    channels: Channels,
}

impl Endpoint {
    pub(super) fn new(catalog: Arc<Mutex<Catalog>>, channels: Channels) -> Self {
        Self { catalog, channels }
    }
}

fn unavailable<T>(_: T) -> fdo::Error {
    fdo::Error::Failed("Explorer catalog operation failed".into())
}

fn launch_target<'a>(apps: &'a [AppEntry], id: &str) -> fdo::Result<&'a AppEntry> {
    let mut matches = apps.iter().filter(|app| app.id == id);
    match (matches.next(), matches.next()) {
        (Some(app), None) if !id.is_empty() && app.notification_launchable() => Ok(app),
        _ => Err(fdo::Error::InvalidArgs(
            "No launchable application for this ID".into(),
        )),
    }
}

#[zbus::interface(name = "org.neuzot.Explorer.Catalog1")]
impl Endpoint {
    async fn snapshot(
        &self,
        version: u32,
        #[zbus(connection)] bus: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<Vec<AppMetadata>> {
        let lease = self
            .channels
            .authorize(version, CATALOG_VERSION, bus, &header)
            .await?;
        let catalog = self.catalog.clone();
        let bus = bus.clone();
        tokio::task::spawn_blocking(move || {
            let _lease = lease;
            let entries = Catalog::current(&catalog)?
                .apps
                .iter()
                .map(AppMetadata::from)
                .collect();
            neuzot_bus::verify_blocking(&bus, BUS)?;
            Ok(entries)
        })
        .await
        .map_err(unavailable)?
    }

    async fn launch(
        &self,
        version: u32,
        app_id: &str,
        #[zbus(connection)] bus: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        let lease = self
            .channels
            .authorize(version, CATALOG_VERSION, bus, &header)
            .await?;
        let catalog = self.catalog.clone();
        let bus = bus.clone();
        let id = app_id.to_owned();
        tokio::task::spawn_blocking(move || {
            let _lease = lease;
            let app = launch_target(&Catalog::current(&catalog)?.apps, &id)?.clone();
            neuzot_bus::verify_blocking(&bus, BUS)?;
            apps::start(&app).map_err(unavailable)
        })
        .await
        .map_err(unavailable)?
    }
}

#[cfg(test)]
mod tests;
