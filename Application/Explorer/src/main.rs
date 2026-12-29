mod channels;
mod exchange;
mod app_view;
mod folder_view;
mod surface;

use app_view::Catalog;
use neuzot_explorer::{
    BUS, VIEW,
    apps::{load_app_frecency, load_desktop_apps, watch_apps},
    apps::watch_appimages,
};
use neuzot_proto::view::*;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use surface::Surface;
use zbus::{fdo, message::Header};

type Session = Arc<Mutex<Surface>>;
type Key = (String, u64);

struct Registry {
    next: u64,
    views: HashMap<Key, Session>,
    last_use: Instant,
    channels: usize,
}

#[derive(Clone)]
struct Explorer {
    registry: Arc<Mutex<Registry>>,
    catalog: Arc<Mutex<Catalog>>,
}

fn sender(header: &Header<'_>) -> fdo::Result<String> {
    header.sender().map(|n| n.to_string())
        .ok_or_else(|| fdo::Error::AccessDenied("Missing sender".into()))
}

fn decode<T: serde::de::DeserializeOwned>(body: &str) -> fdo::Result<T> {
    if body.len() > MAX_COMMAND {
        return Err(fdo::Error::InvalidArgs("Oversized command".into()));
    }
    serde_json::from_str(body).map_err(|_| fdo::Error::InvalidArgs("Invalid command".into()))
}

fn encode(reply: impl serde::Serialize) -> fdo::Result<String> {
    let json = serde_json::to_string(&reply).map_err(|e| fdo::Error::Failed(e.to_string()))?;
    if json.len() > MAX_FRAME {
        return Err(fdo::Error::Failed("View too large".into()));
    }
    Ok(json)
}

fn unavailable<T>(_: T) -> fdo::Error {
    fdo::Error::Failed("Explorer unavailable".into())
}

impl Explorer {
    fn registry(&self) -> fdo::Result<MutexGuard<'_, Registry>> {
        self.registry.lock().map_err(unavailable)
    }

    async fn with_view(
        &self, key: Key,
        operation: impl FnOnce(&mut Surface, &Mutex<Catalog>) -> fdo::Result<Reply> + Send + 'static,
    ) -> fdo::Result<Reply> {
        let Some(view) = self.registry()?.views.get(&key).cloned() else {
            return Ok(Reply::Expired);
        };
        // A slow directory cannot monopolize the registry or other surfaces.
        let catalog = self.catalog.clone();
        tokio::task::spawn_blocking(move || {
            let mut view = view.lock().map_err(unavailable)?;
            operation(&mut view, &catalog)
        }).await.map_err(unavailable)?
    }
}

#[zbus::interface(name = "org.neuzot.View1")]
impl Explorer {
    fn open(&self, body: &str, #[zbus(header)] header: Header<'_>) -> fdo::Result<String> {
        let req: Open = decode(body)?;
        if req.major != MAJOR || req.minor > MINOR || req.name != VIEW
            || !matches!(req.slot.as_str(), "drawer" | "window") || req.query.len() > MAX_QUERY
        {
            return Err(fdo::Error::InvalidArgs("Unsupported view".into()));
        }
        let owner = sender(&header)?;
        let catalog = self.catalog.lock().map_err(unavailable)?;
        let mut registry = self.registry()?;
        if registry.views.len() >= 32 || registry.views.keys().filter(|(s, _)| s == &owner).count() >= 8 {
            return encode(Reply::Busy);
        }
        registry.next += 1;
        let id = registry.next;
        let instance = Surface::new(&catalog, id, req);
        let json = encode(instance.initial())?;
        registry.views.insert((owner, id), Arc::new(Mutex::new(instance)));
        Ok(json)
    }

    async fn event(&self, body: &str, #[zbus(header)] header: Header<'_>) -> fdo::Result<String> {
        let request: Event = decode(body)?;
        encode(self.with_view((sender(&header)?, request.view),
            move |surface, catalog| surface.event(catalog, request)).await?)
    }

    async fn snapshot(&self, body: &str, #[zbus(header)] header: Header<'_>) -> fdo::Result<String> {
        let cursor: Cursor = decode(body)?;
        encode(self.with_view((sender(&header)?, cursor.view),
            move |surface, catalog| surface.refresh(catalog, cursor)).await?)
    }

    fn close(&self, body: &str, #[zbus(header)] header: Header<'_>) -> fdo::Result<String> {
        let request: Cursor = decode(body)?;
        let mut registry = self.registry()?;
        registry.views.remove(&(sender(&header)?, request.view));
        registry.last_use = Instant::now();
        Ok("{}".into())
    }
}

#[tokio::main]
async fn main() -> zbus::Result<()> {
    let apps = load_desktop_apps();
    let history = load_app_frecency(&apps);
    let service = Explorer {
        catalog: Arc::new(Mutex::new(Catalog { apps, history, generation: 1 })),
        registry: Arc::new(Mutex::new(Registry {
            next: 0, views: HashMap::new(), last_use: Instant::now(), channels: 0,
        })),
    };
    let connection = zbus::connection::Builder::session()?
        .serve_at(PATH, service.clone())?
        .serve_at(PATH, exchange::Transport::new(service.clone()))?
        .serve_at(neuzot_proto::explorer::FILES_PATH, channels::Channels(service.clone()))?
        .name(BUS)?.build().await?;
    let updates = service.catalog.clone();
    watch_appimages();
    watch_apps(move |apps| {
        let Ok(mut catalog) = updates.lock() else { return false };
        if catalog.apps != apps {
            catalog.apps = apps;
            catalog.generation += 1;
        }
        true
    });

    // A window can be idle indefinitely. Reclaim lost owners, not quiet windows.
    let bus = zbus::fdo::DBusProxy::new(&connection).await?;
    loop {
        tokio::time::sleep(Duration::from_secs(30)).await;
        let owners: HashSet<_> = service.registry()?.views.keys().map(|(s, _)| s.clone()).collect();
        for unique in owners {
            if let Ok(name) = zbus::names::BusName::try_from(unique.as_str())
                && matches!(bus.name_has_owner(name).await, Ok(false))
            {
                service.registry()?.views.retain(|(s, _), _| *s != unique);
            }
        }
        let registry = service.registry()?;
        if registry.views.is_empty() && registry.last_use.elapsed() >= Duration::from_secs(60)
            && registry.channels == 0
        {
            break;
        }
    }
    Ok(())
}
