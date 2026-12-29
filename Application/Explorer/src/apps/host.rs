//! Workspace icons and notification routing use a one-shot Explorer snapshot.
//! Keep the optional local fallback private to snapshots loaded without Explorer.
use super::{AppMetadata, catalog, launch, model::AppEntry, monitor};
pub use super::icon::resolve_icon_path;
use neuzot_explorer_protocol as wire;
use neuzot_proto::framing::CHANNEL_TIMEOUT;
use std::{io, sync::Arc};

#[derive(Default)]
pub struct Catalog {
    apps: Vec<AppMetadata>,
    local: Option<Arc<LocalCatalog>>,
}

struct LocalCatalog(Vec<AppEntry>);

#[derive(Clone, Copy)]
pub struct App<'a>(&'a AppMetadata);

impl<'a> App<'a> {
    pub fn id(self) -> &'a str { &self.0.id }
    pub fn icon(self) -> &'a str { &self.0.icon }
}

fn request(
    method: &str, args: &(impl serde::Serialize + zbus::zvariant::Type),
) -> zbus::Result<zbus::Message> {
    let bus = zbus::blocking::connection::Builder::session()?
        .method_timeout(CHANNEL_TIMEOUT).build()?;
    let reply = bus.call_method(Some(wire::BUS), wire::CATALOG_PATH, Some(wire::CATALOG_IFACE),
        method, args);
    let _ = bus.close();
    reply
}

// Only the bus daemon can attest that it could not deliver a call. A provider
// error, policy denial, timeout or disconnect must never trigger a second launch.
fn unavailable(error: &zbus::Error) -> bool {
    let zbus::Error::MethodError(name, _, reply) = error else { return false };
    reply.header().sender().is_some_and(|sender| sender.as_str() == "org.freedesktop.DBus")
        && matches!(name.as_str(),
            "org.freedesktop.DBus.Error.ServiceUnknown"
            | "org.freedesktop.DBus.Error.NameHasNoOwner"
            | "org.freedesktop.DBus.Error.Spawn.ServiceNotFound"
            | "org.freedesktop.DBus.Error.Spawn.ExecFailed"
            | "org.freedesktop.DBus.Error.Spawn.Failed"
            | "org.freedesktop.DBus.Error.Spawn.ChildExited"
            | "org.freedesktop.DBus.Error.Spawn.ChildSignaled")
}

// A read can race idle shutdown or a cold activation. Reconnect once for
// this snapshot only. Neither an owner refusal nor a launch is replayed.
fn interrupted_snapshot(error: &zbus::Error) -> bool {
    match error {
        zbus::Error::InputOutput(e) => matches!(e.kind(),
            io::ErrorKind::TimedOut | io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset),
        zbus::Error::MethodError(name, ..) => matches!(name.as_str(),
            "org.freedesktop.DBus.Error.NoReply" | "org.freedesktop.DBus.Error.Disconnected"
            | "org.freedesktop.DBus.Error.TimedOut"),
        _ => false,
    }
}

/// Owned so that activation and launch can run off the UI thread. Only an
/// unambiguous, launchable match can construct a request.
pub struct NotificationLaunch {
    id: String,
    local: Option<Arc<LocalCatalog>>,
}

impl NotificationLaunch {
    pub fn start(self) -> io::Result<()> {
        let result = request(wire::LAUNCH, &(wire::CATALOG_VERSION, self.id.as_str()));
        match (result, self.local) {
            (Ok(reply), _) => reply.body().deserialize::<()>().map_err(io::Error::other),
            (Err(error), Some(local)) if unavailable(&error) => local.start(&self.id),
            (Err(error), _) => Err(io::Error::other(error)),
        }
    }
}

impl LocalCatalog {
    fn start(&self, id: &str) -> io::Result<()> {
        let entry = self.0.iter().find(|app| app.id == id && app.notification_launchable())
            .ok_or(io::ErrorKind::NotFound)?;
        launch::start(entry)
    }
}

fn unique<'a>(mut matches: impl Iterator<Item = &'a AppMetadata>) -> Option<&'a AppMetadata> {
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

impl Catalog {
    pub fn load() -> zbus::Result<Self> {
        match request(wire::SNAPSHOT, &(wire::CATALOG_VERSION,)) {
            Ok(reply) => Ok(Self { apps: reply.body().deserialize()?, local: None }),
            Err(error) if unavailable(&error) => {
                let local = LocalCatalog(catalog::load_desktop_apps());
                let apps = local.0.iter().map(AppMetadata::from).collect();
                Ok(Self { apps, local: Some(Arc::new(local)) })
            }
            Err(error) => Err(error),
        }
    }

