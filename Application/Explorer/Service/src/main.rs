mod catalog;
mod channels;
mod app_view;
mod folder_view;
mod surface;

use app_view::Catalog;
use neuzot_explorer::apps::watch_appimages;
use neuzot_explorer_protocol::{BUS, CATALOG_PATH, FILES_PATH, VIEW};
use neuzot_proto::view::{Manifest, PATH};
use neuzot_view_provider::{Provider, Transport};
use std::{sync::{Arc, Mutex}, time::Duration};

#[tokio::main]
async fn main() -> zbus::Result<()> {
    let manifest: Manifest = serde_json::from_str(include_str!("../../integration/org.neuzot.Explorer.json"))
        .map_err(|_| zbus::fdo::Error::Failed("Invalid Explorer registration".into()))?;
    if manifest.bus != BUS || manifest.name != VIEW {
        return Err(zbus::fdo::Error::Failed("Explorer registration mismatch".into()).into());
    }
    let catalog = Arc::new(Mutex::new(Catalog::load()));
    let channels = channels::Channels::new();
    let endpoint = catalog::Endpoint::new(catalog.clone(), channels.clone());
    let admission = channels.clone();
    let views = Provider::new(manifest, move |open| {
        admission.admit_view()?;
        Ok(surface::Surface::new(catalog.clone(), open))
    });
    let builder = zbus::connection::Builder::session()?
        .serve_at(PATH, views.clone())?
        .serve_at(PATH, Transport::new(views.clone()))?
        .serve_at(CATALOG_PATH, endpoint)?
        .serve_at(FILES_PATH, channels.clone())?;
    let Some(mut service) = neuzot_bus::claim(builder, BUS).await? else { return Ok(()) };
    let connection = service.connection().clone();
    watch_appimages();

    let idle = Duration::from_secs(60);
    let maintenance = async {
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            views.reap(&connection).await?;
            if views.idle_for(idle)? && channels.retire_if_idle(idle)? {
                return connection.close().await;
            }
        }
    };
    tokio::select! {
        _ = service.lost() => Ok(()),
        result = maintenance => result,
    }
}
