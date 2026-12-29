//! Local metadata for workspace icons and notification routing. The desktop
//! command and entry path stay private to the snapshot that resolved the ID.
use super::{catalog, launch, model::AppEntry, monitor};
pub use super::icon::resolve_icon_path;

pub struct LocalCatalog(Vec<AppEntry>);

#[derive(Clone, Copy)]
pub struct App<'a>(&'a AppEntry);

impl<'a> App<'a> {
    pub fn id(self) -> &'a str { &self.0.id }
    pub fn icon(self) -> &'a str { &self.0.icon }
}

/// A notification launch can only be obtained from an unambiguous match with
/// a parsed program. Do not fall back to opening the desktop file.
pub struct NotificationLaunch<'a>(&'a AppEntry);

impl NotificationLaunch<'_> {
    pub fn start(self) -> std::io::Result<()> {
        launch::start(self.0)
    }
}

fn unique<'a>(mut matches: impl Iterator<Item = &'a AppEntry>) -> Option<&'a AppEntry> {
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

impl LocalCatalog {
    pub fn load() -> Self {
        Self(catalog::load_desktop_apps())
    }

    pub fn watch(send: impl Fn(Self) -> bool + Send + 'static) {
        monitor::watch_apps(move |entries| send(Self(entries)));
    }

    pub fn window_app(&self, window_id: &str) -> Option<App<'_>> {
        let raw = window_id.trim();
        let id = raw.strip_suffix(".desktop").unwrap_or(raw);
        if id.is_empty() { return None; }
        // Some application IDs (e.g. org.telegram.desktop) include the suffix.
        let by_id = |name: &str| self.0.iter().find(|app| app.id.eq_ignore_ascii_case(name));
        if let Some(app) = by_id(raw).or_else(|| raw.strip_suffix(".desktop").and_then(by_id)) {
            return Some(App(app));
        }
        // A shared class is ambiguous even if a lower-priority alias matches.
        let mut classes = self.0.iter().filter(|app| app.startup_wm_class.eq_ignore_ascii_case(id));
        if let Some(app) = classes.next() {
            return classes.next().is_none().then_some(App(app));
        }
        unique(self.0.iter().filter(|app| {
            [&app.exec_bin, &app.name, &app.local_name, &app.icon]
                .iter().any(|alias| alias.eq_ignore_ascii_case(id))
        })).map(App)
    }

    pub fn notification<'a, 's>(&'a self, sender: SenderIdentity<'s>) -> Option<NotificationTarget<'a, 's>> {
        let identity = sender.identity;
        if identity.is_empty() || identity == ".desktop" { return None; }
        let by_id = |name: &str| unique(self.0.iter().filter(|app| app.id.eq_ignore_ascii_case(name)));
        let app = by_id(identity)
            .or_else(|| identity.strip_suffix(".desktop").and_then(by_id))
            .or_else(|| {
                if !sender.legacy { return None; }
                unique(self.0.iter().filter(|entry| sender.matches(&entry.id, Some(App(entry)))))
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
    catalog: &'a LocalCatalog,
    app: Option<&'a AppEntry>,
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

    pub fn launcher(&self) -> Option<NotificationLaunch<'a>> {
        self.app
            .filter(|app| app.exec_argv.first().is_some_and(|arg| !arg.is_empty()))
            .map(NotificationLaunch)
    }
}