    pub fn watch(send: impl Fn(Self) -> bool + Send + 'static) {
        monitor::watch_catalog(move || {
            let mut snapshot = Self::load();
            if snapshot.as_ref().is_err_and(interrupted_snapshot) {
                snapshot = Self::load();
            }
            // Preserve the previous snapshot on failure.
            snapshot.map_or(true, &send)
        });
    }

    // The suffix can be part of the actual ID (e.g. org.telegram.desktop).
    // A collision must not silently choose a different ID or a weaker alias.
    fn resolve<'a>(&'a self, raw: &str, aliases: impl FnOnce() -> Option<&'a AppMetadata>) -> Option<&'a AppMetadata> {
        for id in [Some(raw), raw.strip_suffix(".desktop")].into_iter().flatten() {
            let mut matches = self.apps.iter().filter(|app| app.id.eq_ignore_ascii_case(id));
            if let Some(first) = matches.next() {
                return matches.next().is_none().then_some(first);
            }
        }
        aliases()
    }

    pub fn window_app(&self, window_id: &str) -> Option<App<'_>> {
        let raw = window_id.trim();
        let id = raw.strip_suffix(".desktop").unwrap_or(raw);
        if id.is_empty() { return None; }
        self.resolve(raw, || {
            // A shared class is ambiguous even if a lower-priority alias matches.
            let mut classes = self.apps.iter().filter(|app| app.startup_wm_class.eq_ignore_ascii_case(id));
            if let Some(app) = classes.next() {
                return classes.next().is_none().then_some(app);
            }
            unique(self.apps.iter().filter(|app| {
                [&app.exec_bin, &app.name, &app.local_name, &app.icon]
                    .iter().any(|alias| alias.eq_ignore_ascii_case(id))
            }))
        }).map(App)
    }

    pub fn notification<'a, 's>(&'a self, sender: SenderIdentity<'s>) -> Option<NotificationTarget<'a, 's>> {
        let identity = sender.identity;
        if identity.is_empty() || identity == ".desktop" { return None; }
        let app = self.resolve(identity, || {
            if !sender.legacy { return None; }
            unique(self.apps.iter().filter(|entry| sender.matches(&entry.id, Some(App(entry)))))
        });
        Some(NotificationTarget { catalog: self, app, sender })
    }
}

#[derive(Clone, Copy)]
pub struct SenderIdentity<'a> {
    identity: &'a str,
    legacy: bool,
}

impl<'a> SenderIdentity<'a> {
    pub fn new(desktop_entry: &'a str, name: &'a str) -> Self {
        let entry = desktop_entry.trim();
        let legacy = entry.is_empty();
        Self { identity: if legacy { name.trim() } else { entry }, legacy }
    }

    pub fn matches(self, window_id: &str, app: Option<App<'_>>) -> bool {
        let sender = self.identity.strip_suffix(".desktop").unwrap_or(self.identity);
        let id = window_id.trim();
        let id = id.strip_suffix(".desktop").unwrap_or(id);
        if sender.is_empty() || id.is_empty() { return false; }
        if sender.eq_ignore_ascii_case(id) { return true; }
        app.is_some_and(|App(app)| {
            sender.eq_ignore_ascii_case(&app.id)
                || (self.legacy && [&app.name, &app.local_name, &app.startup_wm_class, &app.exec_bin]
                    .iter().any(|name| sender.eq_ignore_ascii_case(name)))
        })
    }
}

pub struct NotificationTarget<'a, 's> {
    catalog: &'a Catalog,
    app: Option<&'a AppMetadata>,
    sender: SenderIdentity<'s>,
}

impl<'a> NotificationTarget<'a, '_> {
    pub fn matches_window(&self, id: &str) -> bool {
        if let Some(app) = self.app {
            self.catalog.window_app(id).is_some_and(|window| window.id() == app.id)
        } else {
            self.sender.matches(id, None)
        }
    }

    pub fn launcher(&self) -> Option<NotificationLaunch> {
        let app = self.app.filter(|app| app.launchable)?;
        Some(NotificationLaunch { id: app.id.clone(), local: self.catalog.local.clone() })
    }
}

#[cfg(test)]
mod tests;
