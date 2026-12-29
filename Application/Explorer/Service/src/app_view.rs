use neuzot_explorer::apps::{
    AppEntry, CatalogWatch, FrecencyEntry, load_app_frecency, load_desktop_apps, now_unix_secs, ranked,
};
use neuzot_proto::view::{Action, Frame, PAGE, Row, theme_icon};
use std::{collections::HashMap, sync::{Mutex, MutexGuard}};
use zbus::fdo;

pub struct Catalog {
    watch: CatalogWatch,
    pub apps: Vec<AppEntry>,
    pub history: HashMap<String, FrecencyEntry>,
    pub generation: u64,
}

fn action(id: &str, label: &str) -> Action {
    Action { id: id.into(), label: label.into() }
}

fn text(s: &str, chars: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(chars).collect()
}

impl Catalog {
    pub fn load() -> Self {
        let watch = CatalogWatch::arm();
        let apps = load_desktop_apps();
        let history = load_app_frecency(&apps);
        Self { watch, apps, history, generation: 1 }
    }

    // Called only by blocking workers. The view and Catalog1 consume one
    // invalidation and publish one generation, even on simultaneous requests.
    pub fn current(source: &Mutex<Self>) -> fdo::Result<MutexGuard<'_, Self>> {
        let mut catalog = source.lock()
            .map_err(|_| fdo::Error::Failed("Explorer catalog unavailable".into()))?;
        if catalog.watch.changed() {
            let apps = load_desktop_apps();
            if catalog.apps != apps {
                catalog.apps = apps;
                catalog.generation += 1;
            }
        }
        Ok(catalog)
    }

    pub fn screen(&self, view: u64, rev: u64, query: String, offset: usize, window: bool) -> (Frame, usize) {
        let mut results = ranked(&self.apps, &self.history, &query, now_unix_secs());
        let mut seen = std::collections::HashSet::new();
        results.retain(|(_, app)| {
            !app.id.trim().is_empty() && app.id.len() <= 512 && !app.id.chars().any(char::is_control)
                && !text(&app.name, 100).trim().is_empty() && seen.insert(app.id.clone())
        });
        let total = results.len();
        let start = offset.min(total.saturating_sub(1) / PAGE * PAGE);
        let rows = results.into_iter().skip(start).take(PAGE).map(|(_, app)| {
            Row {
                id: app.id.clone(),
                label: text(&app.name, 100),
                detail: text(&app.comment, 150),
                icon: theme_icon(&app.icon).unwrap_or_default().to_owned(),
            }
        }).collect::<Vec<_>>();
        let mut buttons = Vec::new();
        // Drawer exposes a native Files tab with editing, preview and drag/drop.
        if window { buttons.push(action("files", "파일")); }
        if start > 0 { buttons.push(action("prev", "이전")); }
        if start + rows.len() < total { buttons.push(action("next", "다음")); }
        let summary = if total == 0 {
            "검색 결과 없음".into()
        } else {
            format!("{}–{} / {total}", start + 1, start + rows.len())
        };
        (Frame {
            layout: Default::default(),
            view, rev, query, summary, buttons, rows,
            field: action("filter", "앱 검색"),
            list: action("open", "앱 실행"),
        }, start)
    }
}
