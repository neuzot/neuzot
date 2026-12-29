mod channels;
mod app_view;
mod folder_view;
mod surface;

use app_view::Catalog;
use neuzot_explorer::apps::{load_app_frecency, load_desktop_apps, watch_appimages, watch_apps};
use neuzot_explorer_protocol::{BUS, FILES_PATH, VIEW};
use neuzot_proto::view::{Manifest, PATH};
use neuzot_view_provider::{Provider, Transport};
use std::{sync::{Arc, Mutex}, time::Duration};

#[tokio::main]
async fn main() -> zbus::Result<()> {
    let apps = load_desktop_apps();
    let history = load_app_frecency(&apps);
    let catalog = Arc::new(Mutex::new(Catalog { apps, history, generation: 1 }));
    let manifest: Manifest = serde_json::from_str(include_str!("../../integration/org.neuzot.Explorer.json"))
        .map_err(|_| zbus::fdo::Error::Failed("Invalid Explorer registration".into()))?;
    if manifest.bus != BUS || manifest.name != VIEW {
        return Err(zbus::fdo::Error::Failed("Explorer registration mismatch".into()).into());
    }
    let updates = catalog.clone();
    let views = Provider::new(manifest, move |open| Ok(surface::Surface::new(catalog.clone(), open)));
    let channels = channels::Channels::new();
    let builder = zbus::connection::Builder::session()?
        .serve_at(PATH, views.clone())?
        .serve_at(PATH, Transport::new(views.clone()))?
        .serve_at(FILES_PATH, channels.clone())?;
    let Some(mut service) = neuzot_bus::claim(builder, BUS).await? else { return Ok(()) };
    let connection = service.connection().clone();
    watch_appimages();
    watch_apps(move |apps| {
        let Ok(mut catalog) = updates.lock() else { return false };
        if catalog.apps != apps {
            catalog.apps = apps;
            catalog.generation += 1;
        }
        true
    });

    let idle = Duration::from_secs(60);
    let maintenance = async {
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            views.reap(&connection).await?;
            if views.idle_for(idle)? && channels.idle_for(idle)? { return Ok(()); }
        }
    };
    tokio::select! {
        _ = service.lost() => Ok(()),
        result = maintenance => result,
    }
}
